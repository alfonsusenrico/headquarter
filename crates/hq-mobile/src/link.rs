//! The connection to the computer on screen (add-android-app D4, D6): one iroh stream
//! that carries the host's feed, answers and the open terminal's output, reconnected
//! with backoff while the app is on screen.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use hq_protocol::{ErrorCode, Frame, PROTOCOL_VERSION, Request, Response};
use hq_remote::Relays;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey};
use tokio::sync::{mpsc, oneshot, watch};

use crate::computers::Computer;
use crate::{LinkStatus, MobileError, Shared, Taken};

/// How long dialling a computer may take before it counts as unreachable.
const DIAL_WAIT: Duration = Duration::from_secs(15);
/// How long handshake and setup frames may take before timing out.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// Shorter timeout for the first stored-relay dial when a multi-relay fallback is available,
/// so a host whose n0 relay moved is reached well within 15 seconds (fix-phone-scroll-latency D3).
const STORED_RELAY_DIAL_WAIT: Duration = Duration::from_secs(8);
/// The longest wait between reconnects while on screen (D6).
const MAX_DELAY: Duration = Duration::from_secs(15);
/// The longest wait between reconnects while background-watching (add-phone-notifications D3).
const BACKGROUND_MAX_DELAY: Duration = Duration::from_secs(60);

pub(crate) enum Command {
    /// A request the host answers. The answer goes back on `answer`.
    Ask {
        request: Request,
        answer: oneshot::Sender<Response>,
    },
    /// A request the host does not answer (`Resize`, `Focus`).
    Tell(Request),
    Input(Vec<u8>),
}

/// How long changes of the phone's network after the first are gathered into one. Android
/// reports a switch as several.
const NETWORK_SETTLES: Duration = Duration::from_millis(250);
/// How long a stopping link may take to tell the computer it is leaving.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// A running connection to one computer. Dropping it disconnects at once, and [`Link::stop`]
/// says goodbye first.
pub(crate) struct Link {
    pub tx: mpsc::UnboundedSender<Command>,
    pub computer: String,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Link {
    pub fn start(
        runtime: &tokio::runtime::Runtime,
        shared: Arc<Shared>,
        key: SecretKey,
        computer: String,
        link_id: u64,
    ) -> Link {
        let (tx, rx) = mpsc::unbounded_channel();
        let task = runtime.spawn(run(shared, key, computer.clone(), link_id, rx));
        Link {
            tx,
            computer,
            task: Some(task),
        }
    }

    /// Ends the link. A connected one closes its connection itself, so the computer hears
    /// the phone leave at once rather than after QUIC's idle timeout. One still dialling or
    /// waiting to retry stops outright.
    pub fn stop(mut self, runtime: &tokio::runtime::Runtime, connected: bool) {
        let Some(task) = self.task.take() else {
            return;
        };
        // Dropping the sender ends the serving loop with `Ending::Stopped`.
        drop(self);
        if !connected {
            task.abort();
            return;
        }
        runtime.spawn(async move {
            let abort = task.abort_handle();
            if tokio::time::timeout(STOP_WAIT, task).await.is_err() {
                abort.abort();
            }
        });
    }
}

/// How one connection ended.
enum Ending {
    /// Dropped or unreachable. Try again. `why` names the cause without content, for the
    /// phone's log (fix-phone-scroll-link D1).
    Lost { was_connected: bool, why: String },
    /// No point retrying until something changes: the phone was removed, or the versions
    /// differ.
    Final(LinkStatus),
    /// The app let the link go.
    Stopped,
}

async fn run(
    shared: Arc<Shared>,
    key: SecretKey,
    id: String,
    link_id: u64,
    mut rx: mpsc::UnboundedReceiver<Command>,
) {
    let mut delay = Duration::from_secs(1);
    let mut attempts = 0u32;
    let initial_started = hq_signals::now_ms();
    let mut since: Option<u64> = None;
    let mut network = shared.network.subscribe();
    loop {
        if !shared.is_current_link(link_id) {
            return;
        }
        let Some(computer) = shared.computer(&id) else {
            return;
        };
        shared.set_link(
            link_id,
            match since {
                None => LinkStatus::Connecting,
                Some(since_ms) => LinkStatus::Reconnecting { since_ms, attempts },
            },
        );
        let ending = connect(&shared, link_id, &key, &computer, &mut rx).await;
        shared.note_link(ending_line(&ending));
        match ending {
            Ending::Stopped => return,
            Ending::Final(status) => {
                shared.set_link(link_id, status);
                // Requests fail until the app picks another computer or pairs again.
                while let Some(command) = rx.recv().await {
                    drop(command);
                }
                return;
            }
            Ending::Lost { was_connected, .. } => {
                // A link being stopped, or for a computer just forgotten, says nothing more:
                // the status now belongs to whatever replaced it.
                if rx.is_closed()
                    || !shared.is_current_link(link_id)
                    || shared.computer(&id).is_none()
                {
                    return;
                }
                if was_connected {
                    delay = Duration::from_secs(1);
                    attempts = 0;
                    since = Some(hq_signals::now_ms());
                } else if since.is_none() {
                    // Cold-start failure counts from when connecting began so the 45 s offline
                    // threshold reflects total wait time rather than restarting after dial timeout.
                    since = Some(initial_started);
                }
            }
        }
        attempts += 1;
        shared.set_link(
            link_id,
            LinkStatus::Reconnecting {
                since_ms: since.unwrap_or_default(),
                attempts,
            },
        );
        match wait_to_retry(&mut rx, &mut network, delay).await {
            Wait::Over => {}
            Wait::NetworkChanged => delay = Duration::from_secs(1),
            Wait::Stopped => return,
        }
        let cap = if shared.is_backgrounded() {
            BACKGROUND_MAX_DELAY
        } else {
            MAX_DELAY
        };
        delay = (delay * 2).min(cap);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Wait {
    Over,
    /// Another network may reach the computer: the wait was for the old one.
    NetworkChanged,
    /// The app let the link go.
    Stopped,
}

/// Waits `delay` before the next attempt, or until the phone's network changes.
async fn wait_to_retry(
    rx: &mut mpsc::UnboundedReceiver<Command>,
    network: &mut watch::Receiver<u64>,
    delay: Duration,
) -> Wait {
    // Changes until now were for the attempt before to follow.
    network.mark_unchanged();
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            () = &mut sleep => return Wait::Over,
            Ok(()) = network.changed() => return Wait::NetworkChanged,
            command = rx.recv() => match command {
                // Asked while away: the answer channel drops, so the app hears "not
                // connected" at once.
                Some(command) => drop(command),
                None => return Wait::Stopped,
            },
        }
    }
}

/// The relays the phone binds with to reach `computer`: its home relay, or none.
pub(crate) fn relays_for(relay: Option<&str>) -> Relays {
    if std::env::var("HQ_REMOTE_RELAYS").is_ok_and(|value| value == "none") {
        return Relays::Disabled;
    }
    match relay.and_then(|relay| relay.parse::<RelayUrl>().ok()) {
        Some(url) => Relays::Custom(vec![url]),
        None => Relays::Disabled,
    }
}

pub(crate) fn address(computer: &Computer) -> Option<EndpointAddr> {
    let host: PublicKey = computer.id.parse().ok()?;
    let mut addr = EndpointAddr::new(host);
    if let Some(relay) = computer
        .relay
        .as_deref()
        .and_then(|relay| relay.parse().ok())
    {
        addr = addr.with_relay_url(relay);
    }
    for ip in computer.addrs.iter().filter_map(|ip| ip.parse().ok()) {
        addr = addr.with_ip_addr(ip);
    }
    Some(addr)
}

/// Fallback relays and address when the stored relay did not reach `computer`
/// (fix-phone-scroll-latency D3): all of n0's default relays when the stored relay is one of
/// n0's, and `None` when the stored relay is the owner's own or relays are disabled.
pub(crate) fn fallback_target(computer: &Computer) -> Option<(Relays, EndpointAddr)> {
    let relays = hq_remote::fallback_relays(computer.relay.as_deref())?;
    let host: PublicKey = computer.id.parse().ok()?;
    let mut addr = EndpointAddr::new(host);
    for relay in relays {
        addr = addr.with_relay_url(relay);
    }
    for ip in computer.addrs.iter().filter_map(|ip| ip.parse().ok()) {
        addr = addr.with_ip_addr(ip);
    }
    Some((Relays::Default, addr))
}

/// Does `work` on `endpoint` and meanwhile tells it when the phone's network changes, which
/// iroh cannot see by itself on Android. It then looks for a new path at once instead of after
/// the old one times out (fix-phone-link-and-screen D1).
async fn following_network<T>(
    mut network: watch::Receiver<u64>,
    endpoint: &Endpoint,
    work: impl Future<Output = T>,
) -> T {
    let follow = async {
        while network.changed().await.is_ok() {
            endpoint.network_change().await;
            tokio::time::sleep(NETWORK_SETTLES).await;
        }
        std::future::pending::<std::convert::Infallible>().await
    };
    tokio::select! {
        done = work => done,
        never = follow => match never {},
    }
}

/// Binds and dials, then opens the one stream the gateway serves. Closes the endpoint
/// cleanly on any failure so no relay sockets leak.
pub(crate) async fn dial(
    key: &SecretKey,
    relays: &Relays,
    addr: EndpointAddr,
) -> Result<(Endpoint, Connection, SendStream, RecvStream), String> {
    // Pairing takes seconds on a network the owner is looking at: no changes to follow.
    let (_, network) = watch::channel(0);
    dial_within(key, relays, addr, DIAL_WAIT, network).await
}

async fn dial_within(
    key: &SecretKey,
    relays: &Relays,
    addr: EndpointAddr,
    wait: Duration,
    network: watch::Receiver<u64>,
) -> Result<(Endpoint, Connection, SendStream, RecvStream), String> {
    let endpoint = hq_remote::bind(key.clone(), relays, &[]).await?;
    let dialling = tokio::time::timeout(wait, endpoint.connect(addr, hq_remote::ALPN));
    let connected = match following_network(network, &endpoint, dialling).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => {
            endpoint.close().await;
            return Err(error.to_string());
        }
        Err(_) => {
            endpoint.close().await;
            return Err("the computer did not answer".to_owned());
        }
    };
    let (send, recv) = match tokio::time::timeout(ANSWER_WAIT, connected.open_bi()).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            connected.close(0u32.into(), b"dial failed");
            endpoint.close().await;
            return Err(error.to_string());
        }
        Err(_) => {
            connected.close(0u32.into(), b"dial timeout");
            endpoint.close().await;
            return Err("the computer did not answer".to_owned());
        }
    };
    Ok((endpoint, connected, send, recv))
}

/// Bytes in each input frame of an upload, so progress moves often over a relay.
const UPLOAD_CHUNK: usize = 256 * 1024;

/// Sends an image for `session` on a new stream of `connection` (the gateway lets a phone
/// have one beside its own, add-image-upload D9) and returns where the computer saved it.
pub(crate) async fn upload(
    connection: &Connection,
    session: &str,
    image: &[u8],
    mut sent: impl FnMut(u64),
) -> Result<String, MobileError> {
    let cut = || MobileError::Failed {
        reason: "The image didn't arrive".to_owned(),
    };
    let (mut send, mut recv) = tokio::time::timeout(UPLOAD_ANSWER_WAIT, connection.open_bi())
        .await
        .map_err(|_| cut())?
        .map_err(|_| cut())?;
    let hello = Request::Hello {
        protocol: PROTOCOL_VERSION,
    };
    tokio::time::timeout(
        UPLOAD_ANSWER_WAIT,
        hq_remote::write_frame(&mut send, &Frame::request(&hello)),
    )
    .await
    .map_err(|_| cut())?
    .map_err(|_| cut())?;
    if !matches!(answer(&mut recv).await, Some(Response::Welcome { .. })) {
        return Err(cut());
    }
    let upload = Request::Upload {
        session: session.to_owned(),
        size: image.len() as u64,
    };
    tokio::time::timeout(
        UPLOAD_ANSWER_WAIT,
        hq_remote::write_frame(&mut send, &Frame::request(&upload)),
    )
    .await
    .map_err(|_| cut())?
    .map_err(|_| cut())?;
    match answer(&mut recv).await {
        Some(Response::UploadReady {}) => {}
        Some(Response::Error { message, .. }) => {
            return Err(MobileError::Refused { reason: message });
        }
        _ => return Err(cut()),
    }
    let mut done = 0u64;
    for chunk in image.chunks(UPLOAD_CHUNK) {
        tokio::time::timeout(
            UPLOAD_ANSWER_WAIT,
            hq_remote::write_frame(&mut send, &Frame::Input(chunk.to_vec())),
        )
        .await
        .map_err(|_| cut())?
        .map_err(|_| cut())?;
        done += chunk.len() as u64;
        sent(done);
    }
    let saved = match answer(&mut recv).await {
        Some(Response::Uploaded { path }) => Ok(path),
        Some(Response::Error { message, .. }) => Err(MobileError::Refused { reason: message }),
        _ => Err(cut()),
    };
    let _ = send.finish();
    saved
}

/// The next answer on an upload's stream, within the time the host has to answer.
async fn answer(recv: &mut RecvStream) -> Option<Response> {
    tokio::time::timeout(UPLOAD_ANSWER_WAIT, read_response(recv))
        .await
        .ok()
        .flatten()
}

/// How long the computer has to answer each step of an upload.
const UPLOAD_ANSWER_WAIT: Duration = Duration::from_secs(15);

/// What a version difference means for the owner (D4).
pub(crate) fn mismatch(host_protocol: u32, host_version: String) -> Option<LinkStatus> {
    match host_protocol.cmp(&PROTOCOL_VERSION) {
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Less => Some(LinkStatus::ComputerTooOld {
            version: host_version,
        }),
        std::cmp::Ordering::Greater => Some(LinkStatus::AppTooOld {
            version: host_version,
        }),
    }
}

async fn read_response(recv: &mut RecvStream) -> Option<Response> {
    loop {
        match hq_remote::read_frame(recv).await {
            Ok(Some(Frame::Control(bytes))) => return Response::parse(&bytes).ok(),
            Ok(Some(_)) => continue,
            _ => return None,
        }
    }
}

async fn connect(
    shared: &Arc<Shared>,
    link_id: u64,
    key: &SecretKey,
    computer: &Computer,
    rx: &mut mpsc::UnboundedReceiver<Command>,
) -> Ending {
    let Some(addr) = address(computer) else {
        return Ending::Final(LinkStatus::NotKnown);
    };
    let network = || shared.network.subscribe();
    let relays = relays_for(computer.relay.as_deref());
    let fallback = fallback_target(computer);
    let first_wait = if fallback.is_some() {
        STORED_RELAY_DIAL_WAIT
    } else {
        DIAL_WAIT
    };
    let (endpoint, connection, send, recv) =
        match dial_within(key, &relays, addr, first_wait, network()).await {
            Ok(dialled) => dialled,
            Err(first_error) => match fallback {
                Some((fallback_relays, fallback_addr)) => {
                    match dial_within(key, &fallback_relays, fallback_addr, DIAL_WAIT, network())
                        .await
                    {
                        Ok(dialled) => dialled,
                        Err(error) => return lost(false, format!("dial: {error}")),
                    }
                }
                None => return lost(false, format!("dial: {first_error}")),
            },
        };
    let serving = serve_connection(shared, link_id, computer, &connection, send, recv, rx);
    let ending = following_network(network(), &endpoint, serving).await;
    shared.disconnected(link_id, &connection);
    connection.close(0u32.into(), b"bye");
    endpoint.close().await;
    ending
}

async fn read_response_timed(recv: &mut RecvStream) -> Option<Response> {
    tokio::time::timeout(ANSWER_WAIT, read_response(recv))
        .await
        .ok()
        .flatten()
}

async fn serve_connection(
    shared: &Arc<Shared>,
    link_id: u64,
    computer: &Computer,
    connection: &Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    rx: &mut mpsc::UnboundedReceiver<Command>,
) -> Ending {
    let hello = Request::Hello {
        protocol: PROTOCOL_VERSION,
    };
    match tokio::time::timeout(
        ANSWER_WAIT,
        hq_remote::write_frame(&mut send, &Frame::request(&hello)),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return lost(false, format!("hello: {error}")),
        Err(_) => return lost(false, "hello: timed out"),
    }
    // The gateway's welcome comes first. A refusal instead means the computer no longer
    // knows this phone.
    match read_response_timed(&mut recv).await {
        Some(Response::RemoteWelcome {
            host,
            relay,
            protocol,
            version,
        }) => {
            shared.welcomed(link_id, &computer.id, host, relay);
            if let Some(status) = mismatch(protocol, version) {
                connection.close(0u32.into(), b"versions differ");
                return Ending::Final(status);
            }
        }
        Some(Response::Error {
            code: ErrorCode::NotAllowed,
            ..
        }) => return Ending::Final(LinkStatus::NotKnown),
        _ => return lost(false, "no welcome from the gateway"),
    }
    if !matches!(
        read_response_timed(&mut recv).await,
        Some(Response::Welcome { .. })
    ) {
        return lost(false, "no welcome from the host");
    }
    let mut session = Session {
        shared,
        link_id,
        computer_id: computer.id.clone(),
        send,
        recv: Some(recv),
        pending: VecDeque::new(),
        defer_changes: false,
        deferred_changes: Vec::new(),
    };
    // Claim last-device before subscribing when foregrounded so Subscribe's initial LastDevice
    // already reports here = true instead of pulsing a spurious StandDown.
    if !shared.is_backgrounded()
        && shared.wants_interact()
        && let Err(error) = session.write(&Frame::request(&Request::Interact {})).await
    {
        return lost(false, format!("interact: {error}"));
    }
    // Subscribe before listing, as the desktop does: buffer push changes arriving between
    // Subscribe and the final SessionsChunk so `shared.listed(...)` never clobbers them,
    // then replay them in order on top of the complete list.
    session.defer_changes = true;
    for request in [
        Request::Subscribe { usage: true },
        Request::List {},
        Request::Usage {},
    ] {
        match session.ask_now(request).await {
            Some(Response::Sessions { sessions, groups }) => {
                shared.listed(link_id, &computer.id, sessions, groups);
                session.flush_deferred_changes();
            }
            Some(Response::SessionsChunk {
                mut sessions,
                mut groups,
                mut done,
            }) => {
                while !done {
                    match session.next_answer_now().await {
                        Some(Response::SessionsChunk {
                            sessions: more,
                            groups: more_groups,
                            done: chunk_done,
                        }) => {
                            sessions.extend(more);
                            if groups.is_empty() && !more_groups.is_empty() {
                                groups = more_groups;
                            }
                            done = chunk_done;
                        }
                        _ => return lost(false, "chunked list interrupted while setting up"),
                    }
                }
                shared.listed(link_id, &computer.id, sessions, groups);
                session.flush_deferred_changes();
            }
            Some(Response::Usage { agents }) => shared.usage(link_id, agents),
            Some(Response::Done) => {}
            _ => return lost(false, "no answer while setting up"),
        }
    }
    session.flush_deferred_changes();
    if !shared.is_current_link(link_id) {
        return Ending::Stopped;
    }
    if shared.is_backgrounded()
        && session
            .ask_now(Request::Visible { visible: false })
            .await
            .is_none()
    {
        return lost(false, "no answer setting background visibility");
    }
    shared.connected(link_id, connection.clone());
    let connected_at = std::time::Instant::now();
    shared.note_link(format!("link connected: path {}", path_kind(connection)));
    if let Some(open) = shared.reopen(link_id) {
        let session_id = open.session.clone();
        let request = match open.shell {
            true => Request::AttachShell {
                session: open.session,
                cols: open.cols,
                rows: open.rows,
            },
            false => Request::Attach {
                session: open.session,
                cols: open.cols,
                rows: open.rows,
            },
        };
        match session.ask_now(request).await {
            Some(Response::Attached { .. }) => {}
            Some(Response::Error {
                code: ErrorCode::NotLive | ErrorCode::NotFound,
                ..
            }) => shared.mark_ended(link_id, &session_id),
            Some(Response::Error { .. }) => {}
            _ => return lost(true, "reopen failed"),
        }
    }
    match session.serve(rx).await {
        // The computer closed the link because it removed this phone: it will not answer
        // again (remote control stops with its last phone), so say so instead of retrying.
        Ending::Lost { .. } if removed_by_computer(connection) => {
            Ending::Final(LinkStatus::NotKnown)
        }
        Ending::Lost { was_connected, why } => Ending::Lost {
            was_connected,
            why: format!(
                "{why}; path {}; connected {} s",
                path_kind(connection),
                connected_at.elapsed().as_secs()
            ),
        },
        ending => ending,
    }
}

/// Whether the computer closed `connection` because it removed this phone (the host closes
/// with the reason `removed`).
fn removed_by_computer(connection: &Connection) -> bool {
    matches!(
        connection.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
            if close.reason.as_ref() == b"removed"
    )
}

struct Session<'a> {
    shared: &'a Arc<Shared>,
    link_id: u64,
    computer_id: String,
    send: SendStream,
    /// Read directly during setup, then handed to the frame reader for good.
    recv: Option<RecvStream>,
    /// Answers owed, oldest first: the host answers in order.
    pending: VecDeque<oneshot::Sender<Response>>,
    /// Buffer asynchronous change events during setup `Subscribe` + `List` so `shared.listed`
    /// cannot overwrite updates interleaved between `SessionsChunk` frames.
    defer_changes: bool,
    deferred_changes: Vec<Response>,
}

impl Session<'_> {
    fn flush_deferred_changes(&mut self) {
        self.defer_changes = false;
        for change in self.deferred_changes.drain(..) {
            let _ = self.shared.take_in(self.link_id, &self.computer_id, change);
        }
    }

    async fn write(&mut self, frame: &Frame) -> Result<(), hq_protocol::FrameError> {
        hq_remote::write_frame(&mut self.send, frame).await
    }

    /// Sends a request during setup and waits for its answer within [`ANSWER_WAIT`],
    /// taking in changes that arrive first.
    async fn ask_now(&mut self, request: Request) -> Option<Response> {
        tokio::time::timeout(ANSWER_WAIT, async {
            self.write(&Frame::request(&request)).await.ok()?;
            self.read_answer_inner().await
        })
        .await
        .ok()
        .flatten()
    }

    /// Reads the next setup answer frame (such as subsequent `SessionsChunk` frames)
    /// within [`ANSWER_WAIT`].
    async fn next_answer_now(&mut self) -> Option<Response> {
        tokio::time::timeout(ANSWER_WAIT, self.read_answer_inner())
            .await
            .ok()
            .flatten()
    }

    async fn read_answer_inner(&mut self) -> Option<Response> {
        loop {
            match hq_remote::read_frame(self.recv.as_mut()?).await {
                Ok(Some(Frame::Control(bytes))) => {
                    let response = Response::parse(&bytes).ok()?;
                    if self.defer_changes && is_push_change(&response) {
                        self.deferred_changes.push(response);
                        continue;
                    }
                    if let Taken::Answer(answer) =
                        self.shared
                            .take_in(self.link_id, &self.computer_id, response)
                    {
                        return Some(*answer);
                    }
                }
                Ok(Some(Frame::Output(bytes))) => {
                    // Setup-time frames arrive before attach completes; feed local state
                    // without echoing phantom DSR/DA replies back into the host.
                    let _ = self.shared.output(self.link_id, &bytes);
                }
                Ok(Some(_)) => continue,
                _ => return None,
            }
        }
    }

    async fn serve(&mut self, rx: &mut mpsc::UnboundedReceiver<Command>) -> Ending {
        let Some(recv) = self.recv.take() else {
            return lost(true, "the stream was already being read");
        };
        let (mut frames, reader) = read_frames(recv);
        let ending = self.serve_frames(&mut frames, rx).await;
        reader.abort();
        ending
    }

    async fn serve_frames(
        &mut self,
        frames: &mut Frames,
        rx: &mut mpsc::UnboundedReceiver<Command>,
    ) -> Ending {
        let mut runtime_chunks: Option<(
            Vec<hq_protocol::SessionInfo>,
            Vec<hq_protocol::GroupInfo>,
        )> = None;
        loop {
            let next_due = self.shared.next_reply_deadline();
            let reply_timer = async {
                match next_due {
                    Some(deadline) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            let update_ends = self.shared.update_ends();
            let update_timer = async {
                match update_ends {
                    Some(ends) => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(ends)).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                () = update_timer => {
                    let replies = self.shared.end_stale_update(std::time::Instant::now());
                    if !replies.is_empty()
                        && let Err(error) = self.write(&Frame::Input(replies)).await
                    {
                        return lost(true, format!("write: {error}"));
                    }
                }
                () = reply_timer => {
                    self.shared.flush_due_alerts(std::time::Instant::now());
                }
                // A channel, not `read_frame` itself: a command winning this race must never
                // drop half a frame (fix-phone-scroll-link D4).
                frame = frames.recv() => match frame.unwrap_or(Ok(None)) {
                    Ok(Some(Frame::Control(bytes))) => {
                        let Ok(response) = Response::parse(&bytes) else { continue };
                        if let Response::SessionsChunk {
                            sessions,
                            groups,
                            done,
                        } = response
                        {
                            let acc = runtime_chunks.get_or_insert_with(|| (Vec::new(), Vec::new()));
                            acc.0.extend(sessions);
                            if acc.1.is_empty() && !groups.is_empty() {
                                acc.1 = groups;
                            }
                            if done
                                && let Some((all_sessions, all_groups)) = runtime_chunks.take()
                                && let Some(waiting) = self.pending.pop_front()
                            {
                                let _ = waiting.send(Response::Sessions {
                                    sessions: all_sessions,
                                    groups: all_groups,
                                });
                            }
                            continue;
                        }
                        match self.shared.take_in(self.link_id, &self.computer_id, response) {
                            Taken::Change => {}
                            Taken::Answer(answer) => {
                                if let Some(waiting) = self.pending.pop_front() {
                                    let _ = waiting.send(*answer);
                                }
                            }
                            Taken::Read(session) => {
                                let (answer, _ignored) = oneshot::channel();
                                self.pending.push_back(answer);
                                let seen = Frame::request(&Request::Seen { session });
                                if let Err(error) = self.write(&seen).await {
                                    return lost(true, format!("write: {error}"));
                                }
                            }
                        }
                    }
                    Ok(Some(Frame::Output(bytes))) => {
                        let replies = self.shared.output(self.link_id, &bytes);
                        if !replies.is_empty()
                            && let Err(error) = self.write(&Frame::Input(replies)).await
                        {
                            return lost(true, format!("write: {error}"));
                        }
                    }
                    Ok(Some(Frame::Input(_))) => {}
                    Ok(None) => return lost(true, "the computer ended the stream"),
                    Err(error) => return lost(true, format!("read: {error}")),
                },
                command = rx.recv() => {
                    let written = match command {
                        None => return Ending::Stopped,
                        Some(Command::Ask { request, answer }) => {
                            self.pending.push_back(answer);
                            self.write(&Frame::request(&request)).await
                        }
                        Some(Command::Tell(request)) => self.write(&Frame::request(&request)).await,
                        Some(Command::Input(bytes)) => self.write(&Frame::Input(bytes)).await,
                    };
                    if let Err(error) = written {
                        return lost(true, format!("write: {error}"));
                    }
                }
            }
        }
    }
}

/// Whether `response` is an asynchronous push event that may interleave with setup
/// `Subscribe` + chunked `List` replies and should be replayed after `shared.listed(...)`.
fn is_push_change(response: &Response) -> bool {
    matches!(
        response,
        Response::SessionChanged { .. }
            | Response::GroupsChanged { .. }
            | Response::UsageChanged { .. }
            | Response::LastDevice { .. }
            | Response::Ended { .. }
    )
}

/// Whole frames from the computer, or how reading ended.
type Frames = mpsc::Receiver<Result<Option<Frame>, hq_protocol::FrameError>>;

/// Reads frames whole in a task of its own and hands them over a channel. Reading a frame is
/// two `read_exact` calls, which lose bytes if dropped halfway, so `read_frame` must never be one
/// side of a `select!` (fix-phone-scroll-link D4). The task ends after the stream does.
fn read_frames<R>(mut recv: R) -> (Frames, tokio::task::JoinHandle<()>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    let (frames_tx, frames) = mpsc::channel(16);
    let reader = tokio::spawn(async move {
        loop {
            let frame = hq_remote::read_frame(&mut recv).await;
            let more = matches!(frame, Ok(Some(_)));
            if frames_tx.send(frame).await.is_err() || !more {
                break;
            }
        }
    });
    (frames, reader)
}

fn lost(was_connected: bool, why: impl Into<String>) -> Ending {
    Ending::Lost {
        was_connected,
        why: why.into(),
    }
}

/// The phone's log line for how a link ended: connection events only, never a session, input or
/// output (fix-phone-scroll-link D1).
fn ending_line(ending: &Ending) -> String {
    match ending {
        Ending::Lost {
            was_connected: true,
            why,
        } => format!("link lost: {why}"),
        Ending::Lost {
            was_connected: false,
            why,
        } => format!("link not made: {why}"),
        Ending::Final(status) => format!("link gave up: {}", final_reason(status)),
        Ending::Stopped => "link stopped by the app".to_owned(),
    }
}

fn final_reason(status: &LinkStatus) -> &'static str {
    match status {
        LinkStatus::NotKnown => "the computer no longer knows this phone",
        LinkStatus::ComputerTooOld { .. } => "the computer runs an older Headquarter",
        LinkStatus::AppTooOld { .. } => "the computer runs a newer Headquarter",
        _ => "no computer to reach",
    }
}

/// Whether the connection runs through a relay or directly.
pub(crate) fn path_kind(connection: &Connection) -> &'static str {
    let paths = connection.paths();
    match paths.iter().find(|path| path.is_selected()) {
        Some(path) if path.is_relay() => "relayed",
        Some(_) => "direct",
        None => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_command_mid_frame_loses_no_bytes() {
        let (mut computer, phone) = tokio::io::duplex(64);
        let (mut frames, _reader) = read_frames(phone);
        let first = Frame::Output(vec![7; 300]);
        let second = Frame::Output(vec![9; 40]);
        let mut wire = Vec::new();
        hq_remote::write_frame(&mut wire, &first).await.unwrap();
        hq_remote::write_frame(&mut wire, &second).await.unwrap();
        // The computer sends the frames a few bytes at a time while commands keep winning the
        // race, as a drag's scroll commands do.
        let sender = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            for chunk in wire.chunks(7) {
                computer.write_all(chunk).await.unwrap();
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            computer
        });
        let mut ticks = tokio::time::interval(Duration::from_micros(100));
        let mut got = Vec::new();
        while got.len() < 2 {
            tokio::select! {
                frame = frames.recv() => got.push(frame.unwrap().unwrap().unwrap()),
                _ = ticks.tick() => {}
            }
        }
        assert_eq!(got, [first, second]);
        drop(sender.await.unwrap());
        assert!(
            matches!(frames.recv().await, Some(Ok(None))),
            "the end of the stream comes through"
        );
    }

    #[test]
    fn each_ending_has_one_log_line_without_content() {
        assert_eq!(
            ending_line(&lost(
                true,
                "read: connection error: timed out; path relayed; connected 41 s"
            )),
            "link lost: read: connection error: timed out; path relayed; connected 41 s"
        );
        assert_eq!(
            ending_line(&lost(false, "dial: no route")),
            "link not made: dial: no route"
        );
        assert_eq!(ending_line(&Ending::Stopped), "link stopped by the app");
        assert_eq!(
            ending_line(&Ending::Final(LinkStatus::ComputerTooOld {
                version: "0.1.13".into()
            })),
            "link gave up: the computer runs an older Headquarter",
            "no version or name in the line"
        );
        assert_eq!(
            ending_line(&Ending::Final(LinkStatus::NotKnown)),
            "link gave up: the computer no longer knows this phone"
        );
    }

    #[test]
    fn a_version_difference_names_the_side_to_update() {
        assert_eq!(mismatch(PROTOCOL_VERSION, "0.1.14".into()), None);
        assert_eq!(
            mismatch(PROTOCOL_VERSION - 1, "0.1.13".into()),
            Some(LinkStatus::ComputerTooOld {
                version: "0.1.13".into()
            })
        );
        assert_eq!(
            mismatch(PROTOCOL_VERSION + 1, "0.2.0".into()),
            Some(LinkStatus::AppTooOld {
                version: "0.2.0".into()
            })
        );
    }

    #[test]
    fn a_computer_is_dialled_through_its_relay_and_addresses() {
        let host = SecretKey::generate().public();
        let computer = Computer {
            id: host.to_string(),
            name: "MacBook".into(),
            relay: Some("https://relay.example.com./".into()),
            addrs: vec!["192.168.1.5:41000".into()],
            paired_at: 1,
            last_seen_at: None,
        };
        let addr = address(&computer).unwrap();
        assert_eq!(addr.id, host);
        assert_eq!(addr.relay_urls().count(), 1);
        assert_eq!(addr.ip_addrs().count(), 1);
        let unknown = Computer {
            id: "not a key".into(),
            ..computer
        };
        assert!(address(&unknown).is_none());
    }

    #[test]
    fn fallback_dial_uses_all_n0_relays_for_n0_hosts_and_none_for_own_relays() {
        let host = SecretKey::generate().public();
        let n0_computer = Computer {
            id: host.to_string(),
            name: "MacBook".into(),
            relay: Some("https://euc1-1.relay.n0.iroh.link./".into()),
            addrs: Vec::new(),
            paired_at: 1,
            last_seen_at: None,
        };
        if std::env::var("HQ_REMOTE_RELAYS").as_deref() != Ok("none") {
            let (relays, addr) = fallback_target(&n0_computer).expect("n0 fallback");
            assert_eq!(relays, Relays::Default);
            assert_eq!(
                addr.relay_urls().count(),
                hq_remote::default_n0_relays().len()
            );
        }
        let own_computer = Computer {
            relay: Some("https://relay.example.com./".into()),
            ..n0_computer
        };
        assert!(fallback_target(&own_computer).is_none());
    }

    #[tokio::test]
    async fn a_changed_network_ends_the_wait_for_the_next_try() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let changes = watch::Sender::new(0u64);
        let mut network = changes.subscribe();
        changes.send_modify(|count| *count += 1);
        assert_eq!(
            wait_to_retry(&mut rx, &mut network, Duration::from_millis(20)).await,
            Wait::Over,
            "a change before the wait is not news"
        );
        let long = Duration::from_secs(600);
        let (waited, ()) = tokio::join!(wait_to_retry(&mut rx, &mut network, long), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            changes.send_modify(|count| *count += 1);
        });
        assert_eq!(waited, Wait::NetworkChanged);
        drop(tx);
        assert_eq!(
            wait_to_retry(&mut rx, &mut network, long).await,
            Wait::Stopped
        );
    }
}
