//! Agent CLI update modal (`add-agent-updater`): shows install method, active-session
//! warning (`D3.3`), copyable command, and—on local Unix hosts only—an ephemeral
//! interactive PTY terminal followed by an automatic `CheckAgents` verification.

use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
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
    Error(String),
}

#[cfg(not(windows))]
struct LocalPty {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    _reader: Task<()>,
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
            #[cfg(not(windows))]
            pty: None,
        }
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
    fn start_update(&mut self, cx: &mut Context<Self>) {
        if !self.can_run_locally() || matches!(self.state, RunState::Running | RunState::Checking) {
            return;
        }
        self.model = TerminalModel::new(
            GridSize {
                columns: PTY_COLS,
                rows: PTY_ROWS,
            },
            self.palette.clone(),
        );
        let command_line = self.plan.display_command.clone();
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

        let shell = std::env::var("SHELL")
            .ok()
            .filter(|shell| !shell.is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        let mut cmd = portable_pty::CommandBuilder::new(&shell);
        cmd.args(["-l", "-c", &command_line]);
        cmd.env("TERM", "xterm-256color");

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(child) => child,
            Err(error) => {
                self.state = RunState::Failed(format!("Could not start update command: {error}"));
                cx.notify();
                return;
            }
        };
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(error) => {
                self.state = RunState::Failed(format!("Could not read terminal output: {error}"));
                cx.notify();
                return;
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => Arc::new(Mutex::new(writer)),
            Err(error) => {
                self.state = RunState::Failed(format!("Could not open terminal input: {error}"));
                cx.notify();
                return;
            }
        };

        let (tx, mut rx) = unbounded::<PtyMsg>();
        std::thread::spawn(move || {
            let mut reader = reader;
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx
                            .unbounded_send(PtyMsg::Output(buf[..n].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(error) => {
                        let _ = tx.unbounded_send(PtyMsg::Error(error.to_string()));
                        break;
                    }
                }
            }
            let code = child
                .wait()
                .map(|status| i32::try_from(status.exit_code()).unwrap_or(1))
                .unwrap_or(1);
            let _ = tx.unbounded_send(PtyMsg::Exited(code));
            drop(pair.master);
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
            _reader: task,
        });
        self.state = RunState::Running;
        cx.notify();
    }

    #[cfg(windows)]
    fn start_update(&mut self, _cx: &mut Context<Self>) {}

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
            PtyMsg::Error(message) => {
                self.pty = None;
                self.state = RunState::Failed(message);
                cx.notify();
                false
            }
            PtyMsg::Exited(code) => {
                self.pty = None;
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

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;

        if matches!(self.state, RunState::Running) {
            #[cfg(not(windows))]
            {
                let bytes = encode_modal_key(keystroke);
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
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let mut lines = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut text = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &grid[Line(row as i32)][Column(col)];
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

#[cfg(not(windows))]
fn encode_modal_key(keystroke: &gpui::Keystroke) -> Vec<u8> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return Vec::new();
    }
    if modifiers.control && keystroke.key.len() == 1 {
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
        _ => keystroke
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty())
            .map(|text| text.as_bytes().to_vec())
            .unwrap_or_default(),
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
        let running = matches!(self.state, RunState::Running | RunState::Checking);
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

        div()
            .id("agent-update-modal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_update(cx);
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
