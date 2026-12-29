//! One attached session: a connection to the host, the terminal model it feeds, and the
//! way back for input, replies and size changes. The host keeps the agent running when
//! this is dropped; only this view's attachment ends.

use std::cell::Cell;
use std::io::BufReader;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use alacritty_terminal::term::ClipboardType;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, ClipboardItem, Context, Task};
use hq_protocol::{Frame, Holder, Request, Response, SessionInfo, read_frame};

use super::model::{GridSize, TerminalModel};
use crate::hosts::HostId;
use crate::theme::Palette;

/// The size to attach at when the pane is never laid out (fix-reattach-redraw).
const INITIAL_SIZE: GridSize = GridSize {
    columns: 80,
    rows: 24,
};

/// How long to wait for the pane's first layout before attaching at `INITIAL_SIZE`.
const LAYOUT_WAIT: Duration = Duration::from_millis(500);

/// Bounds one UI-thread drain of queued PTY frames so streaming bursts coalesce into a
/// single redraw without starving input events.
const MAX_BATCH_EVENTS: usize = 64;
const MAX_BATCH_BYTES: usize = 256 * 1024;

fn incoming_bytes(item: &Incoming) -> usize {
    match item {
        Incoming::Output(bytes) => bytes.len(),
        _ => 0,
    }
}

enum Incoming {
    Connected(hq_client::Writer),
    Output(Vec<u8>),
    InUse(Holder),
    Ended(Option<u32>),
    Disconnected,
    Failed(String),
}

/// Bounded background writer for one terminal stream so a stalled remote QUIC link never
/// blocks the GPUI UI thread on keystrokes, resizes, or focus changes.
const WRITE_QUEUE: usize = 256;

struct StreamSender {
    writer: hq_client::Writer,
    tx: mpsc::SyncSender<Frame>,
}

impl StreamSender {
    fn spawn(writer: hq_client::Writer) -> StreamSender {
        let (tx, rx) = mpsc::sync_channel::<Frame>(WRITE_QUEUE);
        let send_writer = writer.clone();
        std::thread::spawn(move || {
            while let Ok(frame) = rx.recv() {
                if send_writer.write_frame(&frame).is_err() {
                    send_writer.shutdown();
                    break;
                }
            }
        });
        StreamSender { writer, tx }
    }

    fn send(&self, frame: Frame) -> bool {
        self.tx.try_send(frame).is_ok()
    }

    fn shutdown(&self) {
        self.writer.shutdown();
    }
}

pub struct TerminalSession {
    pub info: SessionInfo,
    /// The host the session runs on (add-merged-host-list D4).
    pub host: HostId,
    model: TerminalModel,
    writer: Option<StreamSender>,
    /// Why the pane shows no live agent: it ended, or the connection failed.
    pub ended: Option<String>,
    /// How many copies the agent has made (OSC 52), and the note for the latest, so
    /// the pane can say "Copied" for them too.
    pub agent_copies: (u64, String),
    /// When the owner last sent this session input: keys, a paste or a mouse report.
    last_input: Cell<Option<Instant>>,
    /// Attached to the session's shell rather than its agent (add-session-shell-panel).
    pub shell: bool,
    /// The client the agent's terminal is sized for, once the host says
    /// (fix-terminal-in-use-elsewhere D1).
    pub holder: Option<Holder>,
    /// The connection's way back, until it starts: at the pane's first size, so the agent
    /// never draws at a size the pane does not show (fix-reattach-redraw).
    unstarted: bool,
    incoming: UnboundedSender<Incoming>,
    reconnecting: bool,
    /// A timer waits for an update the agent has not ended.
    update_timer: bool,
    _reader: Task<()>,
    _layout_wait: Task<()>,
}

/// How long after the owner's input an agent's copy is still theirs.
const AGENT_COPY_WINDOW: Duration = Duration::from_secs(2);

/// Whether an agent's copy follows the owner's input closely enough to be what they
/// asked for. Claude Code sends its last selection again whenever it redraws, as when
/// a session is opened; such a copy must not take the clipboard
/// (fix-agent-copy-after-input).
fn accepts_agent_copy(last_input: Option<Instant>, now: Instant) -> bool {
    last_input.is_some_and(|at| now.saturating_duration_since(at) <= AGENT_COPY_WINDOW)
}

impl TerminalSession {
    pub fn attach(
        info: SessionInfo,
        host: HostId,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::connect(info, host, palette, false, cx)
    }

    /// Attaches to the session's shell, which the host starts if none runs.
    pub fn attach_shell(
        info: SessionInfo,
        host: HostId,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::connect(info, host, palette, true, cx)
    }

    fn connect(
        info: SessionInfo,
        host: HostId,
        palette: Palette,
        shell: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = unbounded();
        let layout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAYOUT_WAIT).await;
            let _ = this.update(cx, |session, _| session.start(INITIAL_SIZE));
        });
        let reader = cx.spawn(async move |this, cx| {
            let mut batch = Vec::with_capacity(8);
            while let Some(first) = rx.next().await {
                batch.clear();
                let mut bytes = incoming_bytes(&first);
                batch.push(first);
                while batch.len() < MAX_BATCH_EVENTS && bytes < MAX_BATCH_BYTES {
                    match rx.try_recv() {
                        Ok(item) => {
                            bytes += incoming_bytes(&item);
                            batch.push(item);
                        }
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |session, cx| session.receive_batch(&mut batch, cx))
                    .is_err()
                {
                    break;
                }
                if batch.len() >= MAX_BATCH_EVENTS || bytes >= MAX_BATCH_BYTES {
                    // Yield once to the foreground executor under sustained PTY output so
                    // input events and paint ticks are never starved.
                    let mut yielded = false;
                    futures::future::poll_fn(|task_cx| {
                        if yielded {
                            std::task::Poll::Ready(())
                        } else {
                            yielded = true;
                            task_cx.waker().wake_by_ref();
                            std::task::Poll::Pending
                        }
                    })
                    .await;
                }
            }
        });
        TerminalSession {
            info,
            host,
            model: TerminalModel::new(INITIAL_SIZE, palette),
            writer: None,
            ended: None,
            agent_copies: (0, String::new()),
            last_input: Cell::new(None),
            shell,
            holder: None,
            unstarted: true,
            incoming: tx,
            reconnecting: false,
            update_timer: false,
            _reader: reader,
            _layout_wait: layout_wait,
        }
    }

    /// Connects and attaches at `size`, once.
    fn start(&mut self, size: GridSize) {
        if std::mem::take(&mut self.unstarted) {
            self.attach_at(size);
        }
    }

    fn attach_at(&self, size: GridSize) {
        let tx = self.incoming.clone();
        let session_id = self.info.id.clone();
        let host = self.host.clone();
        let shell = self.shell;
        let (cols, rows) = (clamp(size.columns), clamp(size.rows));
        std::thread::spawn(move || run_connection(&host, &session_id, shell, cols, rows, &tx));
    }

    fn receive_batch(&mut self, batch: &mut Vec<Incoming>, cx: &mut Context<Self>) {
        for incoming in batch.drain(..) {
            self.receive(incoming, cx);
        }
        self.time_unfinished_update(cx);
        cx.notify();
    }

    /// Has an update shown in time when its agent does not end it
    /// (fix-phone-link-and-screen D3).
    fn time_unfinished_update(&mut self, cx: &mut Context<Self>) {
        let Some(ends) = self.model.update_ends().filter(|_| !self.update_timer) else {
            return;
        };
        self.update_timer = true;
        cx.spawn(async move |this, cx| {
            let wait = ends.saturating_duration_since(Instant::now());
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |session, cx| {
                session.update_timer = false;
                let replies = session.model.end_stale_update(Instant::now());
                if !replies.is_empty() {
                    session.send(&Frame::Input(replies));
                }
                session.time_unfinished_update(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn receive(&mut self, incoming: Incoming, cx: &mut Context<Self>) {
        match incoming {
            Incoming::Connected(stream) => {
                let size = self.model.size();
                if self.reconnecting {
                    let cursor = self.model.default_cursor();
                    self.model = TerminalModel::new(size, self.model.palette());
                    self.model.set_default_cursor(cursor);
                    self.holder = None;
                    self.last_input.set(None);
                    self.reconnecting = false;
                }
                self.ended = None;
                self.writer = Some(StreamSender::spawn(stream));
                self.send(&Frame::request(&Request::Resize {
                    cols: clamp(size.columns),
                    rows: clamp(size.rows),
                }));
            }
            Incoming::Output(bytes) => {
                let replies = self.model.feed(&bytes);
                if !replies.is_empty() {
                    self.send(&Frame::Input(replies));
                }
                for (target, text) in self.model.take_copies() {
                    if !accepts_agent_copy(self.last_input.get(), Instant::now()) {
                        log::debug!("agent copy ignored: no input from the owner just before");
                        continue;
                    }
                    self.agent_copies = (self.agent_copies.0 + 1, super::copy::copied_note(&text));
                    store_copy(target, text, cx);
                }
            }
            Incoming::InUse(holder) => self.holder = Some(holder),
            Incoming::Ended(code) => {
                let code = code.map_or_else(|| "unknown".to_owned(), |code| code.to_string());
                let program = if self.shell {
                    "The shell".to_owned()
                } else {
                    self.info.agent.to_string()
                };
                self.ended = Some(format!("{program} exited (code {code})"));
                self.writer = None;
            }
            Incoming::Disconnected => {
                self.writer = None;
                self.holder = None;
                if !self.reconnecting {
                    self.reconnecting = true;
                    self.ended = Some("Reconnecting…".to_owned());
                }
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let _ = this.update(cx, |session, _| session.attach_at(session.model.size()));
                })
                .detach();
            }
            Incoming::Failed(message) => {
                self.reconnecting = false;
                self.ended = Some(message);
                self.writer = None;
            }
        }
    }

    fn send(&self, frame: &Frame) -> bool {
        self.writer
            .as_ref()
            .is_some_and(|stream| stream.send(frame.clone()))
    }

    /// Owner input: keys, pasted text, composed characters.
    pub fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        if self.reconnecting {
            self.ended = Some("Reconnecting… Input was not sent.".to_owned());
            cx.notify();
            return;
        }
        if !self.send(&Frame::Input(bytes.to_vec())) {
            if self.ended.is_none() {
                self.ended = Some("Input could not be sent.".to_owned());
            }
            cx.notify();
            return;
        }
        self.model.scroll_to_bottom();
        self.model.clear_selection();
        self.last_input.set(Some(Instant::now()));
        cx.notify();
    }

    /// Bytes that are not owner input, such as mouse reports.
    pub fn report(&self, bytes: &[u8]) {
        self.last_input.set(Some(Instant::now()));
        self.send(&Frame::Input(bytes.to_vec()));
    }

    /// The owner brought this session to the front here: the host sizes its terminal for
    /// this window (add-remote-gateway D6).
    pub fn focus(&self) {
        self.send(&Frame::request(&Request::Focus {}));
    }

    pub fn set_size(&mut self, size: GridSize, cx: &mut Context<Self>) {
        if self.unstarted && size.columns > 0 && size.rows > 0 {
            self.model.resize(size);
            self.start(size);
            cx.notify();
            return;
        }
        let Some(request) = resize_request(self.model.size(), size) else {
            return;
        };
        self.model.resize(size);
        self.send(&Frame::request(&request));
        cx.notify();
    }

    pub fn model(&self) -> &TerminalModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut TerminalModel {
        &mut self.model
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if let Some(stream) = self.writer.take() {
            stream.shutdown();
        }
    }
}

/// The heading and note of the page shown in place of the terminal while another
/// client has the session or, with `shell`, its shell; nothing while this window has it
/// (refine-in-use-elsewhere D1).
pub fn in_use_page(holder: Option<&Holder>, shell: bool) -> Option<(String, String)> {
    let program = if shell { "The shell" } else { "The agent" };
    match holder? {
        Holder::Here => None,
        Holder::Computer => Some((
            "Open in another terminal".to_owned(),
            format!("{program} is drawing for that terminal's size."),
        )),
        Holder::Phone { name } => Some((
            format!("Open on {name}"),
            format!("{program} is drawing for the phone's screen."),
        )),
    }
}

/// The `Resize` to send when the pane's grid changes from `old` to `new`.
fn resize_request(old: GridSize, new: GridSize) -> Option<Request> {
    if new == old || new.columns == 0 || new.rows == 0 {
        return None;
    }
    Some(Request::Resize {
        cols: clamp(new.columns),
        rows: clamp(new.rows),
    })
}

fn clamp(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Runs on its own thread: connects, attaches, then forwards frames until the session
/// ends or the connection closes.
fn run_connection(
    host: &HostId,
    session_id: &str,
    shell: bool,
    cols: u16,
    rows: u16,
    tx: &UnboundedSender<Incoming>,
) {
    if tx.is_closed() {
        return;
    }
    let remote_agent = matches!(host, HostId::Remote(_)) && !shell;
    let fail = |message: String| {
        let _ = tx.unbounded_send(Incoming::Failed(message));
    };
    let host = match crate::hosts::host(host) {
        Ok(host) => host,
        Err(error) => return fail(format!("{error:#}")),
    };
    let attached = if shell {
        hq_client::attach_shell(&host, session_id, cols, rows)
    } else {
        hq_client::attach(&host, session_id, cols, rows)
    };
    let client = match attached {
        Ok(client) => client,
        Err(error) if remote_agent && retry_attach_error(&error) => {
            let _ = tx.unbounded_send(Incoming::Disconnected);
            return;
        }
        Err(error) => return fail(format!("{error:#}")),
    };
    match client.writer.try_clone() {
        Ok(stream) => {
            if tx.unbounded_send(Incoming::Connected(stream)).is_err() {
                return;
            }
        }
        Err(error) => return fail(format!("connection error: {error}")),
    }
    let mut reader: BufReader<hq_client::Stream> = client.reader;
    loop {
        let incoming = match read_frame(&mut reader) {
            Ok(Some(Frame::Output(bytes))) => Incoming::Output(bytes),
            Ok(Some(Frame::Control(bytes))) => match Response::parse(&bytes) {
                Ok(Response::InUse { holder }) => Incoming::InUse(holder),
                Ok(Response::Ended { exit_code, .. }) => Incoming::Ended(exit_code),
                Ok(Response::Error { message, .. }) => Incoming::Failed(message),
                _ => continue,
            },
            Ok(Some(Frame::Input(_))) => continue,
            Ok(None) | Err(hq_protocol::FrameError::Io(_)) if remote_agent => {
                Incoming::Disconnected
            }
            Ok(None) => Incoming::Failed("the Headquarter host closed the connection".to_owned()),
            Err(error) => Incoming::Failed(error.to_string()),
        };
        let last = matches!(
            incoming,
            Incoming::Ended(_) | Incoming::Failed(_) | Incoming::Disconnected
        );
        if tx.unbounded_send(incoming).is_err() || last {
            return;
        }
    }
}

/// Only transport failures are retried. In particular, removal of the pairing and
/// a protocol mismatch need the owner, and a host refusal can mean the session ended.
fn retry_attach_error(error: &anyhow::Error) -> bool {
    if let Some(error) = crate::workspace::link_error(error) {
        return matches!(error, hq_client::LinkError::Unreachable(_));
    }
    error.chain().any(|cause| {
        cause.is::<std::io::Error>()
            || matches!(
                cause.downcast_ref::<hq_protocol::FrameError>(),
                Some(hq_protocol::FrameError::Io(_))
            )
    })
}

/// Puts text the agent copied (OSC 52), such as a mouse selection in Claude Code, where
/// Alacritty would: the clipboard, or on Linux the primary selection for that target.
fn store_copy(target: ClipboardType, text: String, cx: &mut App) {
    let item = ClipboardItem::new_string(text);
    match target {
        ClipboardType::Clipboard => cx.write_to_clipboard(item),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        ClipboardType::Selection => cx.write_to_primary(item),
        // macOS has no primary selection; Alacritty ignores this target there too.
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        ClipboardType::Selection => drop(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_retries_transport_errors_but_stops_on_a_host_refusal() {
        assert!(retry_attach_error(
            &hq_client::LinkError::Unreachable("offline".into()).into()
        ));
        assert!(retry_attach_error(
            &hq_protocol::FrameError::Io(std::io::ErrorKind::ConnectionReset.into()).into()
        ));
        assert!(!retry_attach_error(&hq_client::LinkError::NotKnown.into()));
        assert!(!retry_attach_error(
            &hq_client::Refused {
                code: hq_protocol::ErrorCode::NotLive,
                message: "session ended".into(),
            }
            .into()
        ));
    }

    #[gpui::test]
    fn offline_input_is_reported_and_is_never_queued(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let session = cx.new(|cx| {
            let info = serde_json::from_value(serde_json::json!({
                "id":"test", "name":"test", "agent":"claude", "cwd":"/test",
                "status":"done", "live":true, "origin":"hosted", "created_at":0, "last_activity_at":0
            })).unwrap();
            TerminalSession::attach(info, HostId::Remote("test".into()), crate::theme::Theme::dark().palette, cx)
        });
        session.update(cx, |session, cx| {
            session.receive(Incoming::Disconnected, cx);
            session.input(b"x", cx);
            assert_eq!(
                session.ended.as_deref(),
                Some("Reconnecting… Input was not sent.")
            );
            assert!(session.last_input.get().is_none());
            assert!(session.writer.is_none());
        });
    }

    #[test]
    fn agent_copies_count_only_right_after_the_owners_input() {
        let now = Instant::now();
        assert!(
            !accepts_agent_copy(None, now),
            "a redraw on opening, with no input"
        );
        assert!(
            accepts_agent_copy(Some(now - Duration::from_millis(300)), now),
            "drag released"
        );
        assert!(accepts_agent_copy(Some(now - AGENT_COPY_WINDOW), now));
        assert!(
            !accepts_agent_copy(Some(now - Duration::from_secs(30)), now),
            "a re-send long after the last input"
        );
    }

    const SIZE: GridSize = GridSize {
        columns: 80,
        rows: 24,
    };

    #[test]
    fn the_page_names_the_client_in_use_elsewhere() {
        assert_eq!(in_use_page(None, false), None, "before the host says");
        assert_eq!(in_use_page(Some(&Holder::Here), false), None);
        let phone = Holder::Phone {
            name: "Pixel 8".into(),
        };
        let (heading, note) = in_use_page(Some(&phone), false).unwrap();
        assert_eq!(heading, "Open on Pixel 8");
        assert_eq!(note, "The agent is drawing for the phone's screen.");
        let (_, note) = in_use_page(Some(&phone), true).unwrap();
        assert_eq!(note, "The shell is drawing for the phone's screen.");
        let (heading, _) = in_use_page(Some(&Holder::Computer), false).unwrap();
        assert_eq!(heading, "Open in another terminal");
    }

    #[test]
    fn resize_is_sent_only_on_change() {
        assert!(resize_request(SIZE, SIZE).is_none());
        let wider = GridSize {
            columns: 120,
            ..SIZE
        };
        assert!(matches!(
            resize_request(SIZE, wider),
            Some(Request::Resize {
                cols: 120,
                rows: 24
            })
        ));
        let empty = GridSize { columns: 0, ..SIZE };
        assert!(resize_request(SIZE, empty).is_none());
        let huge = GridSize {
            columns: 100_000,
            ..SIZE
        };
        assert!(matches!(
            resize_request(SIZE, huge),
            Some(Request::Resize { cols: u16::MAX, .. })
        ));
    }
}
