//! A desktop app's connection to a host on another computer (add-remote-desktop-client D4):
//! one QUIC connection, a control stream that carries the pairing and the gateway's
//! welcome, and one stream per host client. Streams are read and written with blocking
//! calls, so `hq-client` keeps its blocking code. Every link of the app dials through one
//! shared endpoint with one runtime (add-shared-host-endpoint D1).

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hq_protocol::{DeviceKind, ErrorCode, Frame, PROTOCOL_VERSION, Request, Response};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey};
use tokio::runtime::{Handle, Runtime};

use crate::{ALPN, PairingCode, Relays};

/// How long dialling a host may take before it counts as unreachable.
const DIAL_WAIT: Duration = Duration::from_secs(15);
/// Shorter timeout for the stored-relay attempt when an n0 multi-relay fallback is available,
/// so a moved host is reached well within 15 seconds (fix-phone-scroll-latency D3).
const STORED_RELAY_DIAL_WAIT: Duration = Duration::from_secs(8);
/// How long the gateway and the host have to answer the handshake.
const ANSWER_WAIT: Duration = Duration::from_secs(15);

/// Where a paired host is dialled: its key, its home relay, and direct addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostAddress {
    /// The host's endpoint id (its public key).
    pub id: String,
    pub relay: Option<String>,
    pub addrs: Vec<String>,
}

impl HostAddress {
    pub fn from_code(code: &PairingCode) -> HostAddress {
        HostAddress {
            id: code.host.to_string(),
            relay: code.relay.as_ref().map(ToString::to_string),
            addrs: code.addrs.iter().map(ToString::to_string).collect(),
        }
    }

    fn endpoint_addr(&self) -> Option<EndpointAddr> {
        let host: PublicKey = self.id.parse().ok()?;
        let mut addr = EndpointAddr::new(host);
        if let Some(relay) = self.relay.as_deref().and_then(|relay| relay.parse().ok()) {
            addr = addr.with_relay_url(relay);
        }
        for ip in self.addrs.iter().filter_map(|ip| ip.parse().ok()) {
            addr = addr.with_ip_addr(ip);
        }
        Some(addr)
    }

    /// Fallback address naming all of n0's public relays when the stored relay is one of n0's
    /// (fix-phone-scroll-latency D3). Own relays return `None` and are dialled alone.
    fn fallback_endpoint_addr(&self) -> Option<EndpointAddr> {
        let relays = crate::fallback_relays(self.relay.as_deref())?;
        let host: PublicKey = self.id.parse().ok()?;
        let mut addr = EndpointAddr::new(host);
        for relay in relays {
            addr = addr.with_relay_url(relay);
        }
        for ip in self.addrs.iter().filter_map(|ip| ip.parse().ok()) {
            addr = addr.with_ip_addr(ip);
        }
        Some(addr)
    }
}

/// What the gateway said about the host when the link connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Welcome {
    /// The host computer's name.
    pub host: String,
    pub relay: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// The host does not know this computer: never paired, or removed there.
    NotKnown,
    /// The host speaks another protocol; `host_version` names its release.
    Mismatch {
        host_protocol: u32,
        host_version: String,
    },
    /// The pairing code was refused (wrong or expired).
    Refused(String),
    /// The host could not be reached, or the connection broke.
    Unreachable(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::NotKnown => f.write_str("the host does not know this computer"),
            LinkError::Mismatch {
                host_protocol,
                host_version,
            } => write!(
                f,
                "the host runs Headquarter {host_version} (protocol {host_protocol}); this app speaks protocol {PROTOCOL_VERSION}"
            ),
            LinkError::Refused(reason) => f.write_str(reason),
            LinkError::Unreachable(reason) => write!(f, "the host is unreachable: {reason}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<LinkError> for io::Error {
    fn from(error: LinkError) -> io::Error {
        let kind = match error {
            LinkError::Unreachable(_) => io::ErrorKind::NotConnected,
            _ => io::ErrorKind::PermissionDenied,
        };
        io::Error::new(kind, error)
    }
}

pub use iroh::SecretKey as ClientKey;

/// This computer's key for remote hosts, created once and readable by the owner only
/// (add-remote-desktop-client D5).
pub fn client_key(path: &std::path::Path) -> io::Result<SecretKey> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} is not a Headquarter key", path.display()),
                )
            })?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(path)?.write_all(&key.to_bytes())?;
            Ok(key)
        }
        Err(error) => Err(error),
    }
}

/// The one endpoint every link of the app dials through (add-shared-host-endpoint D1): this
/// computer's key, one runtime, and an endpoint bound on first use with n0's relays (none
/// under `HQ_REMOTE_RELAYS=none`, which keeps tests on direct addresses). Two endpoints with
/// one key on the same relay push each other off, so there is only this one. A host on
/// another relay is still reached by the relay its address names.
pub struct ClientEndpoint {
    runtime: Runtime,
    key: SecretKey,
    endpoint: Mutex<Option<Endpoint>>,
}

impl ClientEndpoint {
    pub fn new(key: SecretKey) -> io::Result<Arc<ClientEndpoint>> {
        Ok(Arc::new(ClientEndpoint {
            runtime: runtime()?,
            key,
            endpoint: Mutex::new(None),
        }))
    }

    fn relays() -> Relays {
        if std::env::var("HQ_REMOTE_RELAYS").is_ok_and(|value| value == "none") {
            Relays::Disabled
        } else {
            Relays::Default
        }
    }

    /// The endpoint, bound now if there is none or it closed.
    fn endpoint(&self) -> Result<Endpoint, LinkError> {
        let mut bound = lock(&self.endpoint);
        if let Some(endpoint) = bound.as_ref()
            && !endpoint.is_closed()
        {
            return Ok(endpoint.clone());
        }
        let endpoint = self
            .runtime
            .block_on(crate::bind(self.key.clone(), &Self::relays(), &[]))
            .map_err(LinkError::Unreachable)?;
        *bound = Some(endpoint.clone());
        Ok(endpoint)
    }
}

impl Drop for ClientEndpoint {
    fn drop(&mut self) {
        if let Some(endpoint) = lock(&self.endpoint).take() {
            self.runtime.block_on(async {
                let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.close()).await;
            });
        }
    }
}

/// A connection to one host, made on first use and again after it breaks. Cloning shares
/// it.
#[derive(Clone)]
pub struct Link {
    inner: Arc<Inner>,
}

struct Inner {
    shared: Arc<ClientEndpoint>,
    address: Mutex<HostAddress>,
    live: Mutex<Option<Live>>,
    /// Bumped on every `close()`, so a slow in-flight `connect()` cannot revive a closed link.
    closed_gen: AtomicU64,
    /// The sidebar and terminal may both need the first stream after a disconnect.
    dialing: Mutex<()>,
    welcome: Mutex<Option<Welcome>>,
}

struct Live {
    connection: Connection,
    /// The control stream's sending half, held so the gateway keeps the stream.
    _control: SendStream,
}

impl Inner {
    /// Closes this link's connection; the shared endpoint stays for the other links (D2).
    fn shut(&self) {
        self.closed_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(live) = lock(&self.live).take() {
            live.connection.close(0u32.into(), b"bye");
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shut();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("hq-link")
        .enable_all()
        .build()
}

impl Link {
    /// A link to a paired host through the app's endpoint; nothing is dialled until the
    /// first stream is opened.
    pub fn new(shared: &Arc<ClientEndpoint>, address: HostAddress) -> Link {
        Link {
            inner: Arc::new(Inner {
                shared: Arc::clone(shared),
                address: Mutex::new(address),
                live: Mutex::new(None),
                closed_gen: AtomicU64::new(0),
                dialing: Mutex::new(()),
                welcome: Mutex::new(None),
            }),
        }
    }

    /// Pairs with the host that showed `code`, as a desktop named `name`, and keeps the
    /// connection.
    pub fn pair(
        shared: &Arc<ClientEndpoint>,
        code: &PairingCode,
        name: &str,
    ) -> Result<(Link, Welcome), LinkError> {
        let link = Link::new(shared, HostAddress::from_code(code));
        let first = Request::Pair {
            secret: code.secret.clone(),
            name: name.to_owned(),
            kind: DeviceKind::Desktop,
        };
        let welcome = link.connect(first)?;
        Ok((link, welcome))
    }

    /// Where the host is dialled; the gateway's welcome updates its relay.
    pub fn address(&self) -> HostAddress {
        lock(&self.inner.address).clone()
    }

    /// The gateway's last welcome, once connected.
    pub fn welcome(&self) -> Option<Welcome> {
        lock(&self.inner.welcome).clone()
    }

    /// Whether a connection is up now.
    pub fn connected(&self) -> bool {
        lock(&self.inner.live)
            .as_ref()
            .is_some_and(|live| live.connection.close_reason().is_none())
    }

    /// A new stream to the host, as one host client, dialling first when needed.
    pub fn open(&self) -> Result<(Reader, Writer), LinkError> {
        let connection = self.connection()?;
        let handle = self.inner.shared.runtime.handle().clone();
        match handle
            .block_on(async { tokio::time::timeout(ANSWER_WAIT, connection.open_bi()).await })
        {
            Ok(Ok((send, recv))) => Ok(stream(&handle, send, recv)),
            _ => {
                // The connection broke or stalled since it was checked: dial once more.
                if removed(&connection) {
                    return Err(LinkError::NotKnown);
                }
                if let Some(old) = lock(&self.inner.live)
                    .take_if(|live| live.connection.stable_id() == connection.stable_id())
                {
                    old.connection.close(0u32.into(), b"bye");
                }
                let connection = self.connection()?;
                let (send, recv) = handle
                    .block_on(async {
                        tokio::time::timeout(ANSWER_WAIT, connection.open_bi()).await
                    })
                    .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
                    .map_err(|error| LinkError::Unreachable(error.to_string()))?;
                Ok(stream(&handle, send, recv))
            }
        }
    }

    /// Ends this link's connection; the next `open` dials again.
    pub fn close(&self) {
        self.inner.shut();
    }

    /// The live connection, or a new one after the `Hello` handshake.
    fn connection(&self) -> Result<Connection, LinkError> {
        let _dial = lock(&self.inner.dialing);
        if let Some(live) = lock(&self.inner.live).as_ref() {
            if live.connection.close_reason().is_none() {
                return Ok(live.connection.clone());
            }
            if removed(&live.connection) {
                return Err(LinkError::NotKnown);
            }
        }
        self.connect(Request::Hello {
            protocol: PROTOCOL_VERSION,
        })?;
        lock(&self.inner.live)
            .as_ref()
            .map(|live| live.connection.clone())
            .ok_or_else(|| LinkError::Unreachable("the connection closed".into()))
    }

    /// Dials, opens the control stream with `first` (a `Hello` or a `Pair`), and reads the
    /// gateway's welcome and the host's. When the stored relay is one of n0's and cannot reach
    /// the host, dials again naming all of n0's relays (fix-phone-scroll-latency D3).
    fn connect(&self, first: Request) -> Result<Welcome, LinkError> {
        let close_gen = self.inner.closed_gen.load(Ordering::SeqCst);
        let address = self.address();
        let addr = address
            .endpoint_addr()
            .ok_or_else(|| LinkError::Unreachable("the host's key is not valid".into()))?;
        let endpoint = self.inner.shared.endpoint()?;
        let fallback = address.fallback_endpoint_addr();
        let first_wait = if fallback.is_some() {
            STORED_RELAY_DIAL_WAIT
        } else {
            DIAL_WAIT
        };
        let (connection, control, welcome) = match self.inner.shared.runtime.block_on(greet(
            &endpoint,
            addr,
            first.clone(),
            first_wait,
        )) {
            Ok(connected) => connected,
            Err(LinkError::Unreachable(error)) => {
                let Some(fallback) = fallback else {
                    return Err(LinkError::Unreachable(error));
                };
                self.inner
                    .shared
                    .runtime
                    .block_on(greet(&endpoint, fallback, first, DIAL_WAIT))?
            }
            Err(error) => return Err(error),
        };
        let mut slot = lock(&self.inner.live);
        if self.inner.closed_gen.load(Ordering::SeqCst) != close_gen {
            connection.close(0u32.into(), b"bye");
            return Err(LinkError::Unreachable("the connection closed".into()));
        }
        let live = Live {
            connection,
            _control: control,
        };
        if let Some(relay) = &welcome.relay {
            lock(&self.inner.address).relay = Some(relay.clone());
        }
        *lock(&self.inner.welcome) = Some(welcome.clone());
        if let Some(old) = slot.replace(live) {
            old.connection.close(0u32.into(), b"bye");
        }
        Ok(welcome)
    }
}

/// Whether the host closed `connection` because it removed this device.
fn removed(connection: &Connection) -> bool {
    matches!(
        connection.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
            if close.reason.as_ref() == b"removed"
    )
}

async fn read_response(recv: &mut RecvStream) -> Result<Response, LinkError> {
    loop {
        let frame = tokio::time::timeout(ANSWER_WAIT, crate::read_frame(recv))
            .await
            .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
            .map_err(|error| LinkError::Unreachable(error.to_string()))?;
        match frame {
            Some(Frame::Control(bytes)) => {
                return Response::parse(&bytes)
                    .map_err(|error| LinkError::Unreachable(error.to_string()));
            }
            Some(_) => continue,
            None => {
                return Err(LinkError::Unreachable(
                    "the host closed the connection".into(),
                ));
            }
        }
    }
}

/// Dials the host and greets it; the connection and its control stream once it answers.
async fn greet(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    first: Request,
    dial_wait: Duration,
) -> Result<(Connection, SendStream, Welcome), LinkError> {
    let connection = tokio::time::timeout(dial_wait, endpoint.connect(addr, ALPN))
        .await
        .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
        .map_err(|error| LinkError::Unreachable(error.to_string()))?;
    match greet_on(&connection, first).await {
        Ok((send, welcome)) => Ok((connection, send, welcome)),
        Err(error) => {
            connection.close(0u32.into(), b"handshake failed");
            Err(error)
        }
    }
}

async fn greet_on(
    connection: &Connection,
    first: Request,
) -> Result<(SendStream, Welcome), LinkError> {
    let (mut send, mut recv) = tokio::time::timeout(ANSWER_WAIT, connection.open_bi())
        .await
        .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
        .map_err(|error| LinkError::Unreachable(error.to_string()))?;
    let pairing = matches!(first, Request::Pair { .. });
    tokio::time::timeout(
        ANSWER_WAIT,
        crate::write_frame(&mut send, &Frame::request(&first)),
    )
    .await
    .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
    .map_err(|error| LinkError::Unreachable(error.to_string()))?;
    if pairing {
        match read_response(&mut recv).await? {
            Response::Paired { .. } => {}
            Response::Error { message, .. } => return Err(LinkError::Refused(message)),
            other => {
                return Err(LinkError::Unreachable(format!(
                    "unexpected answer {other:?}"
                )));
            }
        }
    }
    let welcome = match read_response(&mut recv).await? {
        Response::RemoteWelcome {
            host,
            relay,
            protocol,
            version,
        } => {
            if protocol != PROTOCOL_VERSION {
                connection.close(0u32.into(), b"versions differ");
                return Err(LinkError::Mismatch {
                    host_protocol: protocol,
                    host_version: version,
                });
            }
            Welcome {
                host,
                relay,
                version,
            }
        }
        Response::Error {
            code: ErrorCode::NotAllowed,
            ..
        } => return Err(LinkError::NotKnown),
        other => {
            return Err(LinkError::Unreachable(format!(
                "unexpected answer {other:?}"
            )));
        }
    };
    if pairing {
        // The paired stream goes on as a host client: greet the host on it too.
        tokio::time::timeout(
            ANSWER_WAIT,
            crate::write_frame(
                &mut send,
                &Frame::request(&Request::Hello {
                    protocol: PROTOCOL_VERSION,
                }),
            ),
        )
        .await
        .map_err(|_| LinkError::Unreachable("the host did not answer".into()))?
        .map_err(|error| LinkError::Unreachable(error.to_string()))?;
    }
    match read_response(&mut recv).await? {
        Response::Welcome { .. } => {}
        Response::Error { message, .. } => return Err(LinkError::Refused(message)),
        other => {
            return Err(LinkError::Unreachable(format!(
                "unexpected answer {other:?}"
            )));
        }
    }
    // The control stream stays open while the link lives; whatever the host sends on it
    // is not needed.
    tokio::spawn(async move {
        let mut sink = [0u8; 1024];
        while let Ok(Some(_)) = recv.read(&mut sink).await {}
    });
    Ok((send, welcome))
}

fn stream(handle: &Handle, send: SendStream, recv: RecvStream) -> (Reader, Writer) {
    let closed = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(tokio::sync::Notify::new());
    (
        Reader {
            handle: handle.clone(),
            recv,
            closed: Arc::clone(&closed),
            wake: Arc::clone(&wake),
        },
        Writer {
            handle: handle.clone(),
            send,
            closed,
            wake,
        },
    )
}

/// A stream's receiving half, read with blocking calls.
pub struct Reader {
    handle: Handle,
    recv: RecvStream,
    closed: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) {
            let _ = self.recv.stop(0u32.into());
            return Ok(0);
        }
        self.handle.block_on(async {
            let notified = self.wake.notified();
            tokio::pin!(notified);
            if self.closed.load(Ordering::SeqCst) {
                let _ = self.recv.stop(0u32.into());
                return Ok(0);
            }
            tokio::select! {
                biased;
                _ = notified => {
                    let _ = self.recv.stop(0u32.into());
                    Ok(0)
                }
                result = self.recv.read(buf) => match result {
                    Ok(Some(read)) => Ok(read),
                    Ok(None) => Ok(0),
                    Err(error) => Err(io::Error::new(io::ErrorKind::ConnectionReset, error)),
                }
            }
        })
    }
}

/// A stream's sending half, written with blocking calls.
pub struct Writer {
    handle: Handle,
    send: SendStream,
    closed: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.handle
            .block_on(self.send.write(buf))
            .map_err(|error| io::Error::new(io::ErrorKind::BrokenPipe, error))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Writer {
    /// Ends the stream: the host's client on it goes away, and the reader wakes immediately.
    pub fn finish(&mut self) {
        let _ = self.send.finish();
        self.closed.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_key_is_private_and_kept() {
        let dir = std::env::temp_dir().join(format!("hq-client-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("client.key");
        let first = client_key(&path).unwrap();
        #[cfg(unix)]
        {
            let mode = std::fs::metadata(&path).unwrap().permissions();
            assert_eq!(
                std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
                0o600
            );
        }
        assert_eq!(client_key(&path).unwrap().public(), first.public(), "kept");
        std::fs::write(&path, b"short").unwrap();
        assert!(client_key(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_host_address_round_trips_through_a_code() {
        let key = SecretKey::generate();
        let code = PairingCode::new(key.public(), None, vec!["127.0.0.1:4000".parse().unwrap()]);
        let address = HostAddress::from_code(&code);
        assert_eq!(address.id, key.public().to_string());
        let addr = address.endpoint_addr().unwrap();
        assert_eq!(addr.id, key.public());
    }

    #[test]
    fn fallback_address_names_all_n0_relays_and_leaves_own_relays_alone() {
        let key = SecretKey::generate();
        let n0 = HostAddress {
            id: key.public().to_string(),
            relay: Some("https://euc1-1.relay.n0.iroh.link./".into()),
            addrs: Vec::new(),
        };
        if std::env::var("HQ_REMOTE_RELAYS").as_deref() != Ok("none") {
            let fallback = n0.fallback_endpoint_addr().expect("n0 fallback");
            assert_eq!(
                fallback.relay_urls().count(),
                crate::default_n0_relays().len()
            );
        }
        let own = HostAddress {
            id: key.public().to_string(),
            relay: Some("https://relay.example.com/".into()),
            addrs: Vec::new(),
        };
        assert!(own.fallback_endpoint_addr().is_none());
    }
}
