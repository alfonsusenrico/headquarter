//! The window's content: the session sidebar beside the terminal pane
//! (`openspec/changes/add-session-sidebar/design.md`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Rgb;
use futures::channel::mpsc::UnboundedSender;
use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Subscription,
    SystemNotification, Task, Window, WindowAppearance, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Disableable, Icon, IconName, Sizable};
use hq_client::{Change, FeedControl, SessionFeed};
use hq_config::{AgentMarks, Appearance, SettingsWatcher};
use hq_protocol::sidebar::Beside;
use hq_protocol::{AgentUsage, GroupInfo, SessionInfo, usage};
use hq_signals::background::Background;
use hq_signals::details::SessionDetails;
use hq_signals::event::Agent;
use hq_signals::status::Status;

use crate::agent_updates;
use crate::app_state::SidebarState;
use crate::marks::{self, Marks};
use crate::menus;
use crate::modal::agent_update::{AgentUpdateEvent, AgentUpdateModal};
use crate::modal::new_session::{HostFolders, NewEvent, NewSession, Provider};
use crate::modal::open_sessions::{OpenEvent, OpenSessions};
use crate::modal::shortcuts::{ShortcutsEvent, ShortcutsWindow};
use crate::modal::theme_creator::{CreatorEvent, CreatorStart, ThemeCreator};
use crate::modal::theme_switcher::{self, ThemeEvent, ThemeSwitcher};
use crate::modal::{self};
use crate::notifications;
use crate::settings;
use crate::shortcuts::{self, Keys, Shortcut};
use crate::sidebar::glyph;
use crate::sidebar::model::{self, Item, Row, Target};
use crate::terminal::session::{TerminalSession, in_use_page};
use crate::terminal::view::{PaneOptions, TerminalView, hsla};
use crate::theme::{Chrome, Mode, Paint, Theme};
use crate::themes::{self, Library, Look, ThemeChoice, Token};
use crate::trouble::{HostTrouble, TroubleKind};

mod caption;
mod groups;
mod header;
mod hosts;
mod in_use;
mod notice;
mod office;
mod quit;
mod rail;
mod remote;
mod resources;
mod several;
mod shell;
mod sidebar_view;
mod update;

use groups::{DraggedSession, GroupRename};

/// How far a group's rows sit in from its header, where the group's colour line runs.
const GROUP_LINE_INDENT: f32 = 12.0;
/// Minimum and maximum sleep for the sidebar relative-age clock.
const CLOCK_MIN: Duration = Duration::from_secs(1);
const CLOCK_MAX: Duration = Duration::from_secs(3_600);
/// Cap for the clock while usage details (which show minute-level update ages) are open.
const CLOCK_USAGE_MAX: Duration = Duration::from_secs(60);
const ROW_HEIGHT: f32 = 40.0;
/// The gap between the parts of a row or group header.
const ROW_GAP: f32 = 8.0;
/// The ✕ that slides in on hover, and how long it takes.
const CLOSE_SLOT: f32 = 22.0;
const SLIDE: Duration = Duration::from_millis(150);
/// The agents' marks in the pane while the host starts.
const STARTING_MARK: f32 = 44.0;
/// How much of an inactive row's age shows, beside its muted title.
const DIMMED: f32 = 0.6;
/// A usage ring and the gap between rings.
const RING_PX: f32 = 36.0;
const RING_GAP: f32 = 6.0;
/// The backdrop's close and the ring's click come from one press within this time.
const DISMISS_CLICK: Duration = Duration::from_millis(500);
/// The widest a note in the pane runs before it wraps.
const PANE_TEXT_WIDTH: f32 = 480.0;
/// The widest a session row's host name runs before it is shortened with an ellipsis.
const HOST_TAG_WIDTH: f32 = 96.0;
/// GPUI's default interface font, which the sidebar's text uses.
const UI_FONT: &str = ".SystemUIFont";
/// How much faster the host name gives way than the title when the row is narrow.
const HOST_TAG_SHRINK: f32 = 20.0;
/// The usage details' narrowest width; they float over the pane past a narrow sidebar.
const USAGE_PANEL_WIDTH: f32 = 300.0;
/// Room for a usage window's name ("5h", "week") in the usage details.
const WINDOW_NAME_PX: f32 = 36.0;

enum ListEvent {
    All {
        sessions: Vec<SessionInfo>,
        groups: Vec<GroupInfo>,
        usage: Vec<AgentUsage>,
    },
    Changed(SessionInfo),
    Groups(Vec<GroupInfo>),
    /// The handle for telling the host what the window shows.
    Control(FeedControl),
    Details {
        session: String,
        details: SessionDetails,
    },
    Usage(Vec<AgentUsage>),
    /// The remote host on screen is unreachable; the feed tries again by itself.
    Reconnecting(String),
    /// The remote host's home folder, labelled `~` (add-remote-desktop-client D7).
    Home(String),
    /// The feed gave up on its host, or (versions differ) waits for an update (D1).
    Failed(HostTrouble),
    /// Whether this desktop is the host's last device used (add-phone-notifications D1).
    LastDevice(bool),
}

/// The session window shown over the workspace; opening one replaces the other.
enum Modal {
    Open {
        view: Entity<OpenSessions>,
        _events: Subscription,
    },
    New {
        view: Entity<NewSession>,
        _events: Subscription,
    },
    Theme {
        view: Entity<ThemeSwitcher>,
        _events: Subscription,
    },
    /// The Keyboard Shortcuts window (add-shortcuts-window).
    Shortcuts {
        view: Entity<ShortcutsWindow>,
        _events: Subscription,
    },
    /// The theme creator's side panel; it draws its own full-window layer.
    Creator {
        view: Entity<ThemeCreator>,
        _events: Subscription,
    },
    /// Local coding-agent CLI updater modal (`add-agent-updater`).
    AgentUpdate {
        view: Entity<AgentUpdateModal>,
        _events: Subscription,
    },
}

/// What the terminal pane shows.
enum Pane {
    Empty,
    /// An attached session; `_focus` marks it seen when the pane gains focus, and
    /// `_holder` redraws the pane when another client takes the session.
    Terminal {
        id: String,
        view: Entity<TerminalView>,
        _focus: Subscription,
        _holder: Subscription,
        /// Tells the owner when dropped files stay on this computer.
        _drops: Subscription,
    },
    /// A session not attached here: ended, or running in another terminal.
    Details(String),
}

/// A session's name being edited in place, in one copy of its row (a session can be
/// listed twice).
struct Rename {
    id: String,
    row_key: String,
    input: Entity<InputState>,
    _enter: Subscription,
}

/// Which row or group header the pointer is over, for its sliding ✕. `generation`
/// restarts the slide each time the pointer arrives or leaves.
#[derive(Default)]
struct HoverSlide {
    over: Option<String>,
    left: Option<String>,
    generation: u64,
}

pub struct Workspace {
    sessions: Vec<SessionInfo>,
    /// Whether a host has answered with its first list; until then the sidebar shows
    /// the agents checking in rather than an empty list.
    listed: bool,
    /// The owner's groups, merged by name across hosts, in the owner's order
    /// (add-merged-host-list D3).
    groups: Vec<GroupInfo>,
    /// What the workspace knows per host: feeds, groups, usage, home folders, state.
    hosts: several::Hosts,
    /// The owner's home folder, labelled `~` on rows.
    home: Option<String>,
    selected: Option<String>,
    pane: Pane,
    /// The office, while it covers the pane (add-office-view D2).
    office: Option<office::Office>,
    sidebar_focus: FocusHandle,
    modal: Option<Modal>,
    /// The providers as discovery last reported them, for New session.
    providers: Vec<Provider>,
    /// The provider of the last session started here, chosen first next time.
    last_agent: Option<Agent>,
    /// The theme the owner chose, kept in `app-state.json`; `None` when none is kept.
    theme_choice: Option<ThemeChoice>,
    /// The theme shown while the switcher previews one.
    theme_preview: Option<ThemeChoice>,
    /// The look the theme creator is showing while it is open.
    creator_look: Option<Look>,
    /// The templates and the owner's theme files.
    library: Library,
    /// The settings with the theme's window opacity and blur in force.
    look_appearance: Appearance,
    group_rename: Option<GroupRename>,
    /// The group waiting for "Delete group" to be confirmed.
    confirm_delete: Option<i64>,
    /// The group whose colour picker is open (add-group-colors D3).
    color_picker: Option<i64>,
    /// Where a dragged session would land now; drawn lit.
    drop_target: Option<Target>,
    /// The agents' marks present on this machine (`crate::marks`).
    marks: Marks,
    /// Each session's details as last reported, for the header (in memory only).
    details: HashMap<String, SessionDetails>,
    /// The session whose details the host sends; `None` when none is followed yet.
    followed: Option<Option<String>>,
    /// The header's token details are open.
    details_open: bool,
    /// When the folder was last copied from the header, for the brief "Copied".
    copied_at: Option<std::time::Instant>,
    /// The sidebar's width and whether it is the icon rail, kept between runs.
    sidebar: SidebarState,
    /// Saves the window's place a second after it stops moving.
    window_save: Option<Task<()>>,
    /// The session to show again once the first list arrives (add-session-restore D3).
    pending_shown: Option<String>,
    /// The divider is being dragged.
    resizing: bool,
    /// The shown session's shell panel, while open (add-session-shell-panel).
    shell: Option<shell::ShellPanel>,
    /// Sessions whose shell panel is open; their shells run in the host.
    shell_panels: Vec<String>,
    /// The shell panel's share of the pane's height.
    shell_share: f32,
    /// The sidebar's width on screen while it is dragged or settling, when that differs
    /// from the kept state.
    live_width: Option<f32>,
    /// Counts width animations, so a newer one stops an older one.
    width_motion: u64,
    /// The marks setting the marks were last loaded for.
    marks_setting: Option<AgentMarks>,
    /// The session waiting for "End session" to be confirmed.
    /// The session waiting for "Close" to be confirmed.
    confirm_close: Option<String>,
    /// The quit dialog, while it asks or stops the host (add-quit-stops-host).
    quit: Option<quit::QuitState>,
    quit_focus: FocusHandle,
    /// What had focus when the quit dialog took it, given back on Cancel.
    quit_return: Option<FocusHandle>,
    /// The update window's focus, and what had focus before it opened (fix-update-window-keys).
    update_focus: FocusHandle,
    update_return: Option<FocusHandle>,
    /// Remote control runs (a phone is paired), as the host answered when quitting was
    /// asked, for the quit dialog's warning.
    remote_on: bool,
    /// The session whose agent is being started again because it was opened.
    resuming: Option<String>,
    /// Why starting a session's agent again failed: (session id, reason).
    /// The session whose resume failed, why, and whether it was because Claude Code runs
    /// its conversation in the background (fix-claude-conversations D3).
    resume_failed: Option<(String, String, bool)>,
    /// The pane's keyboard while it shows an inactive session: Enter resumes it.
    pane_focus: FocusHandle,
    /// The pointer is over the sidebar or the rail: rows hold their places
    /// (add-working-sessions-first D2).
    sidebar_pointer: bool,
    /// The rows last shown, by [`model::row_key`], for holding them still.
    shown_rows: RefCell<Vec<String>>,
    /// The latest start failure already notified per host (Unix milliseconds).
    start_failures_told: HashMap<String, u64>,
    /// The sidebar, drawn as a view GPUI keeps between frames (fix-terminal-redraw-cost).
    sidebar_view: Entity<sidebar_view::SidebarView>,
    /// Steps sidebar motion while any is on screen (fix-sidebar-motion-redraw).
    /// The motion clock and the rate it runs at.
    /// Without a task, the office's clock keeps the time.
    motion: Option<(model::MotionRate, Option<Task<()>>)>,
    motion_epoch: Instant,
    rename: Option<Rename>,
    hover: HoverSlide,
    message: Option<String>,
    /// Persistent startup notice (e.g. bare macOS binary outside an app bundle).
    bundle_note: Option<String>,
    theme: Theme,
    options: PaneOptions,
    system_mode: Mode,
    /// The mode last given to the controls (buttons, inputs), once set.
    controls_mode: Option<Mode>,
    appearance: Appearance,
    /// A settings error or warning the owner should see.
    settings_note: Option<String>,
    watcher: SettingsWatcher,
    /// Which system notifications to post (add-notifications D4).
    notifications: hq_config::Notifications,
    /// Whether to check for new releases by itself (`[updates] check`).
    check_updates: bool,
    /// New releases and the update in progress (add-in-app-update).
    updates: update::Updates,
    /// Detected local agent CLI install methods and daily upstream version checks.
    agent_updates: agent_updates::AgentUpdateSnapshot,
    agent_updates_loading: bool,
    last_agent_probe: Option<Instant>,
    /// Whether the window is currently visible; timers and animations pause while hidden.
    window_visible: bool,
    reload: Option<Task<()>>,
    clock: Option<Task<()>>,
    clock_deadline: Option<Instant>,
    /// The agent whose usage details are open.
    usage_open: Option<Agent>,
    /// The Remote Control window, while open (add-remote-gateway D12).
    remote_window: Option<remote::RemoteWindow>,
    /// The host list under the switcher, while open (add-remote-desktop-client D6).
    host_menu_open: bool,
    /// Connect to a Host, while open.
    connect_window: Option<hosts::ConnectWindow>,
    /// The Usage popover or window, while shown (add-usage-window).
    resources: Option<resources::ResourcesView>,
    /// The details list every agent: opened from the "+N" chip.
    usage_all: bool,
    /// A refresh asked of the host has not been answered yet.
    usage_refreshing: bool,
    /// The quiet notice at the bottom right, and how many were shown (add-quiet-notice).
    notice: Option<notice::Notice>,
    notice_count: u64,
    /// Replies waiting until their sessions settle, and the timer that checks them while
    /// any wait (fix-false-done D1, D2).
    pending_replies: notifications::PendingReplies,
    reply_timer: Option<Task<()>>,
    /// The panel the backdrop just closed, so the click that closed it does not reopen
    /// it on the ring or chip underneath (`None` for the all-agents panel).
    usage_dismissed: Option<(Option<Agent>, Instant)>,
    /// One focus stop per usage ring, for keyboard use.
    ring_focus: HashMap<Agent, FocusHandle>,
    rows_scroll: ScrollHandle,
}

impl Workspace {
    pub fn new(
        watcher: SettingsWatcher,
        appearance: Appearance,
        settings_note: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |this, window, cx| {
            this.system_mode = system_mode(window.appearance());
            this.apply_settings(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            this.mark_seen_if_watched(window, cx);
            this.tell_host_in_use(window, cx);
            if window.is_window_active() {
                this.maybe_refresh_agent_updates(false, cx);
            }
            cx.notify();
        })
        .detach();
        // The host scans for outside sessions less often while nobody can see them, and
        // the window pauses its own periodic timers and sidebar motion while hidden.
        cx.observe_window_visibility(window, |this, visibility, window, cx| {
            let visible = visibility.is_visible();
            for control in this.hosts.controls.values() {
                control.set_visible(visible);
            }
            this.set_window_visible(visible, window, cx);
        })
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            this.schedule_window_save(window, cx);
        })
        .detach();
        let workspace_entity = cx.entity();
        let sidebar_view = cx.new(|cx| sidebar_view::SidebarView::new(&workspace_entity, cx));
        let mut workspace = Workspace {
            sidebar_view,
            sessions: Vec::new(),
            listed: false,
            groups: Vec::new(),
            home: hq_signals::paths::home().map(|home| home.to_string_lossy().into_owned()),
            selected: None,
            pane: Pane::Empty,
            office: None,
            sidebar_focus: cx.focus_handle(),
            modal: None,
            providers: Vec::new(),
            last_agent: None,
            theme_choice: crate::app_state::path()
                .and_then(|path| crate::app_state::load_theme(&path))
                .and_then(|key| ThemeChoice::from_key(&key)),
            theme_preview: None,
            creator_look: None,
            library: Library::load(hq_config::themes::themes_dir().as_deref()),
            look_appearance: appearance.clone(),
            group_rename: None,
            confirm_delete: None,
            color_picker: None,
            drop_target: None,
            marks: Marks::default(),
            marks_setting: None,
            sidebar: rail::kept_sidebar(),
            window_save: None,
            pending_shown: crate::app_state::path()
                .and_then(|path| crate::app_state::load_shown(&path)),
            details: HashMap::new(),
            hosts: several::Hosts::kept(),
            followed: None,
            details_open: false,
            copied_at: None,
            resizing: false,
            shell: None,
            shell_panels: crate::app_state::path()
                .map(|path| crate::app_state::load_shell_panels(&path))
                .unwrap_or_default(),
            shell_share: crate::app_state::path().map_or(crate::app_state::SHELL_SHARE, |path| {
                crate::app_state::load_shell_share(&path)
            }),
            live_width: None,
            width_motion: 0,
            confirm_close: None,
            quit: None,
            quit_focus: cx.focus_handle(),
            quit_return: None,
            update_focus: cx.focus_handle(),
            update_return: None,
            remote_on: false,
            resuming: None,
            resume_failed: None,
            pane_focus: cx.focus_handle(),
            sidebar_pointer: false,
            shown_rows: RefCell::new(Vec::new()),
            start_failures_told: crate::app_state::path()
                .map(|path| crate::app_state::load_start_failures_told_by_host(&path))
                .unwrap_or_default(),
            motion: None,
            motion_epoch: Instant::now(),
            rename: None,
            hover: HoverSlide::default(),
            message: None,
            bundle_note: None,
            theme: Theme::light(),
            options: PaneOptions::default(),
            system_mode: system_mode(window.appearance()),
            controls_mode: None,
            appearance,
            settings_note,
            notifications: hq_config::Notifications::default(),
            check_updates: true,
            updates: update::Updates::new(),
            agent_updates: agent_updates::AgentUpdateSnapshot::default(),
            agent_updates_loading: false,
            last_agent_probe: None,
            watcher,
            window_visible: window.is_visible(),
            reload: None,
            clock: None,
            clock_deadline: None,
            usage_open: None,
            remote_window: None,
            host_menu_open: false,
            connect_window: None,
            resources: None,
            usage_all: false,
            usage_refreshing: false,
            notice: None,
            notice_count: 0,
            pending_replies: notifications::PendingReplies::default(),
            reply_timer: None,
            usage_dismissed: None,
            rows_scroll: ScrollHandle::new(),
            ring_focus: Agent::ALL
                .into_iter()
                .map(|agent| (agent, cx.focus_handle()))
                .collect(),
        };
        workspace.notifications = settings::notifications(&mut workspace.watcher, None);
        workspace.check_updates = settings::check_updates(&mut workspace.watcher, None);
        // The window's close button quits too, so it asks first (add-quit-stops-host).
        let asker = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(workspace) = asker.upgrade() else {
                return true;
            };
            workspace.update(cx, |workspace, cx| workspace.request_quit(window, cx));
            false
        });
        workspace.listen_for_notification_clicks(window, cx);
        workspace.follow_every_host(window, cx);
        if crate::hosts::has_local_host() {
            workspace.maybe_refresh_agent_updates(false, cx);
        }
        // Outside an app bundle macOS shows none of the app's notifications (D5).
        if cfg!(target_os = "macos") && cx.app_path().is_err() {
            workspace.bundle_note =
                Some("Notifications show only in the installed Headquarter.app.".to_owned());
        }
        workspace.apply_settings(window, cx);
        workspace.start_reload_timer(window, cx);
        workspace.schedule_clock(cx);
        window.focus(&workspace.sidebar_focus, cx);
        // Without a host here, the first launch starts at Connect to a Host
        // (add-windows-client D2).
        if !crate::hosts::has_local_host() && crate::hosts::known().is_empty() {
            workspace.open_connect_window(window, cx);
        }
        workspace
    }

    /// Clicking a session's notification brings the app forward showing that session
    /// (add-notifications D3).
    fn listen_for_notification_clicks(&self, window: &Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        let handle = window.window_handle();
        cx.on_system_notification_response(move |response, cx| {
            cx.activate(true);
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.open_notified(&response.tag, window, cx);
                });
            });
        });
    }

    fn open_notified(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = notifications::clicked(&self.sessions, id).map(|session| session.id.clone())
        else {
            return;
        };
        if self.is_agent_update_running(cx) {
            return;
        }
        self.modal = None;
        self.remote_window = None;
        self.connect_window = None;
        self.host_menu_open = false;
        self.usage_open = None;
        self.open(&id, window, cx);
        if let Pane::Terminal { view, .. } = &self.pane {
            window.focus(&view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Posts the system notification a session's change calls for, if any (D1, D2), and
    /// follows its reply until it settles (fix-false-done D1).
    fn notify_change(
        &mut self,
        previous: Option<&SessionInfo>,
        current: &SessionInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_replies
            .track(previous, current, self.notifications, Instant::now());
        if !self.pending_replies.is_empty() && self.reply_timer.is_none() {
            self.reply_timer = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let waiting = this
                        .update_in(cx, |this, window, cx| this.post_settled_replies(window, cx));
                    if !matches!(waiting, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        let watched = self.watching(&current.id, window, cx);
        let host = crate::hosts::label(&self.host_of(&current.id));
        if let Some(notice) = notifications::notice(previous, current, watched, self.notifications)
        {
            Self::post(notice.on_host(host.as_deref()), cx);
        }
    }

    /// Announces the replies that have settled; returns whether any still wait.
    fn post_settled_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        for id in self.pending_replies.due(Instant::now()) {
            let watched = self.watching(&id, window, cx);
            let host = crate::hosts::label(&self.host_of(&id));
            if let Some(notice) = self
                .session(&id)
                .and_then(|session| notifications::replied(session, watched, self.notifications))
            {
                Self::post(notice.on_host(host.as_deref()), cx);
            }
        }
        let waiting = !self.pending_replies.is_empty();
        if !waiting {
            self.reply_timer = None;
        }
        waiting
    }

    fn post(notice: notifications::Notice, cx: &mut Context<Self>) {
        cx.show_system_notification(SystemNotification {
            tag: notice.tag.into(),
            title: notice.title.into(),
            body: notice.body.into(),
            actions: Vec::new(),
        });
    }

    /// Notifies each session a host could not start with itself, once per host.
    fn tell_start_failures(&mut self, cx: &mut Context<Self>) {
        let mut by_host: HashMap<String, Vec<SessionInfo>> = HashMap::new();
        for session in &self.sessions {
            let key = several::usage_host_key(&self.host_of(&session.id));
            by_host.entry(key).or_default().push(session.clone());
        }
        let mut changed = false;
        for (host_key, sessions) in by_host {
            let told = self
                .start_failures_told
                .get(&host_key)
                .copied()
                .unwrap_or(0);
            let failures = notifications::start_failures(&sessions, told);
            if failures.is_empty() {
                continue;
            }
            for notice in failures {
                let host = crate::hosts::label(&self.host_of(&notice.tag));
                let notice = notice.on_host(host.as_deref());
                cx.show_system_notification(SystemNotification {
                    tag: notice.tag.into(),
                    title: notice.title.into(),
                    body: notice.body.into(),
                    actions: Vec::new(),
                });
            }
            let newest = sessions
                .iter()
                .filter_map(|session| session.start_error.as_ref().map(|error| error.at))
                .fold(told, u64::max);
            self.start_failures_told.insert(host_key, newest);
            changed = true;
        }
        if changed && let Some(path) = crate::app_state::path() {
            // A lost write only means a failure may be told again after a restart.
            let _ = crate::app_state::save_start_failures_told_by_host(
                &path,
                &self.start_failures_told,
            );
        }
    }

    // ---- settings ----------------------------------------------------------------

    /// Pauses periodic UI timers and sidebar motion while the window is hidden, and
    /// catches up immediately when it becomes visible again.
    fn set_window_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.window_visible == visible {
            return;
        }
        self.window_visible = visible;
        self.set_office_visible(visible, cx);
        if visible {
            self.reload_settings(window, cx);
            self.start_reload_timer(window, cx);
            self.schedule_clock(cx);
            cx.notify();
        } else {
            self.motion = None;
            self.reload = None;
            self.clock = None;
            self.clock_deadline = None;
        }
    }

    fn start_reload_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window_visible || !self.appearance.live_reload || self.reload.is_some() {
            return;
        }
        self.reload = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(settings::RELOAD_INTERVAL)
                    .await;
                let reloaded = this.update_in(cx, |workspace, window, cx| {
                    workspace.reload_settings(window, cx);
                });
                if reloaded.is_err() {
                    break;
                }
            }
        }));
    }

    /// Schedules one redraw for the next relative-age bucket rollover instead of waking
    /// on a fixed interval while all displayed ages are unchanged.
    fn schedule_clock(&mut self, cx: &mut Context<Self>) {
        if !self.window_visible {
            self.clock = None;
            self.clock_deadline = None;
            return;
        }
        let wait = next_age_rollover(
            &self.sessions,
            hq_signals::now_ms(),
            self.usage_open.is_some() || self.resources.is_some(),
        );
        let target = Instant::now() + wait;
        if self.clock.is_some()
            && self
                .clock_deadline
                .is_some_and(|deadline| deadline <= target + Duration::from_secs(1))
        {
            return;
        }
        self.clock_deadline = Some(target);
        self.clock = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.clock = None;
                workspace.clock_deadline = None;
                if workspace.window_visible {
                    cx.notify();
                    workspace.schedule_clock(cx);
                }
            });
        }));
    }

    /// Picks up edits to the settings file, unless the owner turned live reload off.
    fn reload_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.appearance.live_reload {
            return;
        }
        let reloaded = settings::read_all(
            &mut self.watcher,
            self.notifications,
            self.check_updates,
            &self.appearance,
        );
        self.notifications = reloaded.notifications;
        self.check_updates = reloaded.check_updates;
        if reloaded.appearance == self.appearance && reloaded.note == self.settings_note {
            return;
        }
        self.appearance = reloaded.appearance;
        self.settings_note = reloaded.note;
        if !self.appearance.live_reload {
            self.reload = None;
        }
        self.apply_settings(window, cx);
    }

    /// Applies the settings and the system's light or dark mode to the window, the
    /// controls, and the open terminal pane.
    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The creator's preview first, then the switcher's, then the kept choice.
        let look = self.creator_look.clone().unwrap_or_else(|| {
            themes::look(
                self.theme_preview.as_ref().or(self.theme_choice.as_ref()),
                self.system_mode,
                &self.appearance.colors,
                &self.library,
            )
        });
        // A theme's window settings replace the settings file's while it is in use.
        let mut look_appearance = self.appearance.clone();
        if let Some(opacity) = look.window_opacity {
            look_appearance.opacity = opacity;
        }
        if let Some(blur) = look.window_blur {
            look_appearance.blur = blur;
        }
        let palette_changed = look.theme.palette != self.theme.palette;
        self.theme = look.theme;
        // The theme in use, not one being previewed, tells agents light or dark at their
        // next launch (fix-light-theme-contrast D2).
        if self.creator_look.is_none() && self.theme_preview.is_none() {
            let background = match self.theme.mode {
                Mode::Light => Background::Light,
                Mode::Dark => Background::Dark,
            };
            if let Err(error) = hq_signals::background::write(background) {
                log::warn!("terminal background not kept for agents: {error}");
            }
        }
        self.options = settings::pane_options(&look_appearance);
        settings::apply_to_window(&look_appearance, window);
        self.look_appearance = look_appearance;
        self.apply_marks_setting(window, cx);
        if self.controls_mode != Some(self.theme.mode) {
            self.controls_mode = Some(self.theme.mode);
            settings::set_controls_mode(self.theme.mode, window, cx);
        }
        let views = match &self.pane {
            Pane::Terminal { view, .. } => std::iter::once(view.clone())
                .chain(self.shell_view().cloned())
                .collect(),
            _ => Vec::new(),
        };
        for view in &views {
            let options = self.options.clone();
            view.update(cx, |terminal, cx| terminal.set_options(options, cx));
            if palette_changed {
                let palette = self.theme.palette.clone();
                let session = view.read(cx).session().clone();
                session.update(cx, |session, cx| {
                    session.model_mut().set_palette(palette);
                    cx.notify();
                });
            }
        }
        let chrome = self.theme.chrome;
        match &self.modal {
            Some(Modal::Open { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_chrome(chrome, cx));
            }
            Some(Modal::New { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_chrome(chrome, cx));
            }
            Some(Modal::Theme { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_chrome(chrome, cx));
            }
            Some(Modal::Shortcuts { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_chrome(chrome, cx));
            }
            Some(Modal::AgentUpdate { view: window, .. }) => {
                let palette = self.theme.palette.clone();
                window.update(cx, |window, cx| window.set_theme(chrome, palette, cx));
            }
            Some(Modal::Creator { .. }) | None => {}
        }
        cx.notify();
    }

    /// Loads the marks already fetched and fetches the missing ones off the main
    /// thread, or drops them when the owner chose the drawn marks. One-colour marks
    /// follow the light or dark mode.
    fn apply_marks_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ink = match self.theme.mode {
            Mode::Light => Rgb { r: 0, g: 0, b: 0 },
            Mode::Dark => Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
        };
        let setting = self.appearance.agent_marks;
        if self.marks_setting == Some(setting) {
            let mut marks = self.marks.clone();
            marks.set_ink(ink);
            if marks != self.marks {
                self.set_marks(marks, cx);
            }
            return;
        }
        self.marks_setting = Some(setting);
        let style = match setting {
            AgentMarks::Mono => marks::Style::Mono,
            AgentMarks::Color => marks::Style::Color,
            AgentMarks::Drawn => {
                self.set_marks(Marks::default(), cx);
                return;
            }
        };
        let Some(dir) = marks::dir() else {
            self.set_marks(Marks::default(), cx);
            return;
        };
        let mut present = Marks::load(&dir, style);
        present.set_ink(ink);
        self.set_marks(present, cx);
        let fetch = cx
            .background_executor()
            .spawn(async move { marks::fetch_missing(&dir, style) });
        cx.spawn_in(window, async move |this, cx| {
            let mut fetched = fetch.await;
            let _ = this.update(cx, |this, cx| {
                if this.marks_setting == Some(setting) {
                    fetched.set_ink(ink);
                    this.set_marks(fetched, cx);
                }
            });
        })
        .detach();
    }

    fn set_marks(&mut self, marks: Marks, cx: &mut Context<Self>) {
        let shared = marks.clone();
        match &self.modal {
            Some(Modal::Open { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_marks(shared, cx));
            }
            Some(Modal::New { view: window, .. }) => {
                window.update(cx, |window, cx| window.set_marks(shared, cx));
            }
            Some(
                Modal::Theme { .. }
                | Modal::Shortcuts { .. }
                | Modal::Creator { .. }
                | Modal::AgentUpdate { .. },
            )
            | None => {}
        }
        self.marks = marks;
        cx.notify();
    }

    // ---- data from the host -------------------------------------------------------

    /// Takes in one host's event (add-merged-host-list D2): a host's list and changes touch
    /// that host's sessions only.
    fn receive(
        &mut self,
        host: crate::hosts::HostId,
        event: ListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ListEvent::All {
                sessions,
                groups,
                usage,
            } => {
                // Back after a drop: the open session on this host attaches again
                // (add-remote-desktop-client D6).
                if self.hosts.away.remove(&host).is_some()
                    && let Pane::Terminal { id, .. } | Pane::Details(id) = &self.pane
                    && self.host_of(id) == host
                {
                    self.pending_shown = Some(id.clone());
                    self.pane = Pane::Empty;
                }
                self.hosts.failed.remove(&host);
                if host == crate::hosts::HostId::Local || self.hosts.listed.is_empty() {
                    self.message = None;
                }
                self.take_host_list(&host, sessions, groups);
                self.hosts.usage.insert(host.clone(), usage);
                let first = !self.listed;
                self.listed = true;
                self.show_kept_session(window, cx);
                if first {
                    self.schedule_update_checks(window, cx);
                    self.check_host_version(window, cx);
                }
            }
            ListEvent::Usage(usage) => {
                if host == crate::hosts::HostId::Local {
                    self.tell_failed_checks(&usage, window, cx);
                }
                self.hosts.usage.insert(host, usage);
            }
            ListEvent::Changed(session) => {
                let session = self.adopt(&host, session);
                self.upsert(session, window, cx);
            }
            ListEvent::Groups(groups) => self.take_host_groups(&host, groups),
            ListEvent::Control(control) => {
                let control = several::HostControl::spawn(control);
                // A new connection counts as visible until told otherwise.
                if !window.is_visible() {
                    control.set_visible(false);
                }
                self.hosts.controls.insert(host.clone(), control);
                // Follow the shown session again on the new connection.
                self.followed = None;
            }
            ListEvent::Details { session, details } => {
                self.details.insert(session, details);
            }
            ListEvent::Failed(trouble) => {
                self.listed = true;
                self.hosts.away.remove(&host);
                if host == crate::hosts::HostId::Local {
                    // This computer's own host: said under the sidebar, as before.
                    self.message = Some(match trouble.kind {
                        TroubleKind::Other => trouble.message.clone(),
                        _ => trouble.line(&crate::hosts::name(&host)),
                    });
                } else {
                    // A paired host the owner has to act on leaves the list; the sidebar and
                    // the Hosts menu say why (fix-hosts-menu-reason D2, D3).
                    self.forget_sessions_of(&host, window, cx);
                }
                self.hosts.failed.insert(host, trouble);
                self.show_kept_session(window, cx);
            }
            ListEvent::Reconnecting(reason) => {
                self.hosts.away.insert(host, reason);
            }
            ListEvent::Home(home) => {
                self.hosts.homes.insert(host, home);
            }
            ListEvent::LastDevice(here) => {
                self.hosts.interaction.set_last_device(host, here);
            }
        }
        self.tell_start_failures(cx);
        if let Some(Modal::Open { view: window, .. }) = &self.modal {
            let sessions = self.sessions.clone();
            let session_hosts = self.hosts.session_hosts.clone();
            let homes = self
                .hosts
                .homes
                .iter()
                .map(|(host, home)| (host.clone(), PathBuf::from(home)))
                .collect();
            let loaded = self.listed;
            window.update(cx, |window, cx| {
                window.set_hosts(session_hosts, homes);
                window.set_loaded(loaded, cx);
                window.update_sessions(sessions, cx);
            });
        }
        if let Some(Modal::New { view: window, .. }) = &self.modal {
            let sessions = self.sessions_on_host(&self.hosts.new_on);
            window.update(cx, |window, cx| window.set_sessions(sessions, cx));
        }
        cx.notify();
    }

    fn upsert(&mut self, session: SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        let id = session.id.clone();
        let live = session.live;
        // The shown session left the sidebar (closed): show the row below it, else the
        // one above, else nothing. Worked out before the row disappears.
        let neighbour = (!session.in_sidebar
            && self.shown_id() == Some(id.as_str())
            && self.session(&id).is_some_and(|known| known.in_sidebar))
        .then(|| {
            let ids = model::row_ids(&self.items(cx));
            model::next_selection(&ids, Some(&id), 1)
                .filter(|next| *next != id)
                .or_else(|| model::next_selection(&ids, Some(&id), -1))
                .filter(|next| *next != id)
        });
        let previous = self.session(&id).cloned();
        self.notify_change(previous.as_ref(), &session, window, cx);
        let started = live && previous.as_ref().is_some_and(|previous| !previous.live);
        match self.sessions.iter_mut().find(|known| known.id == id) {
            Some(known) => *known = session,
            None => self.sessions.push(session),
        }
        // The shown agent ended: offer Resume in place of the terminal.
        if !live
            && let Pane::Terminal { id: shown, .. } = &self.pane
            && *shown == id
        {
            self.pane = Pane::Details(id.clone());
            self.sync_shell(window, cx);
        }
        if let Some(next) = neighbour {
            if self.rename.as_ref().is_some_and(|rename| rename.id == id) {
                self.rename = None;
            }
            if self.confirm_close.as_deref() == Some(id.as_str()) {
                self.confirm_close = None;
            }
            match next {
                Some(next) => self.open(&next, window, cx),
                None => {
                    self.pane = Pane::Empty;
                    self.selected = None;
                    self.sync_shell(window, cx);
                }
            }
            return;
        }
        // The shown session's agent started meanwhile (with the host, or from `hq`):
        // An inactive session shown in details just started (from another client, or with
        // the host): switch to its terminal only while this desktop is the last device
        // used so an unattended window never steals a session the phone just resumed.
        if started
            && self.resuming.as_deref() != Some(id.as_str())
            && matches!(&self.pane, Pane::Details(shown) if *shown == id)
            && self.hosts.interaction.is_last_device(&self.host_of(&id))
        {
            self.open(&id, window, cx);
            return;
        }
        if self.shown_id() == Some(id.as_str()) {
            self.mark_seen_if_watched(window, cx);
        }
    }

    fn session(&self, id: &str) -> Option<&SessionInfo> {
        self.sessions.iter().find(|session| session.id == id)
    }

    fn shown_id(&self) -> Option<&str> {
        match &self.pane {
            Pane::Terminal { id, .. } | Pane::Details(id) => Some(id),
            Pane::Empty => None,
        }
    }

    /// Runs `call` against `host` off the main thread, then `done` with its result; a
    /// failure is shown under the sidebar, naming another computer's host.
    fn host_call<R: Send + 'static>(
        &mut self,
        host: crate::hosts::HostId,
        window: &mut Window,
        cx: &mut Context<Self>,
        call: impl FnOnce(&hq_client::Host) -> anyhow::Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, R, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let named = crate::hosts::label(&host);
        let task = cx.background_executor().spawn(async move {
            let target = crate::hosts::host(&host)?;
            call(&target)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(value) => {
                        this.message = None;
                        done(this, value, window, cx);
                    }
                    Err(error) => {
                        this.message = Some(match &named {
                            Some(name) => format!("{name}: {error:#}"),
                            None => format!("{error:#}"),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the owner is watching session `id`: shown in the active window, with
    /// focus in its agent or its shell panel, which belong to the same pane.
    fn watching(&self, id: &str, window: &Window, cx: &App) -> bool {
        let Pane::Terminal {
            id: shown, view, ..
        } = &self.pane
        else {
            return false;
        };
        let focused = |view: &Entity<TerminalView>| view.focus_handle(cx).is_focused(window);
        let in_pane = focused(view) || self.shell_view().is_some_and(focused);
        shown == id && window.is_window_active() && in_pane
    }

    /// The terminal the owner works in, agent or shell, takes this window's size on the
    /// host, even when a phone used it meanwhile (add-remote-gateway D6).
    fn tell_host_in_use(&self, window: &Window, cx: &App) {
        if !window.is_window_active() {
            return;
        }
        let Pane::Terminal { view, .. } = &self.pane else {
            return;
        };
        let focused = [Some(view), self.shell_view()]
            .into_iter()
            .flatten()
            .find(|view| view.focus_handle(cx).is_focused(window));
        if let Some(view) = focused {
            view.read(cx).session().read(cx).focus();
        }
    }

    /// "Done, not read yet" clears once the owner can see the session, unless another
    /// device (such as the phone) is currently the host's last device used
    /// (add-phone-notifications D1).
    fn mark_seen_if_watched(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Pane::Terminal { id, .. } = &self.pane else {
            return;
        };
        let host = self.host_of(id);
        if !self.hosts.interaction.is_last_device(&host) {
            return;
        }
        let watched = self.watching(id, window, cx);
        let unread = self
            .session(id)
            .is_some_and(|session| session.live && session.status == Status::DoneUnread);
        if watched && unread {
            let id = id.clone();
            self.host_call(
                host,
                window,
                cx,
                move |paths| hq_client::mark_seen(paths, &id),
                |_, (), _, _| {},
            );
        }
    }

    /// Tells active hosts that the owner deliberately interacted with this desktop window
    /// (click, scroll, or key press), throttled while desktop is already active and
    /// immediate after another device took over (add-phone-notifications D1).
    fn report_interaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            return;
        }
        let shown_host = self.shown_id().map(|id| self.host_of(id));
        let was_away = shown_host
            .as_ref()
            .is_some_and(|host| !self.hosts.interaction.is_last_device(host));
        let host_ids: Vec<crate::hosts::HostId> = self.hosts.controls.keys().cloned().collect();
        let due = self
            .hosts
            .interaction
            .hosts_to_notify(&host_ids, Instant::now());
        for host in due {
            if let Some(control) = self.hosts.controls.get_mut(&host) {
                let _ = control.interact();
            }
        }
        if was_away {
            self.mark_seen_if_watched(window, cx);
        }
    }

    // ---- opening sessions ---------------------------------------------------------

    fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.session(id).cloned() else {
            return;
        };
        self.pending_shown = None;
        self.leave_whats_new();
        // The session already in the pane comes back too, so this redraws in every case.
        if self.leave_office(window, cx) {
            cx.notify();
        }
        self.selected = Some(info.id.clone());
        if let Some(path) = crate::app_state::path() {
            // A lost write only means the next launch shows nothing in particular.
            let _ = crate::app_state::save_shown(&path, &info.id);
        }
        if !info.live {
            // An inactive session waits for "Resume Session"; one still waiting its turn
            // to start with the host starts now, ahead of the others; one running in
            // another terminal is only observed (add-inactive-sessions D4).
            self.pane = Pane::Details(info.id.clone());
            self.sync_shell(window, cx);
            if info.external.is_none() {
                if info.starting {
                    if self.resuming.is_none() {
                        self.resume(info.id, window, cx);
                    }
                } else {
                    window.focus(&self.pane_focus, cx);
                }
            }
            cx.notify();
            return;
        }
        if let Pane::Terminal {
            id: shown, view, ..
        } = &self.pane
            && *shown == info.id
        {
            // Opening the shown session again takes it back from a phone; its terminal is
            // not on screen to take focus meanwhile (refine-in-use-elsewhere D3).
            view.read(cx).session().read(cx).focus();
            window.focus(&view.focus_handle(cx), cx);
            return;
        }
        let palette = self.theme.palette.clone();
        let id = info.id.clone();
        let host = self.host_of(&info.id);
        let session = cx.new(|cx| TerminalSession::attach(info, host, palette, cx));
        let options = self.options.clone();
        let view = cx.new(|cx| TerminalView::new(session.clone(), options, window, cx));
        let holder = self.watch_holder(&session, &view, window, cx);
        let focus = cx.on_focus(&view.focus_handle(cx), window, |this, window, cx| {
            this.mark_seen_if_watched(window, cx);
            this.tell_host_in_use(window, cx);
        });
        let drops = cx.subscribe_in(
            &view,
            window,
            |this, _, notice: &crate::terminal::view::PaneNotice, window, cx| {
                this.show_notice(notice.text.clone(), notice.error, window, cx);
            },
        );
        window.focus(&view.focus_handle(cx), cx);
        self.pane = Pane::Terminal {
            id,
            view,
            _focus: focus,
            _holder: holder,
            _drops: drops,
        };
        self.sync_shell(window, cx);
        self.mark_seen_if_watched(window, cx);
        cx.notify();
    }

    /// Shows the session the window showed when the app last closed: attached when its
    /// agent runs, otherwise its details, without restarting it (add-session-restore D3).
    /// Keeps waiting across hosts until the session arrives or every host has answered.
    fn show_kept_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pending_shown.clone() else {
            return;
        };
        let Some(info) = model::kept_session(&self.sessions, &id).cloned() else {
            if self.all_hosts_settled() {
                self.pending_shown = None;
            }
            return;
        };
        self.pending_shown = None;
        if (info.live || info.starting) && info.phone.is_none() {
            // Starting with the host: the session the window shows starts first. One a
            // phone has stays there until the owner opens it (refine-in-use-elsewhere D3).
            self.open(&id, window, cx);
        } else {
            self.selected = Some(id.clone());
            self.pane = Pane::Details(id);
            self.sync_shell(window, cx);
        }
    }

    fn schedule_window_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update_in(cx, |_, window, _| Self::save_window_now(window));
        }));
    }

    fn save_window_now(window: &Window) {
        let bounds = window.bounds();
        let place = crate::app_state::WindowPlace {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        };
        if let Some(path) = crate::app_state::path() {
            // A lost write only means the next launch opens centred.
            let _ = crate::app_state::save_window(&path, place);
        }
    }

    fn resume(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.resume_in_folder(id, None, window, cx);
    }

    fn resume_in_folder(
        &mut self,
        id: String,
        relocated: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resuming = Some(id.clone());
        self.resume_failed = None;
        let wanted = id.clone();
        self.host_call(
            self.host_of(&id),
            window,
            cx,
            // The failure is kept for the pane, so it is returned rather than raised.
            move |paths| {
                Ok(hq_client::resume_in_folder(paths, &id, relocated.as_deref()).map_err(refusal))
            },
            move |this, result, window, cx| {
                this.resuming = None;
                match result {
                    Ok(session) => {
                        let id = session.id.clone();
                        this.upsert(session, window, cx);
                        // Show it only if the owner has not moved on meanwhile.
                        if this.shown_id() == Some(wanted.as_str()) {
                            this.open(&id, window, cx);
                        }
                    }
                    Err((reason, background)) => {
                        this.resume_failed = Some((wanted, reason, background));
                    }
                }
            },
        );
    }

    /// Prompts for the relocated folder of a moved Codex or agy session on the local host
    /// and resumes it there (protocol-18-chunked-list-and-moved-folders).
    fn locate_and_resume(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Locate moved folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.resume_in_folder(id, Some(picked), window, cx);
            });
        })
        .detach();
    }

    /// Stops the session's conversation in Claude Code's background and resumes it here.
    fn bring_in(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.resuming = Some(id.clone());
        self.resume_failed = None;
        let wanted = id.clone();
        self.host_call(
            self.host_of(&id),
            window,
            cx,
            move |paths| Ok(hq_client::bring_in(paths, &id).map_err(refusal)),
            move |this, result, window, cx| {
                this.resuming = None;
                match result {
                    Ok(session) => {
                        let id = session.id.clone();
                        this.upsert(session, window, cx);
                        if this.shown_id() == Some(wanted.as_str()) {
                            this.open(&id, window, cx);
                        }
                    }
                    Err((reason, background)) => {
                        this.resume_failed = Some((wanted, reason, background));
                    }
                }
            },
        );
    }

    fn jump_to_next_needing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = model::next_needing(&self.sessions, self.shown_id()) {
            self.open(&id, window, cx);
        }
    }

    fn scroll_sidebar_to_y(&self, y: f32) {
        let viewport_h = f32::from(self.rows_scroll.bounds().size.height);
        let max_y = f32::from(self.rows_scroll.max_offset().y).max(0.0);
        if viewport_h > 0.0 && max_y > 0.0 {
            let target = (y - (viewport_h - ROW_HEIGHT) * 0.5).clamp(0.0, max_y);
            self.rows_scroll
                .set_offset(gpui::point(px(0.), px(-target)));
        }
    }

    fn jump_to_replied_target(
        &mut self,
        target: model::RepliedTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            model::RepliedTarget::Session { id, y } => {
                self.scroll_sidebar_to_y(y);
                self.open(&id, window, cx);
            }
            model::RepliedTarget::CollapsedGroup { group_id, y } => {
                let target_id = self
                    .sessions
                    .iter()
                    .filter(|s| {
                        s.in_sidebar
                            && s.group == Some(group_id)
                            && hq_protocol::sidebar::done_unread(s)
                    })
                    .max_by_key(|s| (s.last_activity_at, s.id.as_str()))
                    .map(|s| s.id.clone());
                self.set_group_collapsed(group_id, false, window, cx);
                self.scroll_sidebar_to_y(y);
                if let Some(id) = target_id {
                    self.open(&id, window, cx);
                }
            }
        }
    }

    fn render_replied_pill(
        &self,
        above: bool,
        pill: model::OffscreenPill,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chrome = self.theme.chrome;
        let hover_bg = hsla(chrome.track);
        let arrow = if above { "↑" } else { "↓" };
        let label = format!("{arrow} {} replied", pill.count);
        let target = pill.target;
        div()
            .absolute()
            .left_0()
            .right_0()
            .when(above, |wrap| wrap.top(px(8.)))
            .when(!above, |wrap| wrap.bottom(px(8.)))
            .flex()
            .justify_center()
            .child(
                div()
                    .id(if above {
                        "replied-pill-above"
                    } else {
                        "replied-pill-below"
                    })
                    .occlude()
                    .cursor_pointer()
                    .px(px(12.))
                    .py(px(5.))
                    .rounded(px(999.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .bg(hsla(chrome.selected))
                    .border_1()
                    .border_color(hsla(chrome.sidebar_line))
                    .shadow_md()
                    .hover(move |style| style.bg(hover_bg))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(chrome.text))
                    .child(groups::unread_dot(chrome))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.jump_to_replied_target(target.clone(), window, cx);
                    })),
            )
            .into_any_element()
    }

    fn jump_to_next_replied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = model::next_replied(&self.sessions, self.shown_id()) {
            if let Some(group_id) = self.session(&id).and_then(|session| session.group)
                && self
                    .groups
                    .iter()
                    .any(|group| group.id == group_id && group.collapsed)
            {
                self.set_group_collapsed(group_id, false, window, cx);
            }
            let items = self.items(cx);
            if let Some(y) = model::session_y(&items, &id) {
                self.scroll_sidebar_to_y(y);
            }
            self.open(&id, window, cx);
        }
    }

    /// The sidebar's elements: header, rows or rail, usage and notes. Built for
    /// [`sidebar_view::SidebarView`], which GPUI keeps between frames, so a busy
    /// terminal does not lay the sidebar out again on every frame it causes.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let opacity = self.look_appearance.opacity;
        let rail = self.rail_shown();
        // Room for the window buttons, or a slim strip to drag the window by.
        let top = if settings::buttonless(&self.appearance) {
            px(20.)
        } else {
            px(48.)
        };
        let items = self.items(cx);
        self.keep_motion(model::motion_rate(&items), window, cx);
        self.schedule_clock(cx);
        let empty = items.is_empty();
        let rendered = if rail {
            self.render_rail(&items, cx)
        } else {
            self.render_items(&items, window, cx)
        };
        let offscreen = if rail || empty {
            model::OffscreenReplied::default()
        } else {
            let viewport_h = f32::from(self.rows_scroll.bounds().size.height);
            let max_y = f32::from(self.rows_scroll.max_offset().y).max(0.0);
            let scroll_top = (-f32::from(self.rows_scroll.offset().y)).clamp(0.0, max_y);
            model::offscreen_replied(&items, scroll_top, viewport_h)
        };
        let pill_above = offscreen
            .above
            .map(|pill| self.render_replied_pill(true, pill, cx));
        let pill_below = offscreen
            .below
            .map(|pill| self.render_replied_pill(false, pill, cx));
        let switcher = (!rail).then(|| self.render_host_switcher(cx));
        let header = (!rail).then(|| self.render_header(cx));
        // Each host being reached again, by name; its rows are greyed (add-merged-host-list D2).
        let mut away: Vec<String> = self.hosts.away.keys().map(crate::hosts::name).collect();
        away.sort();
        let reconnecting = (!rail && !away.is_empty()).then(|| {
            div()
                .px(px(8.))
                .pb(px(8.))
                .text_size(px(13.))
                .text_color(hsla(chrome.amber))
                .child(format!("Reconnecting to {}…", away.join(", ")))
        });
        // Each paired host the owner has to act on, by name, with what to do
        // (fix-hosts-menu-reason D2).
        let troubles = (!rail).then(|| {
            div()
                .px(px(8.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(self.trouble_lines().into_iter().map(|line| {
                    div()
                        .text_size(px(13.))
                        .text_color(hsla(chrome.amber))
                        .child(line)
                }))
        });
        // While the host starts, the pane shows it; the sidebar stays quiet.
        let empty_state = (empty && !rail && self.listed)
            .then(|| self.render_empty_sidebar(cx).into_any_element());
        let update_pill = self.render_update_pill(rail, cx);
        let usage_strip = if rail {
            self.render_rail_usage(cx)
        } else {
            self.render_usage_strip(cx)
                .map(IntoElement::into_any_element)
        };
        let notes: Vec<String> = [
            self.message.clone(),
            self.bundle_note.clone(),
            self.settings_note.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        div()
            .id("sidebar")
            .track_focus(&self.sidebar_focus)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.sidebar_pointer = *over;
                // Leaving lets the rows move to their places at once.
                if !*over {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::sidebar_key_down))
            .w(px(self.sidebar_width()))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .px(px(if rail { 6. } else { 10. }))
            .bg(translucent(chrome.sidebar, opacity))
            .border_r_1()
            .border_color(hsla(chrome.sidebar_line))
            .child(
                // Room above the controls; also where the window is dragged from.
                // On Windows it is the window's caption, so double-click maximizes and snap
                // works (fix-windows-app D3).
                div()
                    .id("window-drag")
                    .h(top)
                    .flex_none()
                    .when(cfg!(windows), |strip| {
                        strip.window_control_area(gpui::WindowControlArea::Drag)
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    }),
            )
            .children(switcher)
            .children(header)
            .children(reconnecting)
            .children(troubles)
            .child(
                // A scrollbar shows when the rows do not all fit.
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        div()
                            .id("sidebar-rows")
                            .size_full()
                            .when(empty, |rows| rows.justify_center())
                            .overflow_y_scroll()
                            .track_scroll(&self.rows_scroll)
                            .flex()
                            .flex_col()
                            .children(empty_state)
                            .children(rendered),
                    )
                    .child(Scrollbar::vertical(&self.rows_scroll))
                    .children(pill_above)
                    .children(pill_below),
            )
            .children(update_pill)
            .children(usage_strip)
            .children(notes.into_iter().map(|message| {
                // The rail has no room for the words; they are in the tooltip.
                if rail {
                    div()
                        .id("rail-note")
                        .py(px(6.))
                        .flex()
                        .justify_center()
                        .text_color(hsla(chrome.amber))
                        .child("!")
                        .tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx))
                        .into_any_element()
                } else {
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(13.))
                        .text_color(hsla(chrome.amber))
                        .child(message)
                        .into_any_element()
                }
            }))
            .into_any_element()
    }

    // ---- sidebar motion -----------------------------------------------------------

    /// Runs the motion clock at the rate what moves needs, and stops it when nothing moves
    /// or the system asks for reduced motion. Each step redraws once, so motion costs 4
    /// frames a second while only working rows move, and 12 while a waiting dot pulses,
    /// however many rows move (refresh-pane-and-status D2).
    fn keep_motion(
        &mut self,
        rate: Option<model::MotionRate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rate) = rate.filter(|_| self.window_visible && !settings::reduce_motion()) else {
            self.motion = None;
            return;
        };
        let by_office = self.office_keeps_time();
        if self
            .motion
            .as_ref()
            .is_some_and(|(running, own)| *running == rate && own.is_none() == by_office)
        {
            return;
        }
        if by_office {
            self.motion = Some((rate, None));
            return;
        }
        let clock = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(rate.step()).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.motion = Some((rate, Some(clock)));
    }

    /// Which of a working row's dots is lit now, or `None` while motion is held still.
    fn lit_dot(&self) -> Option<Option<usize>> {
        self.motion
            .is_some()
            .then(|| model::lit_dot(self.motion_epoch.elapsed()))
    }

    /// Where a motion of `period` is now, or `None` while motion is held still.
    fn motion_phase(&self, period: Duration) -> Option<f32> {
        self.motion
            .is_some()
            .then(|| model::motion_phase(self.motion_epoch.elapsed(), period))
    }

    // ---- sidebar changes ----------------------------------------------------------

    /// The sidebar's rows in the order shown: computed, or held while the owner points at
    /// the sidebar or drags, so a row never moves just before a click (add-working-sessions-first
    /// D2).
    fn items(&self, cx: &App) -> Vec<Item> {
        let computed = model::items_on_hosts(
            &self.sessions,
            &self.groups,
            self.home.as_deref(),
            &self.row_hosts(),
            hq_signals::now_ms(),
        );
        let shown = if self.sidebar_pointer || cx.has_active_drag() {
            model::hold(computed, &self.shown_rows.borrow())
        } else {
            computed
        };
        *self.shown_rows.borrow_mut() = shown.iter().filter_map(model::row_key).collect();
        shown
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let ids = model::row_ids(&self.items(cx));
        self.selected = model::next_selection(&ids, self.selected.as_deref(), step);
        cx.notify();
    }

    /// The group holding the selected session, if any.
    fn group_of_selected(&self) -> Option<i64> {
        let id = self.selected.as_deref()?;
        self.session(id).and_then(|session| session.group)
    }

    /// Adds the sessions to the sidebar, in no group, and shows the first; each on its own
    /// host (add-merged-host-list D4).
    fn add(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let mut first = ids.first().cloned();
        let mut by_host: Vec<(crate::hosts::HostId, Vec<String>)> = Vec::new();
        for id in ids {
            let host = self.host_of(&id);
            match by_host.iter_mut().find(|(known, _)| *known == host) {
                Some((_, theirs)) => theirs.push(id),
                None => by_host.push((host, vec![id])),
            }
        }
        for (host, ids) in by_host {
            let shown = first.take();
            self.host_call(
                host,
                window,
                cx,
                move |paths| hq_client::add_to_sidebar(paths, &ids),
                move |this, (), window, cx| {
                    this.close_modal(window, cx);
                    if let Some(first) = &shown {
                        this.open(first, window, cx);
                    }
                },
            );
        }
    }

    /// Asks before closing any session (owner, 2026-10-21).
    pub(super) fn request_close(&mut self, id: String, cx: &mut Context<Self>) {
        self.confirm_close = Some(id);
        cx.notify();
    }

    pub(super) fn close_session(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_close = None;
        self.host_call(
            self.host_of(&id),
            window,
            cx,
            move |paths| hq_client::close(paths, &id),
            |_, (), _, _| {},
        );
    }

    /// Edits the open session's name in place in its sidebar row; Enter or a click
    /// elsewhere saves, Escape cancels, and a blank name gives the agent's title back.
    pub(super) fn start_rename(
        &mut self,
        id: String,
        row_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .session(&id)
            .map(hq_protocol::sidebar::display_title)
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).default_value(name);
            state.select_all(window, cx);
            state
        });
        let enter = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    let name = input.read(cx).value().to_string();
                    this.finish_rename(Some(name), window, cx);
                }
                _ => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.rename = Some(Rename {
            id,
            row_key,
            input,
            _enter: enter,
        });
        cx.notify();
    }

    /// Ends renaming: `None` cancels. An unchanged title is not sent, so a session keeps
    /// following the agent's title until the owner really renames it.
    pub(super) fn finish_rename(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        cx.notify();
        let Some(name) = name else {
            return;
        };
        let id = rename.id;
        let unchanged = self
            .session(&id)
            .is_some_and(|session| hq_protocol::sidebar::display_title(session) == name.trim());
        if unchanged {
            return;
        }
        self.host_call(
            self.host_of(&id),
            window,
            cx,
            move |paths| hq_client::rename(paths, &id, &name),
            |_, (), _, _| {},
        );
    }

    /// Opens Open sessions; when it is open already, it keeps its picks and search.
    pub fn show_open_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        if let Some(Modal::Open { view: open, .. }) = &self.modal {
            window.focus(&open.focus_handle(cx), cx);
            return;
        }
        let sessions = self.sessions.clone();
        let session_hosts = self.hosts.session_hosts.clone();
        let homes = self
            .hosts
            .homes
            .iter()
            .map(|(host, home)| (host.clone(), PathBuf::from(home)))
            .collect();
        let agents = self.enabled_agents();
        let home = self.home_folder();
        let chrome = self.theme.chrome;
        let marks = self.marks.clone();
        let open = cx.new(|cx| {
            OpenSessions::new(
                sessions,
                session_hosts,
                homes,
                agents,
                home,
                chrome,
                marks,
                window,
                cx,
            )
        });
        let loaded = self.listed;
        open.update(cx, |open, cx| {
            open.set_loaded(loaded, cx);
        });
        let events =
            cx.subscribe_in(
                &open,
                window,
                |this, _, event: &OpenEvent, window, cx| match event {
                    OpenEvent::Open(ids) => this.add(ids.clone(), window, cx),
                    OpenEvent::Close => this.close_modal(window, cx),
                },
            );
        self.modal = Some(Modal::Open {
            view: open,
            _events: events,
        });
        cx.notify();
    }

    /// Opens New session, and looks for the providers again in the background.
    fn show_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        if let Some(Modal::New { view: new, .. }) = &self.modal {
            window.focus(&new.focus_handle(cx), cx);
            return;
        }
        // The selected session's host first (add-merged-host-list D4).
        let host = self.selected_host();
        self.open_new_session_on(host, window, cx);
    }

    /// Opens New session for starting a session on `host`.
    fn open_new_session_on(
        &mut self,
        host: crate::hosts::HostId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hosts.new_on = host;
        if self.hosts.new_on != crate::hosts::HostId::Local {
            // A remote host's agents are its own: offer every enabled one.
            self.providers.clear();
        }
        if self.providers.is_empty() {
            self.providers = self
                .enabled_agents()
                .into_iter()
                .map(Provider::unknown)
                .collect();
        }
        let providers = self.providers.clone();
        let preferred = self.last_agent;
        let home = self.home_folder();
        let chrome = self.theme.chrome;
        let marks = self.marks.clone();
        let hosts_named: Vec<(crate::hosts::HostId, String)> = crate::hosts::all()
            .into_iter()
            .map(|host| {
                let name = crate::hosts::name(&host);
                (host, name)
            })
            .collect();
        let on_host = self.hosts.new_on.clone();
        // The folder browser is the new session's host's (add-merged-host-list D4).
        let remote = (self.hosts.new_on != crate::hosts::HostId::Local)
            .then(|| crate::hosts::host(&self.hosts.new_on).ok())
            .flatten();
        let new = cx.new(|cx| {
            NewSession::new(
                providers,
                preferred,
                HostFolders {
                    home,
                    remote,
                    hosts: hosts_named,
                    on: on_host,
                },
                chrome,
                marks,
                window,
                cx,
            )
        });
        let sessions = self.sessions_on_host(&self.hosts.new_on);
        let not_asked = crate::app_state::path()
            .map(|path| crate::app_state::load_not_asked(&path))
            .unwrap_or_default();
        new.update(cx, |new, cx| {
            new.set_not_asked(not_asked);
            new.set_sessions(sessions, cx);
        });
        let events =
            cx.subscribe_in(
                &new,
                window,
                |this, _, event: &NewEvent, window, cx| match event {
                    NewEvent::Start { agent, folder } => {
                        this.start_session(*agent, folder.clone(), window, cx);
                    }
                    NewEvent::Continue(id) => this.continue_session(id.clone(), window, cx),
                    NewEvent::NotAsked(ids) => this.leave_out_of_questions(ids),
                    NewEvent::Close => this.close_modal(window, cx),
                    // Another host chosen: the window opens again for it, with its folders.
                    NewEvent::Host(host) => {
                        this.modal = None;
                        this.open_new_session_on(host.clone(), window, cx);
                    }
                },
            );
        self.modal = Some(Modal::New {
            view: new,
            _events: events,
        });
        self.discover_providers(cx);
        cx.notify();
    }

    /// Opens the Keyboard Shortcuts window, or closes it when it is open. A theme being
    /// tried is put back first, and the theme creator's unsaved edits are never dropped.
    fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        match &self.modal {
            Some(Modal::Shortcuts { .. }) => {
                self.close_modal(window, cx);
                return;
            }
            Some(Modal::Creator { .. }) => return,
            Some(Modal::Theme { .. }) => {
                self.theme_preview = None;
                if !self.appearance.live_reload {
                    self.reload = None;
                }
                self.apply_settings(window, cx);
            }
            Some(Modal::Open { .. } | Modal::New { .. } | Modal::AgentUpdate { .. }) | None => {}
        }
        let chrome = self.theme.chrome;
        let keys = cx.new(|cx| ShortcutsWindow::new(chrome, window, cx));
        let events = cx.subscribe_in(
            &keys,
            window,
            |this, _, event: &ShortcutsEvent, window, cx| match event {
                ShortcutsEvent::Close => this.close_modal(window, cx),
            },
        );
        self.modal = Some(Modal::Shortcuts {
            view: keys,
            _events: events,
        });
        cx.notify();
    }

    fn is_agent_update_running(&self, cx: &App) -> bool {
        matches!(
            &self.modal,
            Some(Modal::AgentUpdate { view, .. }) if view.read(cx).is_running()
        )
    }

    /// Checks whether any local agent CLI binary changed on disk (`stat` only) or the
    /// 24-hour upstream window elapsed, and refreshes update plans in the background only
    /// when needed. Zero idle polling.
    fn maybe_refresh_agent_updates(&mut self, force_upstream: bool, cx: &mut Context<Self>) {
        if !crate::hosts::has_local_host() || self.agent_updates_loading {
            return;
        }
        let now = Instant::now();
        if !force_upstream
            && self
                .last_agent_probe
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(5))
        {
            return;
        }
        self.last_agent_probe = Some(now);
        let now_secs = hq_signals::now_ms() / 1_000;
        if force_upstream || self.agent_updates.needs_refresh(now_secs) {
            self.refresh_agent_updates(force_upstream, cx);
        }
    }

    /// Refreshes local agent CLI update plans in the background (`add-agent-updater`).
    fn refresh_agent_updates(&mut self, force_upstream: bool, cx: &mut Context<Self>) {
        if !crate::hosts::has_local_host() || self.agent_updates_loading {
            return;
        }
        self.agent_updates_loading = true;
        let check_upstream = self.check_updates;
        let task = cx
            .background_executor()
            .spawn(async move { agent_updates::discover_plans(force_upstream, check_upstream) });
        cx.spawn(async move |this, cx| {
            let snapshot = task.await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.agent_updates_loading = false;
                workspace.agent_updates = snapshot;
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the Agent CLI updater modal for `agent` (`add-agent-updater`).
    fn open_agent_updater(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        self.usage_open = None;
        self.usage_all = false;
        let local_host = self
            .usage_host()
            .is_none_or(|host| host == crate::hosts::HostId::Local)
            && crate::hosts::has_local_host();
        let local_sessions = self.local_sessions();
        let (live_sessions, working_sessions) =
            agent_updates::active_session_counts(&local_sessions, agent);
        let plan = self.agent_updates.plan(agent).cloned().unwrap_or_else(|| {
            hq_discovery::update::UpdatePlan {
                agent_id: agent.id().to_owned(),
                agent_name: agent.to_string(),
                installed_version: None,
                latest_version: None,
                update_available: false,
                binary_path: None,
                resolved_path: None,
                method: hq_discovery::update::InstallMethod::PinnedOrCustom,
                command: Vec::new(),
                display_command: String::new(),
                needs_sudo: false,
                can_run: false,
                warnings: vec![
                    "Checking local installation details… Re-open in a moment if discovery is still running."
                        .to_owned(),
                ],
            }
        });
        let chrome = self.theme.chrome;
        let palette = self.theme.palette.clone();
        let marks = self.marks.clone();
        let modal = cx.new(|cx| {
            AgentUpdateModal::new(
                agent,
                plan,
                local_host,
                live_sessions,
                working_sessions,
                marks,
                chrome,
                palette,
                window,
                cx,
            )
        });
        let events = cx.subscribe_in(
            &modal,
            window,
            |this, _, event: &AgentUpdateEvent, window, cx| match event {
                AgentUpdateEvent::Close => this.close_modal(window, cx),
                AgentUpdateEvent::Updated => this.refresh_agent_updates(true, cx),
            },
        );
        self.modal = Some(Modal::AgentUpdate {
            view: modal,
            _events: events,
        });
        cx.notify();
    }

    /// Opens the theme switcher, or closes it as Escape does when it is open.
    fn toggle_theme_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        if matches!(self.modal, Some(Modal::Theme { .. })) {
            self.end_theme_preview(None, window, cx);
            return;
        }
        let settings = self.watcher.current().ok();
        let source = settings
            .as_ref()
            .and_then(|settings| settings.imports.last())
            .and_then(|import| import.file_name())
            .map_or_else(
                || "settings file".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        self.library = Library::load(hq_config::themes::themes_dir().as_deref());
        let colors = &self.appearance.colors;
        let rows = theme_switcher::rows(self.system_mode, colors, &source, &self.library);
        let current = themes::effective(self.theme_choice.as_ref(), colors, &self.library);
        let chrome = self.theme.chrome;
        let switcher = cx.new(|cx| ThemeSwitcher::new(rows, current, chrome, window, cx));
        let events = cx.subscribe_in(
            &switcher,
            window,
            |this, _, event: &ThemeEvent, window, cx| match event {
                ThemeEvent::Preview(choice) => {
                    this.theme_preview = Some(choice.clone());
                    this.apply_settings(window, cx);
                }
                ThemeEvent::Keep(choice) => {
                    this.end_theme_preview(Some(choice.clone()), window, cx);
                }
                ThemeEvent::Cancel => this.end_theme_preview(None, window, cx),
                ThemeEvent::Create { from, name } => {
                    this.open_creator(from.clone(), name.clone(), None, window, cx);
                }
                ThemeEvent::Edit(file) => {
                    let name = this
                        .library
                        .file(file)
                        .map_or_else(|| file.clone(), |theme| theme.name.clone());
                    let from = ThemeChoice::File(file.clone());
                    this.open_creator(from, name, Some(file.clone()), window, cx);
                }
                ThemeEvent::Delete(file) => this.delete_theme(file.clone(), window, cx),
            },
        );
        self.modal = Some(Modal::Theme {
            view: switcher,
            _events: events,
        });
        cx.notify();
    }

    /// Closes the switcher, keeping `kept` (and remembering it) or going back to the
    /// theme in use before it opened.
    fn end_theme_preview(
        &mut self,
        kept: Option<ThemeChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_preview = None;
        if let Some(choice) = kept {
            self.keep_theme(choice);
        }
        if !self.appearance.live_reload {
            self.reload = None;
        }
        self.apply_settings(window, cx);
        self.close_modal(window, cx);
    }

    /// Makes `choice` the theme in use and remembers it for the next run.
    fn keep_theme(&mut self, choice: ThemeChoice) {
        let saved =
            crate::app_state::path().map(|path| crate::app_state::save_theme(&path, &choice.key()));
        if let Some(Err(error)) = saved {
            self.message = Some(format!("Couldn't keep the theme for next time: {error}"));
        }
        self.theme_choice = Some(choice);
    }

    /// Removes one of the owner's theme files; the theme in use falls back to System.
    fn delete_theme(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = hq_config::themes::themes_dir() else {
            return;
        };
        if let Err(error) = hq_config::themes::delete(&dir, &file) {
            self.message = Some(format!("Couldn't delete the theme: {error}"));
        }
        if self.theme_choice == Some(ThemeChoice::File(file.clone())) {
            self.keep_theme(ThemeChoice::System);
        }
        self.theme_preview = None;
        self.library = Library::load(Some(&dir));
        if !self.appearance.live_reload {
            self.reload = None;
        }
        self.apply_settings(window, cx);
        // Open the list again without the deleted theme.
        self.modal = None;
        self.toggle_theme_switcher(window, cx);
    }

    /// Turns the switcher into the creator, starting from `from`; `editing` names the
    /// file an edit saves into.
    fn open_creator(
        &mut self,
        from: ThemeChoice,
        name: String,
        editing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let colors = self.appearance.colors.clone();
        let mut look = themes::look(Some(&from), self.system_mode, &colors, &self.library);
        // The creator always shows the window settings, starting from those in force.
        look.window_opacity = look.window_opacity.or(Some(self.appearance.opacity));
        look.window_blur = look.window_blur.or(Some(self.appearance.blur));
        let starts = theme_switcher::rows(self.system_mode, &colors, "", &self.library)
            .into_iter()
            .filter(|row| row.available)
            .map(|row| (row.choice, row.name))
            .collect();
        let start = CreatorStart {
            look: look.clone(),
            from,
            name,
            editing,
            starts,
            library: self.library.clone(),
            system: self.system_mode,
            colors,
        };
        let creator = cx.new(|cx| ThemeCreator::new(start, window, cx));
        let events = cx.subscribe_in(
            &creator,
            window,
            |this, creator, event: &CreatorEvent, window, cx| match event {
                CreatorEvent::Preview(look) => {
                    this.creator_look = Some((**look).clone());
                    this.apply_settings(window, cx);
                }
                CreatorEvent::Save { file, theme } => {
                    let saved = hq_config::themes::themes_dir()
                        .ok_or_else(|| "cannot find the settings folder".to_owned())
                        .and_then(|dir| {
                            hq_config::themes::save(&dir, theme, file.as_deref())
                                .map(|file| (dir, file))
                                .map_err(|error| error.to_string())
                        });
                    match saved {
                        Ok((dir, file)) => {
                            this.library = Library::load(Some(&dir));
                            this.keep_theme(ThemeChoice::File(file));
                            this.creator_look = None;
                            this.apply_settings(window, cx);
                            this.close_modal(window, cx);
                        }
                        Err(error) => creator.update(cx, |creator, cx| {
                            creator.failed(format!("Couldn't save the theme: {error}"), cx);
                        }),
                    }
                }
                CreatorEvent::Cancel => {
                    this.creator_look = None;
                    this.apply_settings(window, cx);
                    this.close_modal(window, cx);
                }
            },
        );
        self.theme_preview = None;
        self.creator_look = Some(look);
        self.modal = Some(Modal::Creator {
            view: creator,
            _events: events,
        });
        if !self.appearance.live_reload {
            self.reload = None;
        }
        self.apply_settings(window, cx);
        cx.notify();
    }

    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_agent_update_running(cx) {
            return;
        }
        self.modal = None;
        window.focus(&self.sidebar_focus, cx);
        cx.notify();
    }

    /// The providers the settings file leaves enabled.
    fn enabled_agents(&mut self) -> Vec<Agent> {
        let settings = self.watcher.current().ok();
        Agent::ALL
            .into_iter()
            .filter(|agent| {
                settings
                    .as_ref()
                    .is_none_or(|settings| settings.agent_enabled(agent.id()))
            })
            .collect()
    }

    /// The home folder of the host a new session starts on.
    fn home_folder(&self) -> PathBuf {
        self.home_of(&self.hosts.new_on)
            .map_or_else(|| PathBuf::from("/"), PathBuf::from)
    }

    /// Finds each enabled provider's executable and version as `hq agents` does, off
    /// the main thread, and passes them to New session if it is still open.
    fn discover_providers(&mut self, cx: &mut Context<Self>) {
        // A remote host's agents are its own; this computer's say nothing about them.
        if self.hosts.new_on != crate::hosts::HostId::Local {
            return;
        }
        let settings = self.watcher.current().ok();
        let agents = self.enabled_agents();
        let task = cx.background_executor().spawn(async move {
            let reports = crate::setup::discover(settings.as_ref());
            agents
                .into_iter()
                .map(|agent| {
                    let report = reports.iter().find(|report| report.agent.id == agent.id());
                    Provider {
                        installed: Some(report.is_some_and(|report| report.used.is_some())),
                        version: report.and_then(|report| report.version.clone()),
                        ..Provider::unknown(agent)
                    }
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let providers = task.await;
            let _ = this.update(cx, |this, cx| {
                this.providers = providers.clone();
                if let Some(Modal::New { view: new, .. }) = &this.modal {
                    let preferred = this.last_agent;
                    new.update(cx, |new, cx| new.set_providers(providers, preferred, cx));
                }
            });
        })
        .detach();
    }

    /// Adds a session New session offered to the sidebar and resumes it
    /// (add-folder-sessions D3); a host error stays in the window's footer.
    fn continue_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let ids = vec![id.clone()];
        let host = self.host_of(&id);
        let task = cx.background_executor().spawn(async move {
            let host = crate::hosts::host(&host)?;
            hq_client::add_to_sidebar(&host, &ids)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.close_modal(window, cx);
                    this.open(&id, window, cx);
                    this.resume(id, window, cx);
                }
                Err(error) => {
                    if let Some(Modal::New { view: new, .. }) = &this.modal {
                        new.update(cx, |new, cx| new.failed(format!("{error:#}"), cx));
                    }
                }
            });
        })
        .detach();
    }

    /// Keeps sessions out of New session's question from now on (add-folder-sessions D4).
    fn leave_out_of_questions(&mut self, ids: &[String]) {
        let Some(path) = crate::app_state::path() else {
            return;
        };
        let kept = crate::app_state::load_not_asked(&path);
        let after = crate::modal::folder_sessions::not_asked_after(&kept, ids, &self.sessions);
        // A lost write only means these sessions are offered once more.
        let _ = crate::app_state::save_not_asked(&path, &after);
    }

    /// Starts a session with the provider's own command; a host error stays in the
    /// window's footer.
    fn start_session(
        &mut self,
        agent: Agent,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = self.hosts.new_on.clone();
        let target = on.clone();
        let task = cx.background_executor().spawn(async move {
            let host = crate::hosts::host(&target)?;
            hq_client::create_session(&host, agent, &folder, None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(session) => {
                    this.last_agent = Some(agent);
                    this.close_modal(window, cx);
                    let id = session.id.clone();
                    let session = this.adopt(&on, session);
                    this.upsert(session, window, cx);
                    this.open(&id, window, cx);
                }
                Err(error) => {
                    if let Some(Modal::New { view: new, .. }) = &this.modal {
                        new.update(cx, |new, cx| new.failed(format!("{error:#}"), cx));
                    }
                }
            });
        })
        .detach();
    }

    // ---- keys ---------------------------------------------------------------------

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.usage_open.is_some() {
            self.usage_open = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let keys = Keys {
            control: modifiers.control,
            alt: modifiers.alt,
            shift: modifiers.shift,
            platform: modifiers.platform,
        };
        let Some(shortcut) = shortcuts::shortcut(&event.keystroke.key, keys, shortcuts::MAC) else {
            return;
        };
        self.run_shortcut(shortcut, window, cx);
        cx.stop_propagation();
    }

    /// What a shortcut does, from its key or its menu item (`menus`).
    fn run_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        match shortcut {
            Shortcut::FocusSidebar => window.focus(&self.sidebar_focus, cx),
            Shortcut::FocusTerminal => {
                if self.leave_office(window, cx) {
                    cx.notify();
                }
                match &self.pane {
                    Pane::Terminal { view, .. } => window.focus(&view.focus_handle(cx), cx),
                    Pane::Details(_) => window.focus(&self.pane_focus, cx),
                    Pane::Empty => {}
                }
            }
            Shortcut::Office => self.toggle_office(window, cx),
            Shortcut::NewSession => self.show_new_session(window, cx),
            Shortcut::OpenSessions => self.show_open_sessions(window, cx),
            Shortcut::NextNeedingYou => self.jump_to_next_needing(window, cx),
            Shortcut::NextReplied => self.jump_to_next_replied(window, cx),
            Shortcut::ToggleRail => self.toggle_rail(cx),
            Shortcut::ThemeSwitcher => self.toggle_theme_switcher(window, cx),
            Shortcut::Quit => self.request_quit(window, cx),
            Shortcut::Minimize => window.minimize_window(),
            Shortcut::Hide => cx.hide(),
            Shortcut::ToggleShell => self.toggle_shell(window, cx),
            Shortcut::KeyboardShortcuts => self.toggle_shortcuts(window, cx),
            Shortcut::Usage => self.toggle_resources(window, cx),
        }
    }

    fn sidebar_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        let move_keys =
            modifiers.alt && modifiers.shift && !modifiers.control && !modifiers.platform;
        if move_keys && matches!(event.keystroke.key.as_str(), "up" | "down") {
            let step = if event.keystroke.key == "up" { -1 } else { 1 };
            self.move_selected_to_neighbour_group(step, window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "enter" => {
                if let Some(id) = self.selected.clone() {
                    self.open(&id, window, cx);
                }
            }
            "left" | "right" => {
                let Some(group) = self.group_of_selected() else {
                    return;
                };
                let collapse = event.keystroke.key == "left";
                self.set_group_collapsed(group, collapse, window, cx);
            }
            "escape" => {
                self.confirm_close = None;
                self.confirm_delete = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- drawing ------------------------------------------------------------------

    fn render_item(&self, item: &Item, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        match item {
            Item::NeedsYouHeader { count } => div()
                .flex()
                .items_baseline()
                .gap(px(6.))
                .pt(px(6.))
                .pb(px(4.))
                .px(px(8.))
                .text_size(px(13.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(hsla(chrome.amber))
                        .child("Needs you"),
                )
                .child(
                    div()
                        .text_color(hsla(chrome.muted))
                        .child(count.to_string()),
                )
                .into_any_element(),
            Item::GroupHeader {
                id,
                name,
                total,
                needing,
                unread,
                collapsed,
                color,
                picked,
                beside_note,
            } => self.render_group_header(
                *id,
                name,
                (*total, beside_note.as_deref()),
                (*needing, *unread),
                *collapsed,
                (*color, *picked),
                cx,
            ),
            Item::NewGroup => self.render_new_group_line(cx),
            Item::UngroupedHeader { total } => self.render_ungrouped_header(*total),
            Item::Row(row) => self.render_row(row, window, cx),
            Item::Divider => div()
                .my(px(8.))
                .mx(px(8.))
                .h(px(1.))
                .bg(hsla(chrome.sidebar_line))
                .into_any_element(),
        }
    }

    fn render_row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        // The open session (shown in the pane) and the keyboard's place are different
        // things and look different: a filled row with a bar, and an outline.
        let active = self.shown_id() == Some(row.id.as_str());
        let keyboard_here = self.selected.as_deref() == Some(row.id.as_str())
            && !active
            && self.sidebar_focus.is_focused(window);
        let open_id = row.id.clone();
        let row_key = format!("row-{}-{}", row.section.key(), row.id);
        let title = self.render_row_title(row, &row_key, active, cx);
        let dragged = DraggedSession {
            id: row.id.clone(),
            title: row.title.clone(),
            agent: row.agent,
            chrome,
            marks: self.marks.clone(),
        };
        let close_id = row.id.clone();
        let hover_key = row_key.clone();
        let mut line = div()
            // A session can show twice (pinned and in its group); ids keep them apart.
            .id(SharedString::from(row_key.clone()))
            .group(SharedString::from(row_key.clone()))
            .h(px(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .px(px(8.))
            .rounded(px(10.))
            .cursor_pointer()
            .child(self.marks.element(row.agent, 18., chrome.muted))
            .child(title)
            .children(row.external.then(|| modal::tag("ext", chrome)))
            // Its host is being reached again (D2).
            .when(row.away, |line| line.opacity(0.5))
            .children(row.phone.clone().map(|phone| {
                // A phone has the session (refine-in-use-elsewhere D2).
                div()
                    .id(SharedString::from(format!("phone-{row_key}")))
                    .flex_none()
                    .w(px(9.))
                    .h(px(13.))
                    .border_1()
                    .rounded(px(2.5))
                    .border_color(hsla(chrome.muted))
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("Open on {phone}")).build(window, cx)
                    })
            }))
            .children(row.behind.clone().map(|behind| {
                div()
                    .id(SharedString::from(format!("behind-{row_key}")))
                    .flex_none()
                    .child(glyph::background(chrome))
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("{behind} still running")).build(window, cx)
                    })
            }))
            .child(match row.status_word() {
                Some(word) if row.breathing() => dotted_word(word, self.lit_dot(), chrome.accent),
                None if let Some(word) = row.beside_word() => div()
                    .flex_none()
                    .text_right()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(match row.beside {
                        Some(Beside::Background) => chrome.teal,
                        _ => chrome.violet,
                    }))
                    .child(word)
                    .into_any_element(),
                Some(word) => div()
                    .flex_none()
                    .text_right()
                    .text_size(px(12.5))
                    .text_color(hsla(chrome.amber))
                    .child(word)
                    .into_any_element(),
                // The phone mark stands in for the age.
                None if row.phone.is_some() => div().into_any_element(),
                None => div()
                    .w(px(32.))
                    .flex_none()
                    .text_right()
                    .text_size(px(13.))
                    .text_color(hsla(chrome.muted))
                    .when(row.dimmed(), |age| age.opacity(DIMMED))
                    .child(row.age.clone())
                    .into_any_element(),
            })
            .when(row.glyph_cell(), |line| {
                line.child(match row.beside {
                    Some(Beside::Review) => glyph::review(chrome),
                    Some(Beside::Background) if row.glyph == model::Glyph::IdleUnread => {
                        glyph::background_unread(chrome)
                    }
                    Some(Beside::Background) => glyph::background(chrome),
                    None => glyph::status(row.glyph, chrome),
                })
            })
            .child(self.hover_close(
                &row_key,
                ROW_GAP,
                "Close",
                move |this, _, cx| this.request_close(close_id.clone(), cx),
                cx,
            ))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.set_hover(&hover_key, *over, cx);
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.open(&open_id, window, cx)))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()));
        let mut hover = hsla(chrome.selected);
        hover.a = 0.55;
        line = line
            .relative()
            .border_1()
            .border_color(if keyboard_here {
                hsla(chrome.track)
            } else {
                gpui::transparent_black()
            })
            .hover(move |style| style.bg(hover));
        if active {
            line = line.bg(hsla(chrome.selected)).child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(9.))
                    .bottom(px(9.))
                    .w(px(3.))
                    .rounded(px(2.))
                    .bg(hsla(chrome.text)),
            );
        }
        // A group's rows stand beside a line in the group's colour (add-group-colors D4).
        let group_color = match row.section {
            model::Section::Group(id) => self
                .groups
                .iter()
                .find(|group| group.id == id)
                .map(|group| self.theme.group_color(group.shown_color())),
            model::Section::Pinned | model::Section::Ungrouped => None,
        };
        match group_color {
            Some(color) => div()
                .flex_none()
                .ml(px(GROUP_LINE_INDENT))
                .pl(px(4.))
                .border_l_2()
                .border_color(hsla(color))
                .child(line)
                .into_any_element(),
            None => line.into_any_element(),
        }
    }

    /// A row's title. The open session's title renames it when clicked (the pointer
    /// becomes a text cursor over it); any other row's title opens the session like the
    /// rest of the row.
    fn render_row_title(
        &self,
        row: &Row,
        row_key: &str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chrome = self.theme.chrome;
        if let Some(rename) = self
            .rename
            .as_ref()
            .filter(|rename| rename.row_key == row_key)
        {
            return div()
                .flex_1()
                .min_w_0()
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.finish_rename(None, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&rename.input).small())
                .into_any_element();
        }
        let title_color = if row.dimmed() {
            chrome.muted
        } else {
            chrome.text
        };
        let mut title = div()
            .min_w_0()
            .truncate()
            .text_size(px(14.))
            .text_color(hsla(title_color))
            .child(row.title.clone());
        if row.bold() {
            title = title.font_weight(gpui::FontWeight::SEMIBOLD);
        }
        // The computer it runs on, when not this one, after the title (add-merged-host-list
        // D7). In a narrow row the name gives way first: the title says which session it is.
        let host = row.host.clone().map(|host| {
            // Never narrower than the name's first four characters: "msig…", not "…"
            // (fix-hosts-menu-reason D6).
            let text = cx.text_system();
            let font = text.resolve_font(&gpui::font(UI_FONT));
            // Measured as GPUI measures when it shortens text.
            let narrowest = modal::tag_min_width(&host, |ch| {
                f32::from(text.layout_width(font, px(modal::TAG_TEXT_SIZE), ch))
            });
            modal::tag(host, self.theme.chrome)
                .flex_shrink(HOST_TAG_SHRINK)
                .min_w(px(narrowest.min(HOST_TAG_WIDTH)))
                .max_w(px(HOST_TAG_WIDTH))
                .truncate()
        });
        if !active {
            return div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(title.flex_shrink(1.))
                .children(host)
                .into_any_element();
        }
        let (id, key) = (row.id.clone(), row_key.to_owned());
        div()
            .id(SharedString::from(format!("title-{row_key}")))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(title.cursor_text().flex_shrink(1.))
            .children(host)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_rename(id.clone(), key.clone(), window, cx);
            }))
            .into_any_element()
    }

    /// Records which row or group header the pointer is over, so its ✕ slides in, and
    /// the one it left slides out.
    pub(super) fn set_hover(&mut self, key: &str, over: bool, cx: &mut Context<Self>) {
        let here = self.hover.over.as_deref() == Some(key);
        if over && !here {
            self.hover.left = self.hover.over.replace(key.to_owned());
        } else if !over && here {
            self.hover.left = self.hover.over.take();
        } else {
            return;
        }
        self.hover.generation += 1;
        cx.notify();
    }

    /// The ✕ at the right end of a row or group header. It widens from nothing while the
    /// pointer is over its owner, so what sits before it slides left instead of jumping,
    /// and narrows again when the pointer leaves (D6).
    pub(super) fn hover_close(
        &self,
        key: &str,
        gap: f32,
        tooltip: &'static str,
        on_press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let over = self.hover.over.as_deref() == Some(key);
        let leaving = self.hover.left.as_deref() == Some(key);
        // The slot sits in a flex row with `gap` between items; a negative margin hides
        // that gap while the slot is closed.
        let slot = div()
            .flex_none()
            .h(px(CLOSE_SLOT))
            .overflow_hidden()
            .flex()
            .justify_end();
        if !over && !leaving {
            return slot.w(px(0.)).ml(px(-gap)).into_any_element();
        }
        let chrome = self.theme.chrome;
        let mut hover = hsla(chrome.track);
        hover.a = 0.6;
        let text = hsla(chrome.text);
        let button = div()
            .id(SharedString::from(format!("close-{key}")))
            .flex_none()
            .size(px(CLOSE_SLOT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .text_color(hsla(chrome.muted))
            .hover(move |style| style.bg(hover).text_color(text))
            .child(Icon::new(IconName::Close).small())
            .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on_press(this, window, cx);
            }));
        let slot = slot.child(button);
        let open = move |slot: gpui::Div, amount: f32| {
            slot.w(px(CLOSE_SLOT * amount))
                .ml(px(-gap * (1.0 - amount)))
                .opacity(amount)
        };
        if crate::settings::reduce_motion() {
            return open(slot, if over { 1.0 } else { 0.0 }).into_any_element();
        }
        let direction = if over { "in" } else { "out" };
        slot.with_animation(
            SharedString::from(format!("slide-{key}-{}-{direction}", self.hover.generation)),
            Animation::new(SLIDE).with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
            move |slot, delta| open(slot, if over { delta } else { 1.0 - delta }),
        )
        .into_any_element()
    }

    /// Asks before closing a session, saying what closing will do to it (D6).
    fn render_confirm_close(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.confirm_close.clone()?;
        let session = self.session(&id)?;
        let chrome = self.theme.chrome;
        let inactive = session.external.is_none() && !session.live && !session.starting;
        let state = if inactive {
            "Its conversation stays in the agent's history; Add sessions can bring it back."
                .to_owned()
        } else if session.external.is_some() || !session.live {
            "It leaves the sidebar. Its conversation stays in the agent's history.".to_owned()
        } else {
            format!(
                "{}Closing stops the agent and takes the session out of the sidebar. Its conversation stays in the agent's history.",
                closing_interrupts(session)
            )
        };
        let title = hq_protocol::sidebar::display_title(session);
        Some(
            div()
                .id("confirm-close-backdrop")
                // The click that closes the dialog must not also reach what is behind.
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(overlay(chrome))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.confirm_close = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("confirm-close")
                        .w(px(380.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(hsla(chrome.sidebar_line))
                        .bg(hsla(chrome.sidebar))
                        .shadow_lg()
                        .text_size(px(14.))
                        .text_color(hsla(chrome.text))
                        // Clicks inside the dialog do not reach the backdrop.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(if inactive {
                                    format!("Remove \u{201c}{title}\u{201d} from the sidebar?")
                                } else {
                                    format!("Close \u{201c}{title}\u{201d}?")
                                }),
                        )
                        .child(div().text_color(hsla(chrome.muted)).child(state))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(Button::new("close-cancel").label("Cancel").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.confirm_close = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    Button::new("close-confirm")
                                        .danger()
                                        .label(if inactive { "Remove" } else { "Close" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_session(id.clone(), window, cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_empty_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chrome = self.theme.chrome;
        let (text, button) = if crate::hosts::none() {
            (
                "Connect to a host to see its sessions and start new ones.",
                Button::new("empty-connect")
                    .primary()
                    .label("Connect to a Host…")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_connect_window(window, cx)),
                    ),
            )
        } else {
            (
                "Add the sessions you want to keep in view. Sessions you start here join on their own.",
                Button::new("empty-add")
                    .primary()
                    .label("Add sessions")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_open_sessions(window, cx)),
                    ),
            )
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .px(px(16.))
            .text_center()
            .text_size(px(14.))
            .text_color(hsla(chrome.muted))
            .child(text)
            .child(button)
    }

    /// Opens or closes one agent's details; a second click on the open ring closes them.
    fn toggle_usage(&mut self, agent: Agent, cx: &mut Context<Self>) {
        if !self.just_dismissed(Some(agent)) {
            let open = self.usage_open == Some(agent) && !self.usage_all;
            self.usage_open = (!open).then_some(agent);
            self.usage_all = false;
            if self.usage_open.is_some() {
                self.maybe_refresh_agent_updates(false, cx);
            }
        }
        cx.notify();
    }

    /// Opens or closes the details of every agent, from the "+N" chip.
    fn toggle_usage_all(&mut self, first: Agent, cx: &mut Context<Self>) {
        if !self.just_dismissed(None) {
            let open = self.usage_open.is_some() && self.usage_all;
            self.usage_open = (!open).then_some(first);
            self.usage_all = !open;
            if self.usage_open.is_some() {
                self.maybe_refresh_agent_updates(false, cx);
            }
        }
        cx.notify();
    }

    /// Whether the backdrop has just closed this panel, in the same click.
    fn just_dismissed(&mut self, panel: Option<Agent>) -> bool {
        self.usage_dismissed
            .take()
            .is_some_and(|(closed, at)| closed == panel && at.elapsed() < DISMISS_CLICK)
    }

    /// The host answers once the new readings are in; they reach the details through
    /// the usage feed.
    fn refresh_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.usage_refreshing {
            return;
        }
        let Some(host) = self.usage_host() else {
            return;
        };
        if host == crate::hosts::HostId::Local {
            self.maybe_refresh_agent_updates(true, cx);
        }
        self.usage_refreshing = true;
        cx.notify();
        self.host_call(
            host,
            window,
            cx,
            |paths| Ok(hq_client::refresh_usage(paths)),
            |this, refreshed, _, _| {
                this.usage_refreshing = false;
                if let Err(error) = refreshed {
                    this.message = Some(format!("{error:#}"));
                }
            },
        );
    }

    /// Centred rings, nearest the limit first, as many as fit on one line; the rest
    /// fold into a "+N" chip that opens every agent's details. Below them, the label
    /// naming the agent nearest its limit (refresh-usage-on-activity D6, option A).
    fn render_usage_strip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.shown_usage().is_empty() {
            return None;
        }
        let chrome = self.theme.chrome;
        let now = hq_signals::now_ms() / 1000;
        let ordered = self.usage_by_limit(now);
        let room = self.sidebar_width() - 20.;
        let fit = (((room + RING_GAP) / (RING_PX + RING_GAP)).floor() as usize).max(1);
        let shown = if ordered.len() > fit {
            fit - 1
        } else {
            ordered.len()
        };
        let mut rings = div()
            .flex()
            .justify_center()
            .items_center()
            .gap(px(RING_GAP));
        for usage in &ordered[..shown] {
            rings = rings.child(self.usage_ring(usage, now, cx));
        }
        if let Some(first_hidden) = ordered.get(shown).map(|usage| usage.agent) {
            let hidden = ordered.len() - shown;
            let open = self.usage_open.is_some() && self.usage_all;
            let mut chip = div()
                .id("usage-more")
                .h(px(28.))
                .min_w(px(36.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .border_1()
                .border_color(hsla(chrome.sidebar_line))
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(hsla(chrome.text))
                .child(format!("+{hidden}"))
                .tooltip(move |window, cx| {
                    Tooltip::new(format!("{hidden} more agents")).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_usage_all(first_hidden, cx);
                }));
            if open {
                chip = chip.bg(hsla(chrome.selected));
            }
            rings = rings.child(chip);
        }
        // Another computer's usage says whose it is (add-merged-host-list D5).
        let host = self
            .usage_host()
            .and_then(|host| crate::hosts::label(&host));
        let label = match (usage::label(self.shown_usage(), now), host) {
            (Some(label), Some(host)) => Some(format!("{host} · {label}")),
            (None, Some(host)) => Some(host),
            (label, None) => label,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .py(px(8.))
                .border_t_1()
                .border_color(hsla(chrome.sidebar_line))
                .child(rings)
                .children(label.map(|label| {
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(chrome.muted))
                        .child(label)
                })),
        )
    }

    /// Agents nearest their limit first; unreadable ones last, in their usual order.
    fn usage_by_limit(&self, now: u64) -> Vec<&AgentUsage> {
        let mut ordered: Vec<&AgentUsage> = self.shown_usage().iter().collect();
        ordered.sort_by(|a, b| {
            let fill = |usage: &AgentUsage| usage::fill(usage, now).unwrap_or(-1.0);
            fill(b).total_cmp(&fill(a))
        });
        ordered
    }

    /// One agent's usage ring: its share used, its mark, and a click or Enter to open
    /// the details.
    fn usage_ring(&self, usage: &AgentUsage, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let agent = usage.agent;
        let rings = usage::rings(usage, now);
        let note = usage::update_note(usage, &jiff::Zoned::now());
        // An old reading greys its rings, except one near its limit, which stays a pale
        // red so a high share never looks calm (refine-background-mark-and-ring D2).
        let color = |percent: Option<f64>| {
            let near = percent.is_some_and(|percent| percent >= usage::NEAR_LIMIT_PERCENT);
            match (note.is_some(), near) {
                (true, true) => self.theme.old_near_limit(),
                (true, false) => chrome.muted,
                (false, true) => self.theme.near_limit(),
                (false, false) => chrome.text,
            }
        };
        let who = usage.account.as_ref().map_or_else(
            || agent.to_string(),
            |account| format!("{agent} ({})", usage::account_text(account)),
        );
        let used: Vec<String> = usage::ring_windows(usage, now)
            .into_iter()
            .map(|window| {
                format!(
                    "{} {}",
                    usage::window_name(window),
                    usage::percent_text(window.used_percent)
                )
            })
            .collect();
        let description = match (usage.read_at, used.is_empty()) {
            (Some(_), false) => match &note {
                Some(note) => format!("{who}: {} used. {note}", used.join(", ")),
                None => format!("{who}: {} used", used.join(", ")),
            },
            _ => format!(
                "{who}: {}",
                usage.problem.as_deref().unwrap_or("usage not available")
            ),
        };
        let has_update = self
            .usage_host()
            .is_none_or(|host| host == crate::hosts::HostId::Local)
            && self.agent_updates.has_update(agent);
        let mark_size = if rings.inner.is_some() { 11. } else { 16. };
        let mut ring = div()
            .id(SharedString::from(format!("usage-{agent}")))
            .relative()
            .rounded(px(8.))
            .cursor_pointer()
            .child(glyph::usage_ring(
                agent,
                rings,
                color(rings.outer),
                color(rings.inner),
                chrome,
                self.marks
                    .has(agent)
                    .then(|| self.marks.element(agent, mark_size, chrome.muted)),
            ))
            .when(has_update, |ring| {
                ring.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(hsla(chrome.accent)),
                )
            })
            .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_usage(agent, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.toggle_usage(agent, cx);
                    cx.stop_propagation();
                }
            }));
        if let Some(focus) = self.ring_focus.get(&agent) {
            ring = ring.track_focus(focus);
        }
        if self.usage_open == Some(agent) && !self.usage_all {
            ring = ring.bg(hsla(chrome.selected));
        }
        ring.into_any_element()
    }

    /// Details for the open ring: each window with a bar, share used and reset time,
    /// the reading's age, what the limits belong to, any problem, and Refresh. The
    /// rail has one ring, so from the rail every agent is listed (owner review,
    /// 2026-10-20).
    fn render_usage_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let agent = self.usage_open?;
        let rail = self.rail_shown();
        let shown: Vec<&AgentUsage> = if rail || self.usage_all {
            self.usage_by_limit(hq_signals::now_ms() / 1000)
        } else {
            self.shown_usage()
                .iter()
                .filter(|usage| usage.agent == agent)
                .collect()
        };
        if shown.is_empty() {
            return None;
        }
        let chrome = self.theme.chrome;
        let mut panel = div()
            .id("usage-popover")
            .absolute()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(hsla(chrome.sidebar_line))
            .bg(hsla(chrome.sidebar))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(hsla(chrome.text));
        // The details float at their own width, over the pane when the sidebar is
        // narrower (owner, 2026-10-21).
        panel = if rail {
            panel
                .left(px(self.sidebar_width() + 8.))
                .bottom(px(12.))
                .w(px(USAGE_PANEL_WIDTH))
        } else {
            panel
                .left(px(10.))
                .bottom(px(64.))
                .w(px((self.sidebar_width() - 20.).max(USAGE_PANEL_WIDTH)))
        }
        .max_h(px(560.))
        .overflow_y_scroll()
        // Presses inside the details stay with them, not the backdrop that closes them.
        .occlude()
        .children(self.render_usage_from(cx));
        for (index, usage) in shown.into_iter().enumerate() {
            if index > 0 {
                panel = panel.child(div().h(px(1.)).bg(hsla(chrome.sidebar_line)));
            }
            panel = panel.child(self.usage_details(usage, cx));
        }
        Some(
            panel.child(
                div().child(
                    Button::new("usage-refresh")
                        .icon(IconName::RefreshCw)
                        .label(if self.usage_refreshing {
                            "Refreshing…"
                        } else {
                            "Refresh"
                        })
                        .loading(self.usage_refreshing && !settings::reduce_motion())
                        .disabled(self.usage_refreshing)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.refresh_usage(window, cx)),
                        ),
                ),
            ),
        )
    }

    /// "Usage from" and one button per host, when more than one host is known
    /// (fix-usage-host D2). The shown host is the primary button; a host without a current
    /// reading cannot be chosen.
    fn render_usage_from(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = crate::hosts::all();
        if all.len() < 2 {
            return None;
        }
        let shown = self.usage_host();
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        for (index, host) in all.into_iter().enumerate() {
            let shown_here = shown.as_ref() == Some(&host);
            let button = Button::new(SharedString::from(format!("usage-from-{index}")))
                .small()
                .disabled(!self.holds_usage(&host))
                .label(crate::hosts::name(&host))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_usage_host(host.clone(), cx);
                }));
            // Styled as New Session's "Start on": the shown host is the primary button.
            buttons = buttons.child(if shown_here {
                button.primary()
            } else {
                button.ghost()
            });
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(hsla(self.theme.chrome.muted))
                        .child("Usage from"),
                )
                .child(buttons),
        )
    }

    /// One agent's part of the usage details.
    fn usage_details(&self, usage: &AgentUsage, cx: &mut Context<Self>) -> gpui::Div {
        let chrome = self.theme.chrome;
        let now = hq_signals::now_ms() / 1000;
        let local_now = jiff::Zoned::now();
        let agent = usage.agent;
        let local_usage_host = self
            .usage_host()
            .is_none_or(|host| host == crate::hosts::HostId::Local)
            && crate::hosts::has_local_host();
        let update_label = local_usage_host
            .then(|| self.agent_updates.plan(agent))
            .flatten()
            .filter(|plan| plan.update_available)
            .map(|plan| match plan.latest_version.as_deref() {
                Some(ver) => format!("Update to {ver}…"),
                None => "Update available…".to_owned(),
            });
        let mut part = div().flex().flex_col().gap(px(8.)).child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("{} usage", usage.agent)),
                )
                .children(usage.account.as_ref().map(|account| {
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(chrome.muted))
                        .child(usage::account_text(account))
                })),
        );
        if let Some(read_at) = usage.read_at {
            for row in usage::window_rows(usage) {
                let window = match row {
                    usage::WindowRow::Reading(window)
                        if !usage::has_reset(window, read_at, now) =>
                    {
                        window
                    }
                    usage::WindowRow::Reading(window) => {
                        part = part.child(reset_row(
                            usage::window_name(window),
                            usage::RESET_SINCE,
                            chrome.muted,
                        ));
                        continue;
                    }
                    usage::WindowRow::ResetBefore(minutes) => {
                        part = part.child(reset_row(
                            usage::length_name(minutes),
                            usage::RESET_BEFORE,
                            chrome.muted,
                        ));
                        continue;
                    }
                };
                let name = usage::window_name(window);
                let share = window.used_percent.clamp(0.0, 100.0);
                let bar_color = if share >= usage::NEAR_LIMIT_PERCENT {
                    self.theme.near_limit()
                } else {
                    chrome.text
                };
                let reset = window.resets_at.map_or_else(
                    || "reset time unknown".to_owned(),
                    |at| usage::reset_text(at, &local_now),
                );
                part = part.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(window_name_cell(name))
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(6.))
                                        .rounded(px(3.))
                                        .bg(hsla(chrome.track))
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded(px(3.))
                                                .w(gpui::relative((share / 100.0) as f32))
                                                .bg(hsla(bar_color)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(40.))
                                        .text_right()
                                        .child(usage::percent_text(share)),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(WINDOW_NAME_PX + 8.))
                                .text_size(px(12.5))
                                .text_color(hsla(chrome.muted))
                                .child(reset),
                        ),
                );
            }
            // No reading age: readings follow activity. Only a failed or overdue
            // update is said, with why (D4).
            if let Some(note) = usage::update_note(usage, &local_now) {
                part = part.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(chrome.amber))
                        .child(note),
                );
                if let Some(problem) = &usage.problem {
                    part = part.child(
                        div()
                            .text_size(px(12.))
                            .text_color(hsla(chrome.muted))
                            .child(problem.clone()),
                    );
                }
            }
        } else if let Some(problem) = &usage.problem {
            part = part.child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(chrome.amber))
                    .child(format!("Not available: {problem}")),
            );
        }
        if let Some(label) = update_label {
            let update_button =
                Button::new(SharedString::from(format!("usage-update-{}", agent.id())))
                    .xsmall()
                    .primary()
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_agent_updater(agent, window, cx);
                    }));
            part = part.child(div().flex().justify_end().child(update_button));
        }
        part
    }

    /// The sidebar's top control: a command field that opens "Add sessions", where
    /// the owner can also find and open any session (owner's choice of three designs).
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let mut soft = hsla(chrome.selected);
        soft.a = 0.6;
        let strong = hsla(chrome.selected);
        let shortcut = if shortcuts::MAC {
            "⌘O"
        } else {
            "Ctrl+Shift+O"
        };
        div()
            .flex_none()
            .pb(px(14.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("command-field")
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .overflow_hidden()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(hsla(chrome.sidebar_line))
                    .bg(soft)
                    .hover(move |style| style.bg(strong))
                    .cursor_text()
                    .child(
                        Icon::new(IconName::Search)
                            .small()
                            .text_color(hsla(chrome.muted)),
                    )
                    .child(
                        // Narrow sidebars shorten the words, never push the shortcut out.
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .text_color(hsla(chrome.muted))
                            .child("Add or find sessions…"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(hsla(chrome.track))
                            .text_size(px(11.5))
                            .text_color(hsla(chrome.muted))
                            .child(shortcut),
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_open_sessions(window, cx)),
                    ),
            )
            .child(self.render_office_button(false, cx))
            .into_any_element()
    }

    fn render_pane_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let background = translucent(
            Token::Background.get(&self.theme),
            self.look_appearance.opacity,
        );
        // Notes and titles wrap within a readable width instead of running off the pane.
        let note = |text: String| {
            div()
                .w_full()
                .max_w(px(PANE_TEXT_WIDTH))
                .text_center()
                .text_size(px(14.))
                .text_color(hsla(chrome.muted))
                .child(text)
        };
        let centred = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .px(px(24.))
            .bg(background);
        match &self.pane {
            Pane::Terminal { view, .. } => {
                let agent = self.terminal_part(view, cx);
                match self.shell_view().cloned() {
                    Some(shell) => {
                        let shell = self.terminal_part(&shell, cx);
                        self.render_split(agent, shell, cx)
                    }
                    None => div().size_full().child(agent).into_any_element(),
                }
            }
            Pane::Empty if !self.listed => {
                // This computer's host starts; without one, the first paired host connects.
                let first = crate::hosts::all().into_iter().next();
                let waiting = match first {
                    Some(crate::hosts::HostId::Local) => "Starting Headquarter…".to_owned(),
                    Some(remote) => format!("Connecting to {}…", crate::hosts::name(&remote)),
                    None => crate::hosts::NO_HOST_YET.to_owned(),
                };
                centred
                    .child(crate::loading::agents_checking_in(
                        "workspace-starting",
                        &self.marks,
                        STARTING_MARK,
                        chrome,
                        waiting,
                    ))
                    .into_any_element()
            }
            Pane::Empty => centred
                .child(note(if crate::hosts::none() {
                    "Connect to a host to see its sessions.".to_owned()
                } else if self.items(cx).is_empty() {
                    "Add sessions with + to keep them in view here.".to_owned()
                } else {
                    "Choose a session in the sidebar.".to_owned()
                }))
                .into_any_element(),
            Pane::Details(id) => {
                let Some(session) = self.session(id) else {
                    return centred
                        .child(note(
                            "This session is no longer known to the host.".to_owned(),
                        ))
                        .into_any_element();
                };
                let title = hq_protocol::sidebar::display_title(session);
                let heading = div()
                    .w_full()
                    .max_w(px(PANE_TEXT_WIDTH))
                    .text_center()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(chrome.text))
                    .child(title);
                let id = id.clone();
                if let Some(external) = &session.external {
                    let pid = external
                        .pid
                        .map_or_else(String::new, |pid| format!(" (process {pid})"));
                    if !external.background {
                        return centred
                            .child(heading)
                            .child(note(format!(
                                "Running in another terminal{pid}. Headquarter shows its status; close it there to continue it here."
                            )))
                            .into_any_element();
                    }
                    if self.resuming.as_deref() == Some(id.as_str()) {
                        return centred
                            .child(heading)
                            .child(note("Bringing it into Headquarter…".to_owned()))
                            .into_any_element();
                    }
                    let failed = self
                        .resume_failed
                        .as_ref()
                        .filter(|(failed, _, _)| *failed == id)
                        .map(|(_, reason, _)| reason.clone());
                    return centred
                        .child(heading)
                        .child(note(format!(
                            "Running in Claude Code's background{pid}. Bring it into Headquarter to continue it here."
                        )))
                        .children(failed.map(note))
                        .child(
                            Button::new("pane-bring-in")
                                .primary()
                                .label("Bring into Headquarter")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| this.bring_in(id.clone(), window, cx)
                                })),
                        )
                        .into_any_element();
                }
                if session.live {
                    let open = Button::new("pane-open").primary().on_click(
                        cx.listener(move |this, _, window, cx| this.open(&id, window, cx)),
                    );
                    // A phone has it: the same page as when it is taken while shown, and
                    // opening it here takes it back (refine-in-use-elsewhere D1, D3).
                    if let Some((heading, page_note)) = session.phone.as_ref().and_then(|name| {
                        in_use_page(
                            Some(&hq_protocol::Holder::Phone { name: name.clone() }),
                            false,
                        )
                    }) {
                        return centred
                            .child(self.marks.element(session.agent, 28., chrome.muted))
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(PANE_TEXT_WIDTH))
                                    .text_center()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(hsla(chrome.text))
                                    .child(heading),
                            )
                            .child(note(page_note))
                            .child(open.label("Use here"))
                            .into_any_element();
                    }
                    return centred
                        .child(heading)
                        .child(open.label("Open"))
                        .into_any_element();
                }
                if self.resuming.as_deref() == Some(id.as_str()) {
                    return centred
                        .child(heading)
                        .child(note("Opening…".to_owned()))
                        .into_any_element();
                }
                if session.starting {
                    return centred
                        .child(heading)
                        .child(note("Starting…".to_owned()))
                        .into_any_element();
                }
                // Inactive: the agent starts only when the owner asks (D4). The reason
                // a start failed comes from this window's try, else from the host's.
                let in_background = self
                    .resume_failed
                    .as_ref()
                    .is_some_and(|(failed, _, background)| *failed == id && *background);
                let resume_error = self
                    .resume_failed
                    .as_ref()
                    .filter(|(failed, _, _)| *failed == id)
                    .map(|(_, reason, _)| reason.clone());
                let reason = resume_error.clone().or_else(|| {
                    session
                        .start_error
                        .as_ref()
                        .map(|error| format!("Couldn't start: {}", error.reason))
                });
                let host = self.host_of(&id);
                let folder = hq_protocol::sidebar::home_path(&session.cwd, self.home_of(&host));
                // On the local host, trust the live directory check so restoring a moved
                // folder clears `folder_gone` immediately without waiting for a host list.
                let folder_gone = if host == crate::hosts::HostId::Local && !session.cwd.is_empty()
                {
                    !std::path::Path::new(&session.cwd).is_dir()
                } else {
                    !session.folder_exists
                };
                let can_relocate =
                    folder_gone && matches!(session.agent, Agent::Codex | Agent::Agy);
                let reason = if let Some(err) = resume_error {
                    Some(err)
                } else if folder_gone && session.agent == Agent::Claude {
                    Some(format!(
                        "The folder {folder} no longer exists. Claude Code locks conversations to their original folder path; move the folder back to resume it, or remove it from the sidebar."
                    ))
                } else if folder_gone && host != crate::hosts::HostId::Local {
                    Some(format!(
                        "The folder {folder} no longer exists on that host. Relocate it with `hq resume {} --cwd <path>` on the host, or remove it from the sidebar.",
                        session.name
                    ))
                } else if folder_gone {
                    Some(format!(
                        "The folder {folder} no longer exists. Locate the moved folder to resume, or remove this session from the sidebar."
                    ))
                } else {
                    reason
                };
                let actions = if folder_gone {
                    let remove = Button::new("pane-remove")
                        .danger()
                        .label("Remove from Sidebar")
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| this.request_close(id.clone(), cx)
                        }));
                    if can_relocate && host == crate::hosts::HostId::Local {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("pane-locate-folder")
                                    .primary()
                                    .label("Locate folder…")
                                    .on_click(cx.listener({
                                        let id = id.clone();
                                        move |this, _, window, cx| {
                                            this.locate_and_resume(id.clone(), window, cx)
                                        }
                                    })),
                            )
                            .child(remove)
                            .into_any_element()
                    } else {
                        remove.into_any_element()
                    }
                } else if in_background {
                    Button::new("pane-bring-in")
                        .primary()
                        .label("Bring into Headquarter")
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| this.bring_in(id.clone(), window, cx)
                        }))
                        .into_any_element()
                } else {
                    Button::new("pane-resume")
                        .primary()
                        .label("Resume Session")
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| this.resume(id.clone(), window, cx)
                        }))
                        .into_any_element()
                };
                centred
                    .id("pane-inactive")
                    .track_focus(&self.pane_focus)
                    .on_key_down(cx.listener({
                        let id = id.clone();
                        move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "enter"
                                && this.resuming.is_none()
                                && !folder_gone
                            {
                                cx.stop_propagation();
                                this.resume(id.clone(), window, cx);
                            }
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.marks.element(session.agent, 18., chrome.muted))
                            .child(heading),
                    )
                    .child(note(folder))
                    .child(note("Inactive".to_owned()))
                    .children(reason.map(|reason| {
                        div()
                            .w_full()
                            .max_w(px(PANE_TEXT_WIDTH))
                            .text_center()
                            .text_size(px(13.))
                            .text_color(hsla(chrome.amber))
                            .child(reason)
                    }))
                    .child(actions)
                    .into_any_element()
            }
        }
    }
}

fn system_mode(appearance: WindowAppearance) -> Mode {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
    }
}

/// `color` at the window's background opacity.
/// `color` at the window's background opacity, times the colour's own.
fn translucent(color: impl Into<crate::theme::Paint>, opacity: f32) -> gpui::Hsla {
    let mut color = hsla(color);
    color.a *= opacity;
    color
}

/// A usage window shown without a number, with why.
/// A window's name in usage details, shared by every row so all keep it on one line:
/// "week · Gemini 4 Argon" never wraps; the bar or the words beside it give way
/// (fix-usage-reset-row-names).
fn window_name_cell(name: String) -> gpui::Div {
    div()
        .flex_none()
        .min_w(px(WINDOW_NAME_PX))
        .whitespace_nowrap()
        .child(name)
}

fn reset_row(name: String, words: &'static str, muted: crate::theme::Paint) -> gpui::Div {
    div()
        .flex()
        .gap(px(8.))
        .child(window_name_cell(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(muted))
                .child(words),
        )
}

fn overlay(chrome: Chrome) -> gpui::Hsla {
    crate::modal::shade(chrome)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A drag that ended outside any drop target still ends the resize.
        if self.resizing && !cx.has_active_drag() {
            self.finish_resize(cx);
        }
        self.follow_shown();
        let chrome = self.theme.chrome;
        let pane = self.render_pane(window, cx);
        let usage_popover = self.render_usage_popover(cx);
        // A click anywhere outside the details closes them.
        let usage_backdrop = usage_popover.is_some().then(|| {
            div()
                .id("usage-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let panel = (!this.usage_all).then_some(this.usage_open).flatten();
                        this.usage_dismissed = Some((panel, Instant::now()));
                        this.usage_open = None;
                        this.usage_all = false;
                        cx.notify();
                    }),
                )
        });
        let creator = match &self.modal {
            Some(Modal::Creator { view, .. }) => Some(view.clone()),
            _ => None,
        };
        let modal = self.modal.as_ref().and_then(|modal| {
            let content = match modal {
                Modal::Open { view: open, .. } => open.clone().into_any_element(),
                Modal::New { view: new, .. } => new.clone().into_any_element(),
                Modal::Theme { view: switcher, .. } => switcher.clone().into_any_element(),
                Modal::Shortcuts { view: keys, .. } => keys.clone().into_any_element(),
                Modal::AgentUpdate { view: updater, .. } => updater.clone().into_any_element(),
                // The creator keeps the app in view: no dimming, its own layer.
                Modal::Creator { .. } => return None,
            };
            Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(overlay(chrome))
                    // Clicks on the window's empty parts or around it must not reach the
                    // sidebar underneath, whose command field would open a new window and
                    // drop the picks.
                    .occlude()
                    .child(content),
            )
        });
        div()
            .size_full()
            .relative()
            .flex()
            .text_size(px(14.))
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.report_interaction(window, cx);
            }))
            .capture_key_down(cx.listener(|this, _, window, cx| {
                this.report_interaction(window, cx);
            }))
            .on_scroll_wheel(cx.listener(|this, _, window, cx| {
                this.report_interaction(window, cx);
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &menus::Quit, window, cx| {
                this.request_quit(window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::ThemeSwitcher, window, cx| {
                this.run_shortcut(Shortcut::ThemeSwitcher, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::Minimize, window, cx| {
                this.run_shortcut(Shortcut::Minimize, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::NewSession, window, cx| {
                this.run_shortcut(Shortcut::NewSession, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::OpenSessions, window, cx| {
                this.run_shortcut(Shortcut::OpenSessions, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::CheckForUpdates, window, cx| {
                this.check_for_update(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::RemoteControl, window, cx| {
                this.open_remote_window(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &menus::KeyboardShortcuts, window, cx| {
                    this.run_shortcut(Shortcut::KeyboardShortcuts, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &menus::ToggleShell, window, cx| {
                this.run_shortcut(Shortcut::ToggleShell, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::Office, window, cx| {
                this.run_shortcut(Shortcut::Office, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::UsageWindow, window, cx| {
                this.show_resources_window(window, cx);
            }))
            .on_drag_move(cx.listener(
                |this, event: &gpui::DragMoveEvent<rail::DividerDrag>, _, cx| {
                    this.drag_divider(f32::from(event.event.position.x), cx);
                },
            ))
            .on_drop(cx.listener(|this, _: &rail::DividerDrag, _, cx| {
                this.finish_resize(cx);
            }))
            .child(
                self.sidebar_view.clone().cached(
                    StyleRefinement::default()
                        .w(px(self.sidebar_width()))
                        .flex_none()
                        .h_full(),
                ),
            )
            .child(div().flex_1().min_w_0().h_full().child(pane))
            .child(self.render_divider(cx))
            .children(usage_backdrop)
            .children(usage_popover)
            .children(modal)
            .children(creator)
            .children(self.render_confirm_delete(cx))
            .children(self.render_confirm_close(cx))
            .children(self.render_update_window(cx))
            .children(self.render_remote_window(cx))
            .children(self.render_connect_window(cx))
            .children(self.render_resources(window, cx))
            .children(self.render_notice(cx))
            // Last, so it covers every window: quitting can be asked from anywhere
            // (fix-quit-over-windows D1).
            .children(self.render_quit(cx))
            // Over everything, as the system's own title bar would be.
            .children(self.render_caption_buttons(window, cx))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.sidebar_focus.clone()
    }
}

/// How long the feed waits before reaching a remote host again, at first and at most
/// (add-remote-desktop-client D4).
const RECONNECT_FIRST: Duration = Duration::from_secs(1);
const RECONNECT_MOST: Duration = Duration::from_secs(30);

/// How following a host's sessions ended.
enum Followed {
    /// The window no longer listens (the owner switched hosts, or it closed).
    Gone,
    /// It worked for a while, then the connection ended.
    Ended(String),
    /// It never got the list.
    Failed(String),
    /// The owner has to act: the host removed this computer, or versions differ.
    Final(HostTrouble),
}

/// Runs on its own thread for one host: lists its sessions, then forwards every change. A
/// remote host is reached again with backoff while the window listens; this computer's host
/// is not, as before.
fn watch_sessions(id: &crate::hosts::HostId, tx: &UnboundedSender<ListEvent>) {
    let fail = |trouble: HostTrouble| {
        let _ = tx.unbounded_send(ListEvent::Failed(trouble));
    };
    let mut delay = RECONNECT_FIRST;
    loop {
        let host = match crate::hosts::host(id) {
            Ok(host) => host,
            Err(error) => return fail(HostTrouble::other(format!("{error:#}"))),
        };
        let remote = host.link().is_some();
        let reason = match follow_host(&host, tx) {
            Followed::Gone => return,
            // Versions differ: said once more each try, and tried again until the older side
            // is updated (fix-hosts-menu-reason D4).
            Followed::Final(trouble) if remote && trouble.retries() => {
                if tx.unbounded_send(ListEvent::Failed(trouble)).is_err()
                    || !wait_while_listened(tx, RECONNECT_MOST)
                {
                    return;
                }
                continue;
            }
            Followed::Final(trouble) => return fail(trouble),
            Followed::Failed(message) | Followed::Ended(message) if !remote => {
                return fail(HostTrouble::other(message));
            }
            Followed::Ended(message) => {
                delay = RECONNECT_FIRST;
                message
            }
            Followed::Failed(message) => message,
        };
        if tx.unbounded_send(ListEvent::Reconnecting(reason)).is_err()
            || !wait_while_listened(tx, delay)
        {
            return;
        }
        delay = (delay * 2).min(RECONNECT_MOST);
    }
}

/// Waits `delay`, or less if the window stops listening; false then.
fn wait_while_listened(tx: &UnboundedSender<ListEvent>, delay: Duration) -> bool {
    let until = Instant::now() + delay;
    while Instant::now() < until {
        if tx.is_closed() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

/// A failure only the owner can resolve; `None` when trying again may help.
fn link_failure(error: &anyhow::Error) -> Option<HostTrouble> {
    match link_error(error)? {
        hq_client::LinkError::NotKnown => Some(HostTrouble::pair_again()),
        hq_client::LinkError::Mismatch {
            host_protocol,
            host_version,
        } => Some(HostTrouble::update(*host_protocol, host_version.clone())),
        _ => None,
    }
}

/// The link's own error behind `error`: client calls carry it inside an `io::Error`.
pub(crate) fn link_error(error: &anyhow::Error) -> Option<&hq_client::LinkError> {
    error.chain().find_map(|cause| {
        cause.downcast_ref::<hq_client::LinkError>().or_else(|| {
            cause
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
                .and_then(|inner| inner.downcast_ref::<hq_client::LinkError>())
        })
    })
}

fn follow_host(host: &hq_client::Host, tx: &UnboundedSender<ListEvent>) -> Followed {
    let (mut feed, catalog) = match SessionFeed::open(host, true) {
        Ok(opened) => opened,
        Err(error) => {
            if let Some(trouble) = link_failure(&error) {
                return Followed::Final(trouble);
            }
            return Followed::Failed(format!("cannot reach the Headquarter host: {error:#}"));
        }
    };
    if let Some(link) = host.link() {
        crate::hosts::remember_address(link);
        if let Ok(folder) = hq_client::list_folder(host, "")
            && tx.unbounded_send(ListEvent::Home(folder.home)).is_err()
        {
            return Followed::Gone;
        }
    }
    if let Ok(control) = feed.control()
        && tx.unbounded_send(ListEvent::Control(control)).is_err()
    {
        return Followed::Gone;
    }
    let all = ListEvent::All {
        sessions: catalog.sessions,
        groups: catalog.groups,
        usage: catalog.usage,
    };
    if tx.unbounded_send(all).is_err() {
        return Followed::Gone;
    }
    loop {
        let event = match feed.next_change() {
            Ok(Some(Change::Session(session))) => ListEvent::Changed(session),
            Ok(Some(Change::Groups(groups))) => ListEvent::Groups(groups),
            Ok(Some(Change::Usage(agents))) => ListEvent::Usage(agents),
            Ok(Some(Change::Details { session, details })) => {
                ListEvent::Details { session, details }
            }
            Ok(Some(Change::LastDevice(here))) => ListEvent::LastDevice(here),
            Ok(None) => {
                return Followed::Ended("the Headquarter host closed the connection".to_owned());
            }
            Err(error) => return Followed::Ended(format!("{error:#}")),
        };
        if tx.unbounded_send(event).is_err() {
            return Followed::Gone;
        }
    }
}

/// A working or starting row's word in the accent colour, then three dots lit one after
/// another (refresh-pane-and-status D1). `lit` is `None` while motion is held still, when
/// all three show at full strength, and `Some(None)` on the step where all rest.
/// A status word followed by three dots in `color`; `lit` picks the bright one while
/// they move, `None` keeps them all bright.
fn dotted_word(word: &'static str, lit: Option<Option<usize>>, color: Paint) -> AnyElement {
    let color = hsla(color);
    let dot = |index: usize| {
        let bright = match lit {
            None => true,
            Some(lit) => lit == Some(index),
        };
        div()
            .size(px(3.5))
            .rounded_full()
            .bg(color)
            .opacity(if bright { 1.0 } else { 0.3 })
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.5))
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color)
        .child(div().mr(px(1.5)).child(word))
        .child(dot(0))
        .child(dot(1))
        .child(dot(2))
        .into_any_element()
}

/// What closing a running session would cut short, as a sentence before the rest of the
/// question; empty when nothing would be.
fn closing_interrupts(session: &SessionInfo) -> String {
    match session.status {
        Status::NeedsYou => "It needs you. ".to_owned(),
        Status::Working => "It is still working. ".to_owned(),
        _ => hq_protocol::sidebar::background_counts(&session.background)
            .map(|counts| format!("It still runs {counts} in the background. "))
            .unwrap_or_default(),
    }
}

/// A failed resume for the session pane: what the host said, and whether it was because the
/// conversation runs in Claude Code's background.
fn refusal(error: anyhow::Error) -> (String, bool) {
    let background = error
        .downcast_ref::<hq_client::Refused>()
        .is_some_and(|refused| refused.code == hq_protocol::ErrorCode::RunningInBackground);
    (format!("{error:#}"), background)
}

/// Exact delay until the next sidebar relative-age string (`0m`->`1m`, `59m`->`1h`,
/// `23h`->`1d`, `6d`->`1w`) will change.
fn next_age_rollover(sessions: &[SessionInfo], now_ms: u64, usage_visible: bool) -> Duration {
    let cap = if usage_visible {
        CLOCK_USAGE_MAX
    } else {
        CLOCK_MAX
    };
    let mut soonest = cap;
    for session in sessions.iter().filter(|session| session.in_sidebar) {
        let elapsed_ms = now_ms.saturating_sub(session.last_activity_at);
        let bucket_ms: u64 = match elapsed_ms / 1_000 {
            0..3_600 => 60_000,
            3_600..86_400 => 3_600_000,
            86_400..1_209_600 => 86_400_000,
            _ => 604_800_000,
        };
        let remaining_ms = bucket_ms - (elapsed_ms % bucket_ms);
        let remaining = Duration::from_millis(remaining_ms).max(CLOCK_MIN);
        if remaining < soonest {
            soonest = remaining;
        }
    }
    soonest.max(CLOCK_MIN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_client::LinkError;

    /// As a client call returns it: the link's error inside an `io::Error`, with context.
    fn from_a_call(error: LinkError) -> anyhow::Error {
        anyhow::Error::from(std::io::Error::from(error)).context("cannot follow the sessions")
    }

    #[test]
    fn a_host_on_another_release_needs_an_update_and_is_tried_again() {
        let trouble = link_failure(&from_a_call(LinkError::Mismatch {
            host_protocol: 14,
            host_version: "0.1.24".into(),
        }))
        .expect("the owner has to act");
        assert_eq!(trouble, HostTrouble::update(14, "0.1.24".into()));
        assert!(trouble.retries());
    }

    #[test]
    fn a_host_that_removed_this_computer_asks_to_pair_again_and_a_drop_retries() {
        let removed = link_failure(&from_a_call(LinkError::NotKnown));
        assert_eq!(removed, Some(HostTrouble::pair_again()));
        let dropped = from_a_call(LinkError::Unreachable("timed out".into()));
        assert_eq!(link_failure(&dropped), None, "reconnects instead");
    }

    #[test]
    fn closing_says_what_it_would_cut_short() {
        let mut session = sidebar_session(0, true);
        assert_eq!(closing_interrupts(&session), "");
        session.background.commands = 2;
        assert_eq!(
            closing_interrupts(&session),
            "It still runs 2 shells in the background. "
        );
        session.status = Status::Working;
        assert_eq!(closing_interrupts(&session), "It is still working. ");
    }

    fn sidebar_session(last_activity_at: u64, in_sidebar: bool) -> SessionInfo {
        SessionInfo {
            id: "s".into(),
            agent: Agent::Claude,
            cwd: "/tmp".into(),
            name: "s".into(),
            agent_session_id: None,
            status: Status::Done,
            needs_reason: None,
            created_at: 0,
            last_activity_at,
            ended_at: None,
            live: true,
            origin: hq_protocol::Origin::Hosted,
            title: None,
            external: None,
            in_sidebar,
            group: None,
            owner_named: false,
            starting: false,
            start_error: None,
            offered: true,
            phone: None,
            background: hq_signals::work::BackgroundWork::default(),
            review: false,
            folder_exists: true,
        }
    }

    #[test]
    fn next_age_rollover_tracks_exact_bucket_boundaries() {
        let now = 100_000_000;
        // 45 seconds old -> flips from 0m to 1m in 15 seconds.
        let recent = vec![sidebar_session(now - 45_000, true)];
        assert_eq!(
            next_age_rollover(&recent, now, false),
            Duration::from_secs(15)
        );
        // 3h 20m old -> flips from 3h to 4h in 40 minutes, not 30 seconds.
        let hours = vec![sidebar_session(now - (3 * 3_600 + 20 * 60) * 1_000, true)];
        assert_eq!(
            next_age_rollover(&hours, now, false),
            Duration::from_secs(40 * 60)
        );
        // Usage details open caps at 60 s so usage update timestamps stay fresh.
        assert_eq!(
            next_age_rollover(&hours, now, true),
            Duration::from_secs(60)
        );
        // Non-sidebar sessions do not wake the sidebar clock.
        let hidden = vec![sidebar_session(now - 5_000, false)];
        assert_eq!(next_age_rollover(&hidden, now, false), CLOCK_MAX);
    }
}
