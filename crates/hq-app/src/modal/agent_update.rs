//! Agent CLI update modal (`add-agent-updater`): shows install method, active-session
//! warning (`D3.3`), copyable command, and—on local Unix hosts only—an ephemeral
//! interactive PTY terminal followed by an automatic `CheckAgents` verification.

use std::ops::Range;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled,
    UTF16Selection, Window, canvas, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{Disableable, Sizable};
use hq_discovery::update::UpdatePlan;
use hq_protocol::{AgentCheck, CheckResult};
use hq_signals::event::Agent;

#[cfg(not(windows))]
use crate::agent_updates;
use crate::marks::Marks;
use crate::terminal::model::{GridSize, TerminalModel};
use crate::terminal::view::{default_font, hsla};
use crate::theme::{Chrome, Palette};

#[cfg(not(windows))]
use futures::StreamExt;
#[cfg(not(windows))]
use futures::channel::mpsc::unbounded;
#[cfg(not(windows))]
use gpui::Task;
#[cfg(not(windows))]
use std::io::{Read, Write};
#[cfg(not(windows))]
use std::sync::{Arc, Mutex};

const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 540.0;
const MARGIN: f32 = 24.0;
const PTY_COLS: usize = 74;
const PTY_ROWS: usize = 12;
const MAX_SCROLLBACK_LINES: usize = 200;

#[cfg_attr(windows, allow(dead_code))]
pub enum AgentUpdateEvent {
    Close,
    Updated,
}

#[cfg_attr(windows, allow(dead_code))]
enum RunState {
    Idle,
    Running,
    Checking,
    Finished {
        code: i32,
        check: Option<AgentCheck>,
        check_error: Option<String>,
    },
    Failed(String),
}

#[cfg(not(windows))]
enum PtyMsg {
    Output(Vec<u8>),
    Exited(i32),
}

#[cfg(not(windows))]
struct LocalPty {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
    master: Arc<Mutex<Option<Box<dyn portable_pty::MasterPty + Send>>>>,
    _reader: Task<()>,
}

#[cfg(not(windows))]
impl Drop for LocalPty {
    fn drop(&mut self) {
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
        // Drop the master FD so a blocked PTY reader thread observes EOF/EIO and exits.
        if let Ok(mut master) = self.master.lock() {
            master.take();
        }
    }
}

pub struct AgentUpdateModal {
    agent: Agent,
    plan: UpdatePlan,
    local_host: bool,
    live_sessions: usize,
    working_sessions: usize,
    marks: Marks,
    chrome: Chrome,
    palette: Palette,
    focus: FocusHandle,
    copied: bool,
    state: RunState,
    model: TerminalModel,
    marked: Option<String>,
    #[cfg(not(windows))]
    pty: Option<LocalPty>,
}

impl EventEmitter<AgentUpdateEvent> for AgentUpdateModal {}

impl AgentUpdateModal {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        agent: Agent,
        plan: UpdatePlan,
        local_host: bool,
        live_sessions: usize,
        working_sessions: usize,
        marks: Marks,
        chrome: Chrome,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let model = TerminalModel::new(
            GridSize {
                columns: PTY_COLS,
                rows: PTY_ROWS,
            },
            palette.clone(),
        );
        AgentUpdateModal {
            agent,
            plan,
            local_host,
            live_sessions,
            working_sessions,
            marks,
            chrome,
            palette,
            focus,
            copied: false,
            state: RunState::Idle,
            model,
            marked: None,
            #[cfg(not(windows))]
            pty: None,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, RunState::Running | RunState::Checking)
    }

    pub fn set_theme(&mut self, chrome: Chrome, palette: Palette, cx: &mut Context<Self>) {
        self.chrome = chrome;
        self.palette = palette.clone();
        self.model.set_palette(palette);
        cx.notify();
    }

    fn can_run_locally(&self) -> bool {
        !cfg!(windows) && self.local_host && self.plan.can_run
    }

    fn copy_command(&mut self, cx: &mut Context<Self>) {
        if self.plan.display_command.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.plan.display_command.clone()));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(not(windows))]
    fn start_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_run_locally() || matches!(self.state, RunState::Running | RunState::Checking) {
            return;
        }
        let Some((program, args, combined_path)) = build_update_command(&self.plan) else {
            self.state = RunState::Failed("No update command available for this install.".into());
            cx.notify();
            return;
        };
        self.model = TerminalModel::new(
            GridSize {
                columns: PTY_COLS,
                rows: PTY_ROWS,
            },
            self.palette.clone(),
        );
        self.marked = None;
        let pty_system = portable_pty::native_pty_system();
        let pair = match pty_system.openpty(portable_pty::PtySize {
            rows: PTY_ROWS as u16,
            cols: PTY_COLS as u16,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(pair) => pair,
            Err(error) => {
                self.state = RunState::Failed(format!("Could not open terminal: {error}"));
                cx.notify();
                return;
            }
        };

        let mut cmd = portable_pty::CommandBuilder::new(&program);
        cmd.args(&args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("PATH", &combined_path);
        if let Some((name, value)) = hq_discovery::shell::missing_utf8_locale() {
            cmd.env(name, value);
        }

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(child) => child,
            Err(error) => {
                self.state = RunState::Failed(format!("Could not start update command: {error}"));
                cx.notify();
                return;
            }
        };
        drop(pair.slave);

        let killer = Arc::new(Mutex::new(child.clone_killer()));
        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                self.state = RunState::Failed(format!("Could not read terminal output: {error}"));
                cx.notify();
                return;
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => Arc::new(Mutex::new(writer)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                self.state = RunState::Failed(format!("Could not open terminal input: {error}"));
                cx.notify();
                return;
            }
        };
        let master = Arc::new(Mutex::new(Some(pair.master)));
        let master_for_thread = Arc::clone(&master);

        let (tx, mut rx) = unbounded::<PtyMsg>();
        std::thread::spawn(move || {
            let mut reader = reader;
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    // Linux PTY masters return EIO when the last slave FD closes on normal exit.
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx
                            .unbounded_send(PtyMsg::Output(buf[..n].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            let code = child
                .wait()
                .map(|status| i32::try_from(status.exit_code()).unwrap_or(1))
                .unwrap_or(1);
            let _ = tx.unbounded_send(PtyMsg::Exited(code));
            if let Ok(mut guard) = master_for_thread.lock() {
                guard.take();
            }
        });

        let task = cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.next().await {
                let keep = this
                    .update(cx, |modal, cx| modal.handle_pty(msg, cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        });

        self.pty = Some(LocalPty {
            writer,
            killer,
            master,
            _reader: task,
        });
        self.state = RunState::Running;
        // Clicking "Update now" focuses the button before disabling it; move focus back onto
        // the modal so sudo password input and Ctrl+C work immediately.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    #[cfg(windows)]
    fn start_update(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    #[cfg(not(windows))]
    fn handle_pty(&mut self, msg: PtyMsg, cx: &mut Context<Self>) -> bool {
        match msg {
            PtyMsg::Output(bytes) => {
                let replies = self.model.feed(&bytes);
                if !replies.is_empty() {
                    self.write_pty(&replies);
                }
                cx.notify();
                true
            }
            PtyMsg::Exited(code) => {
                self.pty = None;
                self.marked = None;
                if code == 0 {
                    self.state = RunState::Checking;
                    cx.notify();
                    let agent = self.agent;
                    let check_task = cx
                        .background_executor()
                        .spawn(async move { agent_updates::run_post_update_check(agent) });
                    cx.spawn(async move |this, cx| {
                        let result = check_task.await;
                        let _ = this.update(cx, |modal, cx| {
                            match result {
                                Ok(check) => {
                                    modal.state = RunState::Finished {
                                        code: 0,
                                        check,
                                        check_error: None,
                                    };
                                }
                                Err(error) => {
                                    modal.state = RunState::Finished {
                                        code: 0,
                                        check: None,
                                        check_error: Some(error),
                                    };
                                }
                            }
                            cx.emit(AgentUpdateEvent::Updated);
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    self.state = RunState::Finished {
                        code,
                        check: None,
                        check_error: None,
                    };
                    cx.notify();
                }
                false
            }
        }
    }

    #[cfg(not(windows))]
    fn write_pty(&self, bytes: &[u8]) {
        if let Some(pty) = &self.pty
            && let Ok(mut writer) = pty.writer.lock()
        {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    #[cfg(not(windows))]
    fn paste_clipboard(&self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        if !text.is_empty() {
            let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
            self.write_pty(normalized.as_bytes());
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;

        if matches!(self.state, RunState::Running) {
            #[cfg(not(windows))]
            {
                let is_paste = if cfg!(target_os = "macos") {
                    modifiers.platform
                        && !modifiers.control
                        && !modifiers.alt
                        && keystroke.key.eq_ignore_ascii_case("v")
                } else {
                    modifiers.control
                        && modifiers.shift
                        && !modifiers.alt
                        && !modifiers.platform
                        && keystroke.key.eq_ignore_ascii_case("v")
                };
                if is_paste {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                let bytes = encode_modal_control_key(keystroke);
                if !bytes.is_empty() {
                    self.write_pty(&bytes);
                    cx.stop_propagation();
                }
            }
            return;
        }

        if keystroke.key == "escape" && !modifiers.modified() {
            cx.emit(AgentUpdateEvent::Close);
            cx.stop_propagation();
        }
    }

    fn screen_lines(&self) -> Vec<String> {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};

        let term = self.model.term();
        let grid = term.grid();
        let history = grid.history_size().min(MAX_SCROLLBACK_LINES) as i32;
        let rows = grid.screen_lines() as i32;
        let cols = grid.columns();
        let mut lines = Vec::with_capacity((history + rows) as usize);
        for row in -history..rows {
            let mut text = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid[Line(row)][Column(col)];
                text.push(cell.c);
            }
            lines.push(text.trim_end().to_owned());
        }
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }
}

/// Encodes non-text control keys for the running PTY. Printable characters (including Shift,
/// Caps Lock, Option symbols, dead keys, and IME composition) flow through `EntityInputHandler`.
#[cfg(not(windows))]
fn encode_modal_control_key(keystroke: &gpui::Keystroke) -> Vec<u8> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return Vec::new();
    }
    if modifiers.control && !modifiers.shift && !modifiers.alt && keystroke.key.len() == 1 {
        let b = keystroke.key.as_bytes()[0].to_ascii_lowercase();
        if b.is_ascii_lowercase() {
            return vec![b - b'a' + 1];
        }
    }
    match keystroke.key.as_str() {
        "enter" => b"\r".to_vec(),
        "backspace" => vec![0x7f],
        "tab" => b"\t".to_vec(),
        "escape" => vec![0x1b],
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "left" => b"\x1b[D".to_vec(),
        _ => Vec::new(),
    }
}

/// Builds a direct `(program, args, PATH)` invocation from `plan` without wrapping through
/// `$SHELL -l -c`. Preserves manager/binary directories in `PATH`, and passes `PATH` through
/// `env` when elevating via `sudo` so `secure_path` still resolves `npm` and `node`.
#[cfg(not(windows))]
fn build_update_command(plan: &UpdatePlan) -> Option<(String, Vec<String>, String)> {
    let program = plan.command.first()?.clone();
    let rest: Vec<String> = plan.command[1..].to_vec();
    let mut dirs: Vec<String> = Vec::new();
    let mut push_dir = |dir: &str| {
        if !dir.is_empty() && !dirs.iter().any(|existing| existing == dir) {
            dirs.push(dir.to_owned());
        }
    };
    if let Some(parent) = plan.binary_path.as_ref().and_then(|p| p.parent()) {
        push_dir(&parent.to_string_lossy());
    }
    if let Some(parent) = plan.resolved_path.as_ref().and_then(|p| p.parent()) {
        push_dir(&parent.to_string_lossy());
    }
    if let Some(base) = plan
        .binary_path
        .as_deref()
        .or(plan.resolved_path.as_deref())
    {
        for part in hq_discovery::shell::agent_path(base)
            .to_string_lossy()
            .split(':')
        {
            push_dir(part);
        }
    } else if let Ok(current) = std::env::var("PATH") {
        for part in current.split(':') {
            push_dir(part);
        }
    }
    for standard in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        push_dir(standard);
    }
    let combined_path = dirs.join(":");
    if program == "sudo" {
        let mut elevated = Vec::with_capacity(rest.len() + 2);
        elevated.push("env".to_owned());
        elevated.push(format!("PATH={combined_path}"));
        elevated.extend(rest);
        Some((program, elevated, combined_path))
    } else {
        Some((program, rest, combined_path))
    }
}

impl EntityInputHandler for AgentUpdateModal {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        #[cfg(not(windows))]
        if matches!(self.state, RunState::Running) && !text.is_empty() {
            self.write_pty(text.as_bytes());
        }
        #[cfg(windows)]
        let _ = text;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = Some(new_text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Focusable for AgentUpdateModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentUpdateModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chrome = self.chrome;
        let viewport = window.viewport_size();
        let fit = |want: f32, room: gpui::Pixels| want.min(f32::from(room) - 2. * MARGIN).max(360.);
        let running = self.is_running();
        let accepting_input = matches!(self.state, RunState::Running);
        let version_line = match (
            self.plan.installed_version.as_deref(),
            self.plan.latest_version.as_deref(),
        ) {
            (Some(cur), Some(new)) if self.plan.update_available => format!("{cur} → {new}"),
            (Some(cur), Some(new)) => format!("{cur} (latest {new})"),
            (Some(cur), None) => format!("{cur} (managed by CLI)"),
            (None, _) => "Not installed".to_owned(),
        };
        let path_line = self
            .plan
            .binary_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Not found".to_owned());

        let active_warning = (self.live_sessions > 0).then(|| {
            let suffix = if self.working_sessions > 0 {
                format!(" ({} working right now)", self.working_sessions)
            } else {
                String::new()
            };
            format!(
                "{} live {} session{} running{suffix}. Updating is allowed now; active sessions keep their current process until restarted.",
                self.live_sessions,
                self.agent,
                if self.live_sessions == 1 { " is" } else { "s are" },
            )
        });

        let show_terminal = !matches!(self.state, RunState::Idle);
        let lines = if show_terminal {
            self.screen_lines()
        } else {
            Vec::new()
        };
        let term_bg = hsla(self.palette.background);
        let term_fg = hsla(self.palette.foreground);

        let status_banner = match &self.state {
            RunState::Idle => None,
            RunState::Running => Some((
                chrome.accent,
                "Running update… Type directly here if sudo or the installer prompts for input."
                    .to_owned(),
            )),
            RunState::Checking => Some((
                chrome.accent,
                "Update finished. Verifying Headquarter OSC 7501 status and usage contracts…"
                    .to_owned(),
            )),
            RunState::Finished {
                code: 0,
                check: Some(check),
                ..
            } => {
                let status_txt = check_label(check.status);
                let usage_txt = check_label(check.usage);
                let color = if check.failed() {
                    chrome.amber
                } else {
                    chrome.accent
                };
                Some((
                    color,
                    format!(
                        "Updated {} ({}). Contract check: status {status_txt}, usage {usage_txt}.",
                        check.agent, check.version
                    ),
                ))
            }
            RunState::Finished {
                code: 0,
                check: None,
                check_error: Some(err),
            } => Some((
                chrome.amber,
                format!("Update succeeded, but contract check could not run: {err}"),
            )),
            RunState::Finished {
                code: 0,
                check: None,
                check_error: None,
            } => Some((chrome.accent, "Update completed (exit 0).".to_owned())),
            RunState::Finished { code, .. } => Some((
                chrome.amber,
                format!(
                    "Update exited with code {code}. Review the output above or copy the command."
                ),
            )),
            RunState::Failed(message) => Some((chrome.amber, message.clone())),
        };

        let input_focus = self.focus.clone();
        let input_entity = cx.entity();

        div()
            .id("agent-update-modal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .w(px(fit(WIDTH, viewport.width)))
            .h(px(fit(HEIGHT, viewport.height)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(14.))
            .border_1()
            .border_color(hsla(chrome.sidebar_line))
            .bg(hsla(chrome.selected))
            .text_color(hsla(chrome.text))
            .shadow_lg()
            // Header
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(18.))
                    .py(px(14.))
                    .border_b_1()
                    .border_color(hsla(chrome.sidebar_line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(self.marks.element(self.agent, 20., chrome.text))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(15.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(format!("Update {}", self.plan.agent_name)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(hsla(chrome.muted))
                                            .child(version_line),
                                    ),
                            ),
                    )
                    .child(crate::modal::tag(self.plan.method.label(), chrome)),
            )
            // Body
            .child(
                div()
                    .id("agent-update-body")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(18.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(chrome.muted))
                            .child(format!("Binary: {path_line}")),
                    )
                    .children(active_warning.map(|text| {
                        div()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(hsla(chrome.amber))
                            .text_size(px(12.5))
                            .text_color(hsla(chrome.amber))
                            .child(text)
                    }))
                    .children(self.plan.warnings.iter().map(|warning| {
                        div()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(hsla(chrome.sidebar))
                            .text_size(px(12.5))
                            .text_color(hsla(chrome.amber))
                            .child(warning.clone())
                    }))
                    .when(!self.plan.display_command.is_empty(), |body| {
                        let cmd = self.plan.display_command.clone();
                        body.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(hsla(chrome.sidebar_line))
                                .bg(hsla(chrome.sidebar))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_family(SharedString::from(default_font()))
                                        .text_size(px(12.5))
                                        .child(cmd),
                                )
                                .child(
                                    Button::new("agent-update-copy")
                                        .small()
                                        .ghost()
                                        .label(if self.copied { "Copied" } else { "Copy" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_command(cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.can_run_locally() && self.plan.can_run, |body| {
                        body.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(hsla(chrome.muted))
                                .child(
                                    "In-app updates run only on a local macOS or Linux host. Copy the command above to run it on the host machine.",
                                ),
                        )
                    })
                    .when(show_terminal, |body| {
                        body.child(
                            div()
                                .id("agent-update-pty")
                                .relative()
                                .h(px(200.))
                                .overflow_y_scroll()
                                .p(px(10.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(hsla(chrome.sidebar_line))
                                .bg(term_bg)
                                .text_color(term_fg)
                                .font_family(SharedString::from(default_font()))
                                .text_size(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.focus(&this.focus, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .when(accepting_input, |pty_box| {
                                    pty_box.child(
                                        canvas(
                                            |_, _, _| (),
                                            move |bounds, (), window, cx| {
                                                window.handle_input(
                                                    &input_focus,
                                                    ElementInputHandler::new(
                                                        bounds,
                                                        input_entity.clone(),
                                                    ),
                                                    cx,
                                                );
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                })
                                .children(if lines.is_empty() {
                                    vec![div().child("Starting…").into_any_element()]
                                } else {
                                    lines
                                        .into_iter()
                                        .map(|line| {
                                            div()
                                                .min_h(px(15.))
                                                .child(if line.is_empty() {
                                                    " ".to_owned()
                                                } else {
                                                    line
                                                })
                                                .into_any_element()
                                        })
                                        .collect()
                                }),
                        )
                    })
                    .children(status_banner.map(|(color, text)| {
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(color))
                            .child(text)
                    })),
            )
            // Footer
            .child(
                crate::modal::footer(chrome)
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(hsla(chrome.muted))
                            .child("Nothing typed here is stored or logged."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("agent-update-close")
                                    .ghost()
                                    .disabled(running)
                                    .label("Close")
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(AgentUpdateEvent::Close);
                                    })),
                            )
                            .when(self.can_run_locally(), |actions| {
                                actions.child(
                                    Button::new("agent-update-run")
                                        .primary()
                                        .disabled(running)
                                        .label(if running {
                                            "Updating…"
                                        } else {
                                            "Update now"
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_update(window, cx);
                                        })),
                                )
                            }),
                    ),
            )
    }
}

fn check_label(result: CheckResult) -> &'static str {
    match result {
        CheckResult::Ok => "ok",
        CheckResult::Failed => "failed",
        CheckResult::NotChecked => "not checked",
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::path::PathBuf;

    use hq_discovery::update::InstallMethod;

    use super::*;

    fn dummy_plan(command: &[&str], binary: &str, resolved: &str) -> UpdatePlan {
        UpdatePlan {
            agent_id: "codex".into(),
            agent_name: "Codex".into(),
            installed_version: Some("0.173.0".into()),
            latest_version: Some("0.174.0".into()),
            update_available: true,
            binary_path: Some(PathBuf::from(binary)),
            resolved_path: Some(PathBuf::from(resolved)),
            method: InstallMethod::NpmGlobal {
                package: "@openai/codex".into(),
                needs_sudo: command.first() == Some(&"sudo"),
            },
            command: command.iter().map(|s| (*s).to_owned()).collect(),
            display_command: command.join(" "),
            needs_sudo: command.first() == Some(&"sudo"),
            can_run: true,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn build_update_command_preserves_manager_path_and_passes_path_through_sudo() {
        let sudo_plan = dummy_plan(
            &["sudo", "npm", "install", "-g", "@openai/codex@latest"],
            "/usr/local/bin/codex",
            "/usr/local/lib/node_modules/@openai/codex/bin/codex.js",
        );
        let (prog, args, path) = build_update_command(&sudo_plan).unwrap();
        assert_eq!(prog, "sudo");
        assert_eq!(args[0], "env");
        assert!(args[1].starts_with("PATH="));
        assert!(args[1].contains("/usr/local/bin"));
        assert_eq!(
            &args[2..],
            &["npm", "install", "-g", "@openai/codex@latest"]
        );
        assert!(path.contains("/usr/local/bin"));

        let nvm_plan = dummy_plan(
            &["npm", "install", "-g", "@openai/codex@latest"],
            "/Users/me/.nvm/versions/node/v22/bin/codex",
            "/Users/me/.nvm/versions/node/v22/lib/node_modules/@openai/codex/bin/codex.js",
        );
        let (prog, args, path) = build_update_command(&nvm_plan).unwrap();
        assert_eq!(prog, "npm");
        assert_eq!(args, vec!["install", "-g", "@openai/codex@latest"]);
        assert!(path.starts_with("/Users/me/.nvm/versions/node/v22/bin:"));
    }

    #[test]
    fn control_key_encoding_excludes_shift_for_ctrl_shift_v_paste() {
        let ctrl_c = gpui::Keystroke {
            modifiers: gpui::Modifiers::control(),
            key: "c".into(),
            key_char: None,
        };
        assert_eq!(encode_modal_control_key(&ctrl_c), vec![0x03]);

        let ctrl_shift_v = gpui::Keystroke {
            modifiers: gpui::Modifiers {
                control: true,
                shift: true,
                ..gpui::Modifiers::default()
            },
            key: "v".into(),
            key_char: None,
        };
        assert!(encode_modal_control_key(&ctrl_shift_v).is_empty());
    }
}
