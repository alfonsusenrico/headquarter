//! Connection to the Headquarter host, starting it on demand. Shared by the `hq`
//! command and the desktop app. A connection runs over this computer's socket, or over a
//! stream of a remote link to a paired host on another computer
//! (add-remote-desktop-client D4); either way the calls block as before.

use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::Path;
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use anyhow::Context;
use anyhow::{Result, anyhow, bail};
use hq_protocol::{
    AgentUsage, ErrorCode, Footprint, Frame, GroupColor, GroupInfo, PROTOCOL_VERSION, RemoveWay,
    Request, Response, SessionFootprint, SessionInfo, host_protocol_in_refusal, read_frame,
    write_frame,
};
use hq_signals::details::SessionDetails;
use hq_signals::event::Agent;
pub use hq_signals::paths::HostPaths;

/// How long a client waits for a host it just started to accept connections. It covers
/// a host that first waits for a stopping one to exit (fix-host-start-after-stop); the
/// wait ends as soon as the host answers.
#[cfg(unix)]
const START_TIMEOUT: Duration = Duration::from_secs(12);

/// The host a client talks to: this computer's, through its socket, or a paired host on
/// another computer, through a remote link. The host runs on Unix only, so elsewhere a
/// client has remote hosts only (add-windows-client D1).
#[derive(Clone)]
pub enum Host {
    #[cfg(unix)]
    Local(HostPaths),
    Remote(Link),
}

pub use hq_remote::client::{HostAddress, Link, LinkError, Welcome};

impl Host {
    /// The remote link, for a paired host on another computer.
    pub fn link(&self) -> Option<&Link> {
        match self {
            #[cfg(unix)]
            Host::Local(_) => None,
            Host::Remote(link) => Some(link),
        }
    }
}

/// Something a client can be connected to.
pub trait Connect {
    /// Connects to a running host without starting one.
    fn connect(&self) -> Result<Client>;
    /// Connects, starting this computer's host when none runs.
    fn connect_or_start(&self) -> Result<Client>;
}

#[cfg(unix)]
impl Connect for HostPaths {
    fn connect(&self) -> Result<Client> {
        Client::connect(self)
    }

    fn connect_or_start(&self) -> Result<Client> {
        Client::connect_or_start(self)
    }
}

impl Connect for Host {
    fn connect(&self) -> Result<Client> {
        match self {
            #[cfg(unix)]
            Host::Local(paths) => Client::connect(paths),
            Host::Remote(link) => Client::over_link(link),
        }
    }

    /// A remote host is never started from here; it runs on its own computer.
    fn connect_or_start(&self) -> Result<Client> {
        match self {
            #[cfg(unix)]
            Host::Local(paths) => Client::connect_or_start(paths),
            Host::Remote(link) => Client::over_link(link),
        }
    }
}

/// The receiving side of a connection.
pub enum Stream {
    #[cfg(unix)]
    Local(UnixStream),
    Remote(hq_remote::client::Reader),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Local(stream) => stream.read(buf),
            Stream::Remote(reader) => reader.read(buf),
        }
    }
}

enum WriterKind {
    #[cfg(unix)]
    Local(UnixStream),
    Remote(hq_remote::client::Writer),
}

impl Write for WriterKind {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            WriterKind::Local(stream) => stream.write(buf),
            WriterKind::Remote(writer) => writer.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            WriterKind::Local(stream) => stream.flush(),
            WriterKind::Remote(writer) => writer.flush(),
        }
    }
}

/// The sending side of a connection; clones share it.
#[derive(Clone)]
pub struct Writer(Arc<Mutex<WriterKind>>);

impl Writer {
    fn lock(&self) -> std::sync::MutexGuard<'_, WriterKind> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Another handle on the same connection.
    pub fn try_clone(&self) -> io::Result<Writer> {
        Ok(self.clone())
    }

    /// Writes a whole frame atomically under one lock so cloned writers never interleave.
    pub fn write_frame(&self, frame: &Frame) -> Result<(), hq_protocol::FrameError> {
        let mut guard = self.lock();
        write_frame(&mut *guard, frame)
    }

    /// Ends the connection both ways, so a reader blocked on it returns.
    pub fn shutdown(&self) {
        match &mut *self.lock() {
            #[cfg(unix)]
            WriterKind::Local(stream) => {
                let _ = stream.shutdown(Shutdown::Both);
            }
            WriterKind::Remote(writer) => writer.finish(),
        }
    }
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush()
    }
}

pub struct Client {
    pub reader: BufReader<Stream>,
    pub writer: Writer,
    /// The version the host named in its welcome; empty until it answered.
    pub host_version: String,
}

impl Client {
    /// A client on a new stream of `link`, greeted like a local one.
    pub fn over_link(link: &Link) -> Result<Client> {
        let (reader, writer) = link.open()?;
        let client = Client {
            reader: BufReader::new(Stream::Remote(reader)),
            writer: Writer(Arc::new(Mutex::new(WriterKind::Remote(writer)))),
            host_version: String::new(),
        };
        match client.hello(PROTOCOL_VERSION)? {
            Greeting::Welcome(client) => Ok(client),
            Greeting::OtherVersion { message, .. } => bail!(message),
        }
    }

    #[cfg(unix)]
    pub fn connect_or_start(paths: &HostPaths) -> Result<Client> {
        match Client::greet(paths, PROTOCOL_VERSION) {
            Ok(Greeting::Welcome(client)) => return Ok(client),
            // Starting another host would be refused; say why instead.
            Ok(Greeting::OtherVersion { message, .. }) => bail!(message),
            Err(_) => {}
        }
        start_host()?;
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            match Client::greet(paths, PROTOCOL_VERSION) {
                Ok(Greeting::Welcome(client)) => return Ok(client),
                Ok(Greeting::OtherVersion { message, .. }) => bail!(message),
                Err(error) if Instant::now() >= deadline => {
                    return Err(error).context("the Headquarter host did not start");
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    /// Connects to a running host without starting one.
    #[cfg(unix)]
    pub fn connect(paths: &HostPaths) -> Result<Client> {
        match Client::greet(paths, PROTOCOL_VERSION)? {
            Greeting::Welcome(client) => Ok(client),
            Greeting::OtherVersion { message, .. } => bail!(message),
        }
    }

    /// Connects and says `Hello` in `protocol`; an error means no host answered.
    #[cfg(unix)]
    pub fn greet(paths: &HostPaths, protocol: u32) -> Result<Greeting> {
        let stream = UnixStream::connect(&paths.control_socket)
            .with_context(|| format!("connect to {}", paths.control_socket.display()))?;
        let writer = stream.try_clone()?;
        let client = Client {
            reader: BufReader::new(Stream::Local(stream)),
            writer: Writer(Arc::new(Mutex::new(WriterKind::Local(writer)))),
            host_version: String::new(),
        };
        client.hello(protocol)
    }

    /// Says `Hello` in `protocol` on a new connection.
    fn hello(mut self, protocol: u32) -> Result<Greeting> {
        match self.request(&Request::Hello { protocol })? {
            Response::Welcome { version, .. } => {
                self.host_version = version;
                Ok(Greeting::Welcome(self))
            }
            Response::Error {
                code: ErrorCode::ProtocolMismatch,
                message,
            } => Ok(Greeting::OtherVersion {
                protocol: host_protocol_in_refusal(&message),
                message,
            }),
            Response::Error { message, .. } => bail!(message),
            other => bail!("unexpected greeting from the host: {other:?}"),
        }
    }

    pub fn send(&mut self, request: &Request) -> Result<()> {
        self.writer
            .write_frame(&Frame::request(request))
            .map_err(|error| anyhow!(error))
    }

    /// Sends a request and returns the next control response.
    pub fn request(&mut self, request: &Request) -> Result<Response> {
        self.send(request)?;
        self.next_response()
    }

    pub fn next_response(&mut self) -> Result<Response> {
        loop {
            match read_frame(&mut self.reader).map_err(|error| anyhow!(error))? {
                Some(Frame::Control(bytes)) => {
                    return Response::parse(&bytes).map_err(|error| anyhow!(error));
                }
                Some(_) => continue,
                None => bail!("the Headquarter host closed the connection"),
            }
        }
    }
}

/// How a running host answered a client's `Hello`.
pub enum Greeting {
    Welcome(Client),
    /// The host speaks another protocol version; `protocol` is that version when the
    /// refusal names it.
    OtherVersion {
        protocol: Option<u32>,
        message: String,
    },
}

/// Stops a host that speaks protocol `protocol`, with the `Hello` and `Stop` every
/// version understands. Its sessions end with it.
#[cfg(unix)]
pub fn stop_other_version(paths: &HostPaths, protocol: u32) -> Result<()> {
    let mut client = match Client::greet(paths, protocol)? {
        Greeting::Welcome(client) => client,
        Greeting::OtherVersion { message, .. } => bail!(message),
    };
    match client.request(&Request::Stop {})? {
        Response::Error { message, .. } => bail!(message),
        _ => Ok(()),
    }
}

/// Every session the host knows, with the owner's groups.
pub struct Catalog {
    pub sessions: Vec<SessionInfo>,
    pub groups: Vec<GroupInfo>,
    /// Usage readings, when the feed was opened with usage.
    pub usage: Vec<AgentUsage>,
}

/// A change the host reports to subscribers.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Session(SessionInfo),
    /// Every group, in the owner's order, after a change.
    Groups(Vec<GroupInfo>),
    /// Every agent's usage after a new reading.
    Usage(Vec<AgentUsage>),
    /// The followed session's details.
    Details {
        session: String,
        details: SessionDetails,
    },
    /// Whether this client is the host's last device used (add-phone-notifications D1).
    LastDevice(bool),
}

/// Tells the host what this feed's client shows: which session's details, and whether
/// its window can be seen. Writes on the feed's connection, so the answers arrive
/// through the feed.
pub struct FeedControl {
    writer: Writer,
}

impl FeedControl {
    pub fn follow(&mut self, session: Option<&str>) -> Result<()> {
        self.send(&Request::FollowDetails {
            session: session.map(str::to_owned),
        })
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<()> {
        self.send(&Request::Visible { visible })
    }

    /// Tells the host the owner interacted with this client (add-phone-notifications D1).
    pub fn interact(&mut self) -> Result<()> {
        self.send(&Request::Interact {})
    }

    fn send(&mut self, request: &Request) -> Result<()> {
        self.writer
            .write_frame(&Frame::request(request))
            .map_err(|error| anyhow!(error))
    }
}

/// Every session, then each change as the host reports it.
pub struct SessionFeed {
    client: Client,
    /// Changes that arrived before the opening answers, reported first and in order.
    early: VecDeque<Change>,
}

impl SessionFeed {
    /// Connects (starting the host if needed), subscribes, and lists every session;
    /// with `usage`, also reads usage and follows its changes.
    pub fn open(host: &impl Connect, usage: bool) -> Result<(SessionFeed, Catalog)> {
        SessionFeed::start(host.connect_or_start()?, usage)
    }

    /// Subscribes before listing: the host tells only subscribers about a change, so
    /// one made between a list and a later subscription would never reach this client.
    fn start(client: Client, usage: bool) -> Result<(SessionFeed, Catalog)> {
        let mut feed = SessionFeed {
            client,
            early: VecDeque::new(),
        };
        match feed.answer(&Request::Subscribe { usage })? {
            Response::Done => {}
            other => bail!("unexpected answer to subscribe: {other:?}"),
        }
        let (sessions, groups) = feed.list_all()?;
        let usage_now = if usage {
            match feed.answer(&Request::Usage {})? {
                Response::Usage { agents } => agents,
                other => bail!("unexpected answer to usage: {other:?}"),
            }
        } else {
            Vec::new()
        };
        let catalog = Catalog {
            sessions,
            groups,
            usage: usage_now,
        };
        Ok((feed, catalog))
    }

    /// Sends `Request::List` and reassembles either a single `Sessions` response or
    /// streamed `SessionsChunk` frames (protocol 18), preserving earlier change events.
    fn list_all(&mut self) -> Result<(Vec<SessionInfo>, Vec<GroupInfo>)> {
        match self.answer(&Request::List {})? {
            Response::Sessions { sessions, groups } => Ok((sessions, groups)),
            Response::SessionsChunk {
                mut sessions,
                mut groups,
                mut done,
            } => {
                while !done {
                    match self.next_answer()? {
                        Response::SessionsChunk {
                            sessions: more,
                            groups: more_groups,
                            done: chunk_done,
                        } => {
                            sessions.extend(more);
                            if groups.is_empty() && !more_groups.is_empty() {
                                groups = more_groups;
                            }
                            done = chunk_done;
                        }
                        other => bail!("unexpected answer during chunked list: {other:?}"),
                    }
                }
                Ok((sessions, groups))
            }
            other => bail!("unexpected answer to list: {other:?}"),
        }
    }

    /// Sends `request` and returns its answer, keeping the changes that arrive first.
    fn answer(&mut self, request: &Request) -> Result<Response> {
        self.client.send(request)?;
        self.next_answer()
    }

    fn next_answer(&mut self) -> Result<Response> {
        loop {
            match incoming(self.client.next_response()?) {
                Incoming::Change(change) => self.early.push_back(change),
                Incoming::Answer(response) => return expect_ok(response),
            }
        }
    }

    /// A handle for telling the host what this feed's client shows.
    pub fn control(&self) -> Result<FeedControl> {
        Ok(FeedControl {
            writer: self.client.writer.try_clone()?,
        })
    }

    /// The next change, or `None` when the host closes the connection.
    pub fn next_change(&mut self) -> Result<Option<Change>> {
        if let Some(change) = self.early.pop_front() {
            return Ok(Some(change));
        }
        loop {
            let frame = read_frame(&mut self.client.reader).map_err(|error| anyhow!(error))?;
            match frame {
                Some(Frame::Control(bytes)) => {
                    if let Ok(Incoming::Change(change)) = Response::parse(&bytes).map(incoming) {
                        return Ok(Some(change));
                    }
                }
                Some(_) => {}
                None => return Ok(None),
            }
        }
    }
}

/// What the host sent a feed: a change, or the answer to the feed's request.
enum Incoming {
    Change(Change),
    Answer(Response),
}

fn incoming(response: Response) -> Incoming {
    match response {
        Response::SessionChanged { session } => Incoming::Change(Change::Session(session)),
        Response::GroupsChanged { groups } => Incoming::Change(Change::Groups(groups)),
        Response::UsageChanged { agents } => Incoming::Change(Change::Usage(agents)),
        Response::DetailsChanged { session, details } => {
            Incoming::Change(Change::Details { session, details })
        }
        Response::LastDevice { here } => Incoming::Change(Change::LastDevice(here)),
        other => Incoming::Answer(other),
    }
}

/// Sends a request whose success answer is `Done`.
fn request_done(host: &impl Connect, request: &Request) -> Result<()> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(request)?)? {
        Response::Done => Ok(()),
        other => bail!("unexpected answer: {other:?}"),
    }
}

/// Puts sessions (names or id prefixes) in the sidebar; all or nothing.
pub fn add_to_sidebar(host: &impl Connect, sessions: &[String]) -> Result<()> {
    request_done(
        host,
        &Request::Add {
            sessions: sessions.to_vec(),
        },
    )
}

/// Takes sessions out of the sidebar; their history is untouched.
pub fn remove_from_sidebar(host: &impl Connect, sessions: &[String]) -> Result<()> {
    request_done(
        host,
        &Request::Remove {
            sessions: sessions.to_vec(),
        },
    )
}

/// Adds a group after the others, named `name` or "New Group #n"; with `session`, that
/// sidebar session moves into it.
pub fn new_group(
    host: &impl Connect,
    name: Option<&str>,
    session: Option<&str>,
) -> Result<GroupInfo> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::NewGroup {
        name: name.map(str::to_owned),
        session: session.map(str::to_owned),
    })?;
    match expect_ok(response)? {
        Response::GroupCreated { group } => Ok(group),
        other => bail!("unexpected answer to new group: {other:?}"),
    }
}

pub fn rename_group(host: &impl Connect, group: i64, name: &str) -> Result<()> {
    request_done(
        host,
        &Request::RenameGroup {
            group,
            name: name.to_owned(),
        },
    )
}

/// Deletes a group; its sessions stay in the sidebar, in no group.
pub fn delete_group(host: &impl Connect, group: i64) -> Result<()> {
    request_done(host, &Request::DeleteGroup { group })
}

/// Moves a group to just before `before`, or to the end.
pub fn move_group(host: &impl Connect, group: i64, before: Option<i64>) -> Result<()> {
    request_done(host, &Request::MoveGroup { group, before })
}

pub fn collapse_group(host: &impl Connect, group: i64, collapsed: bool) -> Result<()> {
    request_done(host, &Request::CollapseGroup { group, collapsed })
}

/// Picks a group's colour by palette name, or `None` for automatic.
pub fn set_group_color(host: &impl Connect, group: i64, color: Option<GroupColor>) -> Result<()> {
    request_done(
        host,
        &Request::SetGroupColor {
            group,
            color: color.map(|color| color.name().to_owned()),
        },
    )
}

/// Puts a sidebar session in a group, or in none.
pub fn set_group(host: &impl Connect, session: &str, group: Option<i64>) -> Result<()> {
    request_done(
        host,
        &Request::SetGroup {
            session: session.to_owned(),
            group,
        },
    )
}

/// A remote control request (status, on or off, devices, removal); errors become `Err`.
pub fn remote(host: &impl Connect, request: &Request) -> Result<Response> {
    let mut client = host.connect_or_start()?;
    expect_ok(client.request(request)?)
}

/// Asks the host for a pairing code and its lifetime in seconds. The returned client hears
/// when the code is used or expires; closing it withdraws the code (add-remote-gateway D13).
pub fn begin_pairing(host: &impl Connect) -> Result<(Client, String, u64)> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(&Request::RemotePair {})?)? {
        Response::RemotePairing {
            code,
            expires_in_secs,
        } => Ok((client, code, expires_in_secs)),
        other => bail!("unexpected answer from the host: {other:?}"),
    }
}

/// Tells the host the owner has seen the session's latest state.
pub fn mark_seen(host: &impl Connect, session: &str) -> Result<()> {
    request_done(
        host,
        &Request::Seen {
            session: session.to_owned(),
        },
    )
}

pub fn rename(host: &impl Connect, session: &str, name: &str) -> Result<()> {
    request_done(
        host,
        &Request::Rename {
            session: session.to_owned(),
            name: name.to_owned(),
        },
    )
}

/// Closes a session: its agent is stopped with its own keys and the session leaves the
/// sidebar once the agent has exited.
pub fn close(host: &impl Connect, session: &str) -> Result<()> {
    request_done(
        host,
        &Request::Close {
            session: session.to_owned(),
        },
    )
}

/// Stops the host and every session it runs; those running start again with the next
/// host (add-inactive-sessions).
pub fn stop_host(host: &impl Connect) -> Result<()> {
    let mut client = host.connect()?;
    match expect_ok(client.request(&Request::Stop {})?)? {
        Response::Done => Ok(()),
        other => bail!("unexpected answer: {other:?}"),
    }
}

/// The version of the running host, without starting one.
pub fn host_version(host: &impl Connect) -> Result<String> {
    Ok(host.connect()?.host_version)
}

/// Every enabled agent's usage, read now when due.
pub fn usage(host: &impl Connect) -> Result<Vec<AgentUsage>> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(&Request::Usage {})?)? {
        Response::Usage { agents } => Ok(agents),
        other => bail!("unexpected answer to usage: {other:?}"),
    }
}

/// Asks for a new reading; subscribers to usage receive it.
pub fn refresh_usage(host: &impl Connect) -> Result<()> {
    request_done(host, &Request::RefreshUsage {})
}

/// The host's own CPU and memory, and each running session's (add-usage-window D1).
pub fn resources(host: &impl Connect) -> Result<(Footprint, Vec<SessionFootprint>)> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(&Request::Resources {})?)? {
        Response::Resources { host, sessions } => Ok((host, sessions)),
        other => bail!("unexpected answer to resources: {other:?}"),
    }
}

/// Removes a past conversation from its agent, the way that agent allows.
pub fn remove_conversation(host: &impl Connect, session: &str, way: RemoveWay) -> Result<()> {
    request_done(
        host,
        &Request::RemoveConversation {
            session: session.to_owned(),
            way,
        },
    )
}

/// Lists every session and group from `host`, transparently reassembling chunked
/// `SessionsChunk` streams for large catalogs (protocol 18).
pub fn list(host: &impl Connect) -> Result<(Vec<SessionInfo>, Vec<GroupInfo>)> {
    let mut client = host.connect_or_start()?;
    collect_list(&mut client)
}

/// Sends `Request::List` on an existing `Client` and collects `Sessions` or sequential
/// `SessionsChunk` frames until `done` is true.
pub fn collect_list(client: &mut Client) -> Result<(Vec<SessionInfo>, Vec<GroupInfo>)> {
    match expect_ok(client.request(&Request::List {})?)? {
        Response::Sessions { sessions, groups } => Ok((sessions, groups)),
        Response::SessionsChunk {
            mut sessions,
            mut groups,
            mut done,
        } => {
            while !done {
                match expect_ok(client.next_response()?)? {
                    Response::SessionsChunk {
                        sessions: more,
                        groups: more_groups,
                        done: chunk_done,
                    } => {
                        sessions.extend(more);
                        if groups.is_empty() && !more_groups.is_empty() {
                            groups = more_groups;
                        }
                        done = chunk_done;
                    }
                    other => bail!("unexpected answer during chunked list: {other:?}"),
                }
            }
            Ok((sessions, groups))
        }
        other => bail!("unexpected answer to list: {other:?}"),
    }
}

/// Continues an ended session's conversation in Headquarter.
pub fn resume(host: &impl Connect, session: &str) -> Result<SessionInfo> {
    resume_in_folder(host, session, None)
}

/// Continues an ended session's conversation, optionally relocating it to `cwd`
/// (Codex and Antigravity only; protocol 18).
pub fn resume_in_folder(
    host: &impl Connect,
    session: &str,
    cwd: Option<&Path>,
) -> Result<SessionInfo> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::Resume {
        session: session.to_owned(),
        term: Some("xterm-256color".to_owned()),
        cwd: cwd.map(|path| path.to_string_lossy().into_owned()),
    })?;
    match expect_ok(response)? {
        Response::Created { session } => Ok(session),
        other => bail!("unexpected answer to resume: {other:?}"),
    }
}

/// Stops a conversation running in Claude Code's background and resumes it in Headquarter.
pub fn bring_in(host: &impl Connect, session: &str) -> Result<SessionInfo> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::BringIn {
        session: session.to_owned(),
        term: Some("xterm-256color".to_owned()),
    })?;
    match expect_ok(response)? {
        Response::Created { session } => Ok(session),
        other => bail!("unexpected answer to bring in: {other:?}"),
    }
}

/// Starts `agent` in `folder` as a hosted session, in `group` when given.
pub fn create_session(
    host: &impl Connect,
    agent: Agent,
    folder: &Path,
    group: Option<i64>,
) -> Result<SessionInfo> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::New {
        agent,
        cwd: folder.to_string_lossy().into_owned(),
        args: Vec::new(),
        term: Some("xterm-256color".to_owned()),
        name: None,
        group,
    })?;
    match expect_ok(response)? {
        Response::Created { session } => Ok(session),
        other => bail!("unexpected answer to new: {other:?}"),
    }
}

/// Attaches to a session; the returned client then carries its output and input.
pub fn attach(host: &impl Connect, session: &str, cols: u16, rows: u16) -> Result<Client> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::Attach {
        session: session.to_owned(),
        cols,
        rows,
    })?;
    match expect_ok(response)? {
        Response::Attached { .. } => Ok(client),
        other => bail!("unexpected answer to attach: {other:?}"),
    }
}

/// Attaches to a session's shell, starting it in the session's folder if needed.
pub fn attach_shell(host: &impl Connect, session: &str, cols: u16, rows: u16) -> Result<Client> {
    let mut client = host.connect_or_start()?;
    let response = client.request(&Request::AttachShell {
        session: session.to_owned(),
        cols,
        rows,
    })?;
    match expect_ok(response)? {
        Response::Attached { .. } => Ok(client),
        other => bail!("unexpected answer to attach shell: {other:?}"),
    }
}

/// Ends a session's shell, if one runs.
pub fn close_shell(host: &impl Connect, session: &str) -> Result<()> {
    request_done(
        host,
        &Request::CloseShell {
            session: session.to_owned(),
        },
    )
}

/// Bytes in each input frame of an upload: small enough that progress moves often over a
/// relay, well under `MAX_PAYLOAD`.
const UPLOAD_CHUNK: usize = 256 * 1024;

/// Sends an image for `session` to the host on a connection of its own and returns where
/// the host saved it, as the host's computer names it (add-image-upload D1). `sent` hears the
/// bytes sent so far.
pub fn upload_image(
    host: &impl Connect,
    session: &str,
    image: &[u8],
    mut sent: impl FnMut(u64),
) -> Result<String> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(&Request::Upload {
        session: session.to_owned(),
        size: image.len() as u64,
    })?)? {
        Response::UploadReady {} => {}
        other => bail!("unexpected answer to upload: {other:?}"),
    }
    let mut done = 0u64;
    for chunk in image.chunks(UPLOAD_CHUNK) {
        client
            .writer
            .write_frame(&Frame::Input(chunk.to_vec()))
            .map_err(|error| anyhow!(error))?;
        done += chunk.len() as u64;
        sent(done);
    }
    match expect_ok(client.next_response()?)? {
        Response::Uploaded { path } => Ok(path),
        other => bail!("unexpected answer to upload: {other:?}"),
    }
}

/// A folder's subfolders on the host's computer, and the host's home folder; an empty
/// `path` lists the home folder (add-remote-desktop-client D7).
pub struct Folder {
    pub home: String,
    pub path: String,
    pub folders: Vec<String>,
}

pub fn list_folder(host: &impl Connect, path: &str) -> Result<Folder> {
    let mut client = host.connect_or_start()?;
    match expect_ok(client.request(&Request::ListFolder {
        path: path.to_owned(),
    })?)? {
        Response::Folder {
            home,
            path,
            folders,
        } => Ok(Folder {
            home,
            path,
            folders,
        }),
        other => bail!("unexpected answer to list folder: {other:?}"),
    }
}

/// Folders under the host's home folder, handed to `send` in batches until it returns
/// false or the host has walked them all.
pub fn find_folders(host: &impl Connect, mut send: impl FnMut(Vec<String>) -> bool) -> Result<()> {
    let mut client = host.connect_or_start()?;
    client.send(&Request::FindFolders {})?;
    loop {
        match expect_ok(client.next_response()?)? {
            Response::FoundFolders { folders, done } => {
                if !folders.is_empty() && !send(folders) {
                    return Ok(());
                }
                if done {
                    return Ok(());
                }
            }
            other => bail!("unexpected answer to find folders: {other:?}"),
        }
    }
}

/// Turns an error response into an error for the caller.
pub fn expect_ok(response: Response) -> Result<Response> {
    match response {
        Response::Error { code, message, .. } => Err(Refused { code, message }.into()),
        other => Ok(other),
    }
}

/// The host refused a request: why, in its words, and its code, so a client can act on a
/// particular refusal (`anyhow::Error::downcast_ref`).
#[derive(Debug)]
pub struct Refused {
    pub code: ErrorCode,
    pub message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refused {}

/// Starts the host as `<hq> daemon`, where `<hq>` is this executable when it is `hq`
/// (or `headquarter`), or the `hq` beside it otherwise (the desktop app).
/// The `hq` that runs this computer's host (split-host-and-app-install D3): this program
/// when it is `hq`; else `HQ_HOST_BIN`, the `hq` beside this program (development builds),
/// the one the installer recorded, or `~/.local/bin/hq`. `None` when the host is not
/// installed here: the app then shows paired hosts only and never starts one.
#[cfg(unix)]
pub fn host_binary() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if name == "hq" || name == "headquarter" {
        return Some(exe);
    }
    let home = hq_signals::paths::home();
    let recorded = home.as_ref().and_then(|home| {
        std::fs::read_to_string(home.join(".local/share/headquarter/install-manifest")).ok()
    });
    host_binary_from(
        std::env::var_os("HQ_HOST_BIN").map(std::path::PathBuf::from),
        &exe,
        recorded.as_deref(),
        home.as_deref(),
    )
}

/// The first of `host_binary`'s places that holds an executable file.
#[cfg(unix)]
fn host_binary_from(
    named: Option<std::path::PathBuf>,
    exe: &Path,
    recorded: Option<&str>,
    home: Option<&Path>,
) -> Option<std::path::PathBuf> {
    let in_record = recorded.and_then(|manifest| {
        manifest
            .lines()
            .map(Path::new)
            .find(|path| path.file_name().is_some_and(|name| name == "hq"))
            .map(Path::to_path_buf)
    });
    named
        .into_iter()
        .chain([exe.with_file_name("hq")])
        .chain(in_record)
        .chain(home.map(|home| home.join(".local/bin/hq")))
        .find(|path| is_executable(path))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(unix)]
fn start_host() -> Result<()> {
    let hq = host_binary()
        .ok_or_else(|| anyhow!("Headquarter's host is not installed on this computer"))?;
    Command::new(hq)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("start the Headquarter host")?;
    Ok(())
}

// The tests use a Unix socket pair and Unix permissions.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_found_in_order_and_only_where_it_is_installed() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("hq-host-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let place = |relative: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let home = root.join("home");
        let app = root.join("Applications/Headquarter.app/Contents/MacOS/headquarter-app");
        let none = host_binary_from(None, &app, None, Some(&home));
        assert_eq!(none, None, "nothing installed: no host");
        let default = place("home/.local/bin/hq");
        assert_eq!(
            host_binary_from(None, &app, None, Some(&home)),
            Some(default.clone())
        );
        let recorded = place("custom/bin/hq");
        let manifest = format!("{}\n{}\n", recorded.display(), app.display());
        assert_eq!(
            host_binary_from(None, &app, Some(&manifest), Some(&home)),
            Some(recorded.clone()),
            "the install record before the default place"
        );
        let beside = place("Applications/Headquarter.app/Contents/MacOS/hq");
        assert_eq!(
            host_binary_from(None, &app, Some(&manifest), Some(&home)),
            Some(beside),
            "a development build's own hq first"
        );
        let named = place("named/hq");
        assert_eq!(
            host_binary_from(Some(named.clone()), &app, Some(&manifest), Some(&home)),
            Some(named)
        );
        let missing = root.join("nowhere/hq");
        let _ = std::fs::remove_file(root.join("Applications/Headquarter.app/Contents/MacOS/hq"));
        assert_eq!(
            host_binary_from(Some(missing), &app, Some(&manifest), Some(&home)),
            Some(recorded),
            "a named hq that is not there is passed over"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    use hq_protocol::{External, Origin};
    use hq_signals::status::Status;

    fn session(external: Option<External>) -> SessionInfo {
        SessionInfo {
            id: "row-1".to_owned(),
            agent: Agent::Claude,
            cwd: "/w".to_owned(),
            name: "claude-1".to_owned(),
            agent_session_id: Some("conv-1".to_owned()),
            status: Status::Inactive,
            needs_reason: None,
            created_at: 0,
            last_activity_at: 0,
            ended_at: None,
            live: false,
            origin: Origin::History,
            title: None,
            external,
            in_sidebar: false,
            group: None,
            owner_named: false,
            starting: false,
            start_error: None,
            offered: true,
            phone: None,
            background: Default::default(),
            review: false,
            folder_exists: true,
        }
    }

    /// Answers like the host, with the outside scan linking the row to a process in
    /// another terminal right after the list is answered. Like the host, it tells only
    /// subscribed connections about the change.
    fn host_linking_after_the_list(stream: UnixStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut send = |response: &Response| {
            write_frame(&mut writer, &Frame::response(response)).unwrap();
        };
        let mut subscribed = false;
        while let Ok(Some(Frame::Control(bytes))) = read_frame(&mut reader) {
            match Request::parse(&bytes).unwrap() {
                Request::List {} => {
                    send(&Response::Sessions {
                        sessions: vec![session(None)],
                        groups: Vec::new(),
                    });
                    if subscribed {
                        send(&Response::SessionChanged {
                            session: session(Some(External {
                                pid: Some(42),
                                status: Some(Status::Done),
                                background: false,
                            })),
                        });
                    }
                }
                Request::Usage {} => send(&Response::Usage { agents: Vec::new() }),
                Request::Subscribe { .. } => {
                    subscribed = true;
                    send(&Response::Done);
                }
                other => panic!("unexpected request {other:?}"),
            }
        }
    }

    #[test]
    fn a_change_while_the_feed_opens_is_not_lost() {
        let (near, far) = UnixStream::pair().unwrap();
        let host = std::thread::spawn(move || host_linking_after_the_list(far));
        let client = Client {
            reader: BufReader::new(Stream::Local(near.try_clone().unwrap())),
            writer: Writer(Arc::new(Mutex::new(WriterKind::Local(
                near.try_clone().unwrap(),
            )))),
            host_version: String::new(),
        };
        let (mut feed, catalog) = SessionFeed::start(client, true).unwrap();
        assert!(catalog.sessions[0].external.is_none());
        near.shutdown(std::net::Shutdown::Write).unwrap();
        host.join().unwrap();
        match feed.next_change().unwrap() {
            Some(Change::Session(session)) => assert!(session.external.is_some()),
            other => panic!("expected the link, got {other:?}"),
        }
    }
}
