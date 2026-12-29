//! Agents' usage readings, owned by the host so the app and `hq usage` show the same
//! numbers (`add-quota-footer` design D1). Readings follow activity
//! (`refresh-usage-on-activity` D1): Codex is read soon after a Codex turn ends and every
//! few minutes, Claude from its sessions' reports and from a hidden `/usage` read, agy from
//! its own headless `/usage` (add-agy-usage). Nothing is read while no one looks.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use hq_protocol::{AgentUsage, Frame, Response, UsageWindow};
use hq_signals::adapters;
use hq_signals::event::Agent;
use hq_signals::now_ms;
use hq_signals::quota::{
    self, Account, AgyFailure, AgyFailureCause, QuotaReading, QuotaReport, QuotaWindow,
};

use super::{Host, lock};
use crate::session::Outgoing;

/// Refresh requests closer together than this reuse the reading in progress or just
/// taken.
const REFRESH_FLOOR: Duration = Duration::from_secs(30);
/// The longest a refresh waits for its reads: the hidden `/usage` read's own limits
/// (start, screen, exit) with room to spare. Codex's limit is shorter.
const REFRESH_WAIT: Duration = Duration::from_secs(40);
/// How often the Claude snapshot file is checked while a client shows usage.
const CLAUDE_INTERVAL: Duration = Duration::from_secs(10);
const CODEX_TIMEOUT: Duration = Duration::from_secs(15);
/// How soon after a hosted Codex turn ends Codex is read; turns ending together share it.
const CODEX_AFTER_TURN: Duration = Duration::from_secs(10);
/// How soon a failed Codex read is tried again.
const CODEX_RETRY: Duration = Duration::from_secs(60);
/// What the owner sees when a provider does not report its usage: the provider's side,
/// and what to try. The technical reason goes to the host log.
const CODEX_UNREPORTED: &str =
    "Codex didn't report its usage. Open Codex once to check it is signed in, then refresh.";
const CLAUDE_UNREPORTED: &str = "Claude Code didn't report its usage. Open Claude Code once to check it is signed in, then refresh.";
const CLAUDE_TRUST: &str = "Claude Code asked whether to trust a folder before showing its usage. Open Claude Code once in one of your project folders and answer, then refresh.";
/// The read's error when none of the sessions' folders is trusted by Claude Code; shown as
/// `CLAUDE_TRUST`, since the same answer fixes it.
const NO_TRUSTED_FOLDER: &str = "no session folder is trusted by Claude Code";
/// How often the hidden `/usage` read runs while a client shows usage.
const CLAUDE_SCREEN_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// A Claude turn in another terminal starts a hidden read at most this often.
const CLAUDE_ELSEWHERE_FLOOR: Duration = Duration::from_secs(2 * 60);
const CLAUDE_ACCOUNT_TIMEOUT: Duration = Duration::from_secs(10);
/// agy's `/usage` answered in about 8 s on 2026-10-23.
const AGY_TIMEOUT: Duration = Duration::from_secs(30);
/// How often agy is read while a client shows usage, as for Claude's hidden read.
const AGY_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// How soon after a hosted agy turn ends agy is read; turns ending together share it.
const AGY_AFTER_TURN: Duration = Duration::from_secs(10);
const AGY_UNREPORTED: &str =
    "agy didn't report its usage. Open agy once to check it is signed in, then refresh.";
const AGY_ACCOUNT: &str = "Google needs you to sign in or verify your account for agy. Open agy once and follow what it asks, then refresh.";
const AGY_CONNECTION: &str =
    "agy couldn't reach its service. Check the internet connection, then refresh.";
const LOOP: Duration = Duration::from_secs(1);

/// What the owner sees when agy gave no usage.
fn agy_problem_text(cause: AgyFailureCause) -> &'static str {
    match cause {
        AgyFailureCause::Account => AGY_ACCOUNT,
        AgyFailureCause::Connection => AGY_CONNECTION,
        AgyFailureCause::Other => AGY_UNREPORTED,
    }
}

#[derive(Default)]
pub(super) struct UsageBook {
    /// The last good Codex reading.
    codex: Option<QuotaReading>,
    /// Why the last Codex read failed, if it did.
    codex_problem: Option<String>,
    codex_started: Option<Instant>,
    codex_reading: bool,
    claude_stamp: Option<SystemTime>,
    claude_checked: Option<Instant>,
    /// Accounts as last read, in memory only.
    codex_account: Option<Account>,
    claude_account: Option<Account>,
    claude_account_read: Option<Instant>,
    /// When a Codex read is due because a hosted Codex turn ended.
    codex_after_turn: Option<Instant>,
    /// The last good hidden `/usage` read, with per-model windows.
    claude_screen: Option<QuotaReading>,
    /// Why the last hidden read failed, if it did.
    claude_problem: Option<String>,
    claude_screen_started: Option<Instant>,
    claude_screen_reading: bool,
    /// The last good agy reading, and why the last read failed, if it did.
    agy: Option<QuotaReading>,
    agy_account: Option<Account>,
    agy_problem: Option<String>,
    agy_started: Option<Instant>,
    agy_reading: bool,
    /// When an agy read is due because a hosted agy turn ended.
    agy_after_turn: Option<Instant>,
}

impl Host {
    fn codex_file(&self) -> PathBuf {
        self.paths.dir.join("quota").join("codex.json")
    }

    fn agy_file(&self) -> PathBuf {
        self.paths.dir.join("quota").join("agy.json")
    }

    /// An empty folder of the host's own for agy's `/usage`, so the read touches no
    /// project of the owner's.
    pub(super) fn agy_folder(&self) -> PathBuf {
        self.paths.dir.join("quota").join("agy-workspace")
    }

    fn claude_file(&self) -> PathBuf {
        hq_signals::helpers::claude_snapshot_path_in(&self.paths.dir)
    }

    fn legacy_claude_file(&self) -> PathBuf {
        hq_signals::helpers::legacy_claude_snapshot_path_in(&self.paths.dir)
    }

    /// Loads the last saved readings and moves the Claude snapshot from its Phase 0
    /// place, so a restart shows numbers at once with their age.
    pub(super) fn load_usage(&self) {
        let old = self.legacy_claude_file();
        let current = self.claude_file();
        if let Ok(true) = quota::migrate_snapshot(&old, &current) {
            self.log.line("usage snapshot moved agent=claude");
        }
        if let QuotaReport::Available(reading) =
            quota::read_snapshot(&self.codex_file(), Agent::Codex)
        {
            lock(&self.usage).codex = Some(reading);
        }
        if let QuotaReport::Available(reading) = quota::read_snapshot(&self.agy_file(), Agent::Agy)
        {
            lock(&self.usage).agy = Some(reading);
        }
    }

    pub(super) fn usage_loop(self: Arc<Self>) {
        loop {
            thread::sleep(LOOP);
            // Agents started before the login-shell PATH is known may not find `node`.
            if !self.has_usage_subscribers() || !self.login_path_is_settled() {
                continue;
            }
            let (codex_due, claude_due, screen_due, agy_due) = {
                let mut book = lock(&self.usage);
                let after_turn = book
                    .codex_after_turn
                    .is_some_and(|due| Instant::now() >= due);
                if after_turn {
                    book.codex_after_turn = None;
                }
                let wait = if book.codex_problem.is_some() {
                    CODEX_RETRY.min(self.usage_interval)
                } else {
                    self.usage_interval
                };
                let codex_due = !book.codex_reading
                    && (after_turn
                        || book
                            .codex_started
                            .is_none_or(|started| started.elapsed() >= wait));
                let screen_due = !book.claude_screen_reading
                    && book
                        .claude_screen_started
                        .is_none_or(|started| started.elapsed() >= CLAUDE_SCREEN_INTERVAL);
                let claude_due = book
                    .claude_checked
                    .is_none_or(|checked| checked.elapsed() >= CLAUDE_INTERVAL);
                let agy_after_turn = book.agy_after_turn.is_some_and(|due| Instant::now() >= due);
                if agy_after_turn {
                    book.agy_after_turn = None;
                }
                let agy_due = !book.agy_reading
                    && (agy_after_turn
                        || book
                            .agy_started
                            .is_none_or(|started| started.elapsed() >= AGY_INTERVAL));
                (codex_due, claude_due, screen_due, agy_due)
            };
            if codex_due {
                self.start_codex_read();
            }
            if screen_due {
                self.start_claude_screen_read();
            }
            if agy_due {
                self.start_agy_read();
            }
            let account_changed = self.read_claude_account_when_due();
            if (claude_due && self.claude_snapshot_changed()) || account_changed {
                self.broadcast_usage();
            }
        }
    }

    fn has_usage_subscribers(&self) -> bool {
        lock(&self.subscribers)
            .iter()
            .any(|subscriber| subscriber.usage)
    }

    /// `Usage`: for one-shot callers (such as `hq usage`), reads Codex synchronously when it
    /// has never been read or the interval passed so the answer is current without an app open.
    /// Subscribers (desktop and phone, which receive `UsageChanged`) never block on subprocess
    /// reads: due refreshes kick off in the background so scroll pacing and UI queries stay
    /// immediate.
    pub(super) fn usage(self: &Arc<Self>, subscribed: bool) -> Vec<AgentUsage> {
        if subscribed {
            // Defer background spawns until login-shell PATH settles, matching usage_loop().
            let settled = self.login_path_is_settled();
            let codex_due = {
                let book = lock(&self.usage);
                subscribed_usage_due(
                    settled,
                    self.agent_wanted(Agent::Codex),
                    book.codex_reading,
                    book.codex_started,
                    self.usage_interval,
                )
            };
            if codex_due {
                self.start_codex_read();
            }
            if settled {
                self.start_claude_account_read_when_due();
            }
            return self.usage_report();
        }
        self.wait_for_login_path();
        let run_codex = self.agent_wanted(Agent::Codex) && {
            let mut book = lock(&self.usage);
            let due = !book.codex_reading
                && book
                    .codex_started
                    .is_none_or(|started| started.elapsed() >= self.usage_interval);
            if due {
                book.codex_reading = true;
            }
            due
        };
        if run_codex {
            self.read_codex_now();
            self.usage_settled.notify_all();
        }
        self.read_claude_account_when_due();
        self.usage_report()
    }

    /// `RefreshUsage`: reads again unless a read is under way or a good one was just
    /// taken (a failed one is read again at once, fix-claude-usage-folder D2), and
    /// returns once no read is under way, so the answer means the readings are in;
    /// subscribers get the result.
    pub(super) fn refresh_usage(self: &Arc<Self>) {
        self.wait_for_login_path();
        let recent = {
            let book = lock(&self.usage);
            book.codex_reading
                || (book.codex_problem.is_none()
                    && book.codex_started.is_some_and(|started| {
                        started.elapsed() < REFRESH_FLOOR.min(self.usage_interval)
                    }))
        };
        self.claude_snapshot_changed();
        let screen_recent = {
            let book = lock(&self.usage);
            book.claude_screen_reading
                || (book.claude_problem.is_none()
                    && book
                        .claude_screen_started
                        .is_some_and(|started| started.elapsed() < REFRESH_FLOOR))
        };
        if !screen_recent {
            self.start_claude_screen_read();
        }
        let agy_recent = {
            let book = lock(&self.usage);
            book.agy_reading
                || (book.agy_problem.is_none()
                    && book
                        .agy_started
                        .is_some_and(|started| started.elapsed() < REFRESH_FLOOR))
        };
        if !agy_recent {
            self.start_agy_read();
        }
        if recent {
            self.broadcast_usage();
        } else {
            self.start_codex_read();
        }
        let book = lock(&self.usage);
        let _ = self
            .usage_settled
            .wait_timeout_while(book, REFRESH_WAIT, |book| {
                book.codex_reading || book.claude_screen_reading || book.agy_reading
            });
    }

    /// A hosted Codex session finished a turn: read Codex again shortly.
    pub(super) fn codex_turn_ended(&self) {
        let mut book = lock(&self.usage);
        if book.codex_after_turn.is_none() {
            book.codex_after_turn = Some(Instant::now() + CODEX_AFTER_TURN);
        }
    }

    /// Live quota windows and plan tier pushed by a hosted agy 1.5+ session's statusLine.
    /// Avoids redundant `agy usage --json` polling while sessions are active, and throttles
    /// disk writes and broadcasts when only `reset_in_seconds` ticks down.
    pub(super) fn update_agy_usage_from_status_line(
        &self,
        windows: Vec<QuotaWindow>,
        plan_tier: Option<String>,
        now_secs: u64,
    ) {
        if !self.agent_wanted(Agent::Agy) {
            return;
        }
        let next_account = plan_tier.map(|plan| Account::Subscription { plan: Some(plan) });
        let (to_save, changed) = {
            let mut book = lock(&self.usage);
            let mut changed = false;
            if next_account.is_some() && book.agy_account != next_account {
                book.agy_account = next_account;
                changed = true;
            }
            let mut to_save = None;
            if !windows.is_empty() {
                book.agy_started = Some(Instant::now());
                let cleared_problem = book.agy_problem.take().is_some();
                if cleared_problem || agy_windows_changed(book.agy.as_ref(), &windows, now_secs) {
                    let reading = QuotaReading {
                        provider: Agent::Agy,
                        windows,
                        read_at: now_secs,
                    };
                    book.agy = Some(reading.clone());
                    to_save = Some(reading);
                    changed = true;
                }
            }
            (to_save, changed)
        };
        if let Some(reading) = to_save
            && let Err(error) = quota::save_snapshot(&self.agy_file(), &reading)
        {
            self.log
                .line(&format!("usage snapshot not saved agent=agy error={error}"));
        }
        if changed {
            self.broadcast_usage();
        }
    }

    /// A hosted agy session finished a turn: read agy again shortly.
    pub(super) fn agy_turn_ended(&self) {
        let mut book = lock(&self.usage);
        if book.agy_after_turn.is_none() {
            book.agy_after_turn = Some(Instant::now() + AGY_AFTER_TURN);
        }
    }

    fn start_agy_read(self: &Arc<Self>) {
        if !self.agent_wanted(Agent::Agy) {
            return;
        }
        {
            let mut book = lock(&self.usage);
            if book.agy_reading {
                return;
            }
            book.agy_reading = true;
            book.agy_started = Some(Instant::now());
        }
        let host = Arc::clone(self);
        thread::spawn(move || {
            host.read_agy_now();
            host.broadcast_usage();
            host.usage_settled.notify_all();
        });
    }

    /// Runs agy's `/usage`. A failure keeps the last good reading and records why. The
    /// caller has set `agy_reading`.
    fn read_agy_now(&self) {
        let folder = self.agy_folder();
        let report = match self.resolve_agent(Agent::Agy) {
            Ok(agy) => match std::fs::create_dir_all(&folder) {
                Ok(()) => quota::read_agy(&agy, &folder, AGY_TIMEOUT, now_ms() / 1000),
                Err(error) => Err(AgyFailure {
                    cause: AgyFailureCause::Other,
                    reason: format!("cannot make {}: {error}", folder.display()),
                }),
            },
            Err(error) => {
                self.log.line(&format!(
                    "usage read agent=agy failed reason={}",
                    problem_text(*error)
                ));
                // Nothing to open or sign in to: the plain line for usage that cannot
                // be read at all.
                let mut book = lock(&self.usage);
                book.agy_reading = false;
                book.agy_problem = Some(quota::not_available_text(Agent::Agy));
                return;
            }
        };
        let mut book = lock(&self.usage);
        book.agy_reading = false;
        match report {
            Ok(reading) => {
                if let Err(error) = quota::save_snapshot(&self.agy_file(), &reading) {
                    self.log
                        .line(&format!("usage snapshot not saved agent=agy error={error}"));
                }
                book.agy = Some(reading);
                book.agy_problem = None;
            }
            Err(AgyFailure { cause, reason }) => {
                self.log
                    .line(&format!("usage read agent=agy failed reason={reason}"));
                book.agy_problem = Some(agy_problem_text(cause).to_owned());
            }
        }
        self.log.line(&format!(
            "usage read agent=agy ok={}",
            book.agy_problem.is_none()
        ));
    }

    /// A Claude session in another terminal finished a turn: its usage changed, so read
    /// `/usage` again unless that happened recently.
    pub(super) fn claude_turn_ended_elsewhere(self: &Arc<Self>) {
        if !self.has_usage_subscribers() || !self.login_path_is_settled() {
            return;
        }
        let recent = lock(&self.usage)
            .claude_screen_started
            .is_some_and(|started| started.elapsed() < CLAUDE_ELSEWHERE_FLOOR);
        if !recent {
            self.start_claude_screen_read();
        }
    }

    fn start_claude_screen_read(self: &Arc<Self>) {
        if !self.agent_wanted(Agent::Claude) {
            return;
        }
        {
            let mut book = lock(&self.usage);
            if book.claude_screen_reading {
                return;
            }
            book.claude_screen_reading = true;
            book.claude_screen_started = Some(Instant::now());
        }
        let host = Arc::clone(self);
        thread::spawn(move || {
            host.read_claude_screen_now();
            host.broadcast_usage();
            host.usage_settled.notify_all();
        });
    }

    /// Runs the hidden `/usage` read. A failure keeps the last good reading and records
    /// why. The caller has set `claude_screen_reading`.
    fn read_claude_screen_now(&self) {
        let outcome = self
            .resolve_agent(Agent::Claude)
            .map_err(|error| problem_text(*error))
            .and_then(|claude| {
                let folder = self.trusted_claude_folder()?;
                super::claude_usage::read_usage_screen(&claude, &folder)
            });
        let mut book = lock(&self.usage);
        book.claude_screen_reading = false;
        match outcome {
            Ok(windows) => {
                book.claude_screen = Some(QuotaReading {
                    provider: Agent::Claude,
                    windows,
                    read_at: now_ms() / 1000,
                });
                book.claude_problem = None;
            }
            Err(reason) => {
                self.log
                    .line(&format!("usage read agent=claude failed reason={reason}"));
                // A trust question the owner can answer says so; anything else is
                // Claude Code not reporting.
                let shown =
                    if reason == super::claude_usage::TRUST_ASKED || reason == NO_TRUSTED_FOLDER {
                        CLAUDE_TRUST
                    } else {
                        CLAUDE_UNREPORTED
                    };
                book.claude_problem = Some(shown.to_owned());
            }
        }
        self.log.line(&format!(
            "usage read agent=claude source=usage-screen ok={}",
            book.claude_problem.is_none()
        ));
    }

    /// The most recently used Claude session folder that Claude Code records as trusted,
    /// so its trust question does not appear; the most recent existing one when that
    /// record cannot be read (fix-claude-usage-folder D1).
    pub(super) fn trusted_claude_folder(&self) -> Result<PathBuf, String> {
        let mut rows: Vec<_> = lock(&self.store)
            .list()
            .map_err(|error| format!("cannot list sessions: {error}"))?
            .into_iter()
            .filter(|row| row.agent == Agent::Claude)
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.last_activity_at));
        let folders: Vec<PathBuf> = rows
            .into_iter()
            .map(|row| PathBuf::from(row.cwd))
            .filter(|folder| folder.is_dir())
            .collect();
        if folders.is_empty() {
            return Err("no folder Claude Code was used in is known yet".to_owned());
        }
        pick_trusted(folders, adapters::claude::trusted_folders())
    }

    fn start_codex_read(self: &Arc<Self>) {
        if !self.agent_wanted(Agent::Codex) {
            return;
        }
        {
            let mut book = lock(&self.usage);
            if book.codex_reading {
                return;
            }
            book.codex_reading = true;
        }
        let host = Arc::clone(self);
        thread::spawn(move || {
            host.read_codex_now();
            host.broadcast_usage();
            host.usage_settled.notify_all();
        });
    }

    /// Reads Codex through the discovered executable. A failure keeps the last good
    /// reading and records why. The caller has set `codex_reading`.
    fn read_codex_now(&self) {
        lock(&self.usage).codex_started = Some(Instant::now());
        let (report, account) = match self.resolve_agent(Agent::Codex) {
            Ok(path) => match quota::read_codex(&path, CODEX_TIMEOUT, now_ms() / 1000) {
                (QuotaReport::Unavailable { provider, reason }, account) => {
                    self.log
                        .line(&format!("usage read agent=codex failed reason={reason}"));
                    let reason = CODEX_UNREPORTED.to_owned();
                    (QuotaReport::Unavailable { provider, reason }, account)
                }
                answered => answered,
            },
            Err(error) => (
                QuotaReport::Unavailable {
                    provider: Agent::Codex,
                    reason: problem_text(*error),
                },
                None,
            ),
        };
        let mut book = lock(&self.usage);
        book.codex_reading = false;
        book.codex_account = account;
        match report {
            QuotaReport::Available(reading) => {
                if let Err(error) = quota::save_snapshot(&self.codex_file(), &reading) {
                    self.log.line(&format!(
                        "usage snapshot not saved agent=codex error={error}"
                    ));
                }
                book.codex = Some(reading);
                book.codex_problem = None;
            }
            QuotaReport::Unavailable { reason, .. } => book.codex_problem = Some(reason),
        }
        self.log.line(&format!(
            "usage read agent=codex ok={}",
            book.codex_problem.is_none()
        ));
    }

    /// Reads Claude's account when it was never read or the usage interval passed;
    /// returns whether it changed.
    fn read_claude_account_when_due(&self) -> bool {
        if !self.agent_wanted(Agent::Claude) {
            return false;
        }
        let due = {
            let mut book = lock(&self.usage);
            let due = book
                .claude_account_read
                .is_none_or(|read| read.elapsed() >= self.usage_interval);
            if due {
                book.claude_account_read = Some(Instant::now());
            }
            due
        };
        if !due {
            return false;
        }
        let account = self
            .resolve_agent(Agent::Claude)
            .ok()
            .and_then(|path| quota::read_claude_account(&path, CLAUDE_ACCOUNT_TIMEOUT));
        let mut book = lock(&self.usage);
        let changed = book.claude_account != account;
        book.claude_account = account;
        changed
    }

    /// Background variant for subscribed `Usage` callers so `claude auth status` never blocks
    /// a live client stream.
    fn start_claude_account_read_when_due(self: &Arc<Self>) {
        if !self.agent_wanted(Agent::Claude) {
            return;
        }
        let due = {
            let mut book = lock(&self.usage);
            let due = book
                .claude_account_read
                .is_none_or(|read| read.elapsed() >= self.usage_interval);
            if due {
                book.claude_account_read = Some(Instant::now());
            }
            due
        };
        if !due {
            return;
        }
        let host = Arc::clone(self);
        thread::spawn(move || {
            let account = host
                .resolve_agent(Agent::Claude)
                .ok()
                .and_then(|path| quota::read_claude_account(&path, CLAUDE_ACCOUNT_TIMEOUT));
            let changed = {
                let mut book = lock(&host.usage);
                let changed = book.claude_account != account;
                book.claude_account = account;
                changed
            };
            if changed {
                host.broadcast_usage();
            }
        });
    }

    /// Whether the Claude snapshot changed since the last check.
    fn claude_snapshot_changed(&self) -> bool {
        let stamp = std::fs::metadata(self.claude_file())
            .ok()
            .and_then(|metadata| metadata.modified().ok());
        let mut book = lock(&self.usage);
        book.claude_checked = Some(Instant::now());
        let changed = book.claude_stamp != stamp;
        book.claude_stamp = stamp;
        changed
    }

    /// Agents turned off in the settings file are left out of usage.
    pub(super) fn agent_wanted(&self, agent: Agent) -> bool {
        lock(&self.settings)
            .current()
            .map_or(true, |settings| settings.agent_enabled(agent.id()))
    }

    fn usage_report(&self) -> Vec<AgentUsage> {
        let mut agents = Vec::new();
        for agent in Agent::ALL {
            if !self.agent_wanted(agent) {
                continue;
            }
            let usage = match agent {
                Agent::Codex => {
                    let book = lock(&self.usage);
                    let mut usage = from_reading(agent, book.codex.as_ref());
                    usage.problem.clone_from(&book.codex_problem);
                    usage.account.clone_from(&book.codex_account);
                    if usage.read_at.is_none() && usage.problem.is_none() {
                        usage.problem = Some("not read yet".to_owned());
                    }
                    usage
                }
                Agent::Claude => {
                    let report = quota::read_snapshot(&self.claude_file(), Agent::Claude);
                    let book = lock(&self.usage);
                    let mut usage = claude_usage(
                        report,
                        book.claude_screen.as_ref(),
                        book.claude_problem.as_deref(),
                    );
                    usage.account.clone_from(&book.claude_account);
                    usage
                }
                Agent::Agy => {
                    let book = lock(&self.usage);
                    let mut usage = from_reading(agent, book.agy.as_ref());
                    usage.problem.clone_from(&book.agy_problem);
                    usage.account.clone_from(&book.agy_account);
                    if usage.read_at.is_none() && usage.problem.is_none() {
                        usage.problem = Some("not read yet".to_owned());
                    }
                    usage
                }
            };
            agents.push(AgentUsage {
                check: self.failed_check(agent),
                ..usage
            });
        }
        agents
    }

    pub(super) fn broadcast_usage(&self) {
        let frame = Frame::response(&Response::UsageChanged {
            agents: self.usage_report(),
        });
        lock(&self.subscribers).retain(|subscriber| {
            !subscriber.usage || subscriber.tx.send(Outgoing::Frame(frame.clone())).is_ok()
        });
    }
}

fn from_reading(agent: Agent, reading: Option<&QuotaReading>) -> AgentUsage {
    AgentUsage {
        agent,
        windows: reading
            .map(|reading| {
                reading
                    .windows
                    .iter()
                    .map(|window| UsageWindow {
                        minutes: window.duration_mins,
                        used_percent: window.used_percent,
                        resets_at: window.resets_at,
                        model: window.model.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        read_at: reading.map(|reading| reading.read_at),
        problem: None,
        account: None,
        check: None,
    }
}

fn from_report(agent: Agent, report: QuotaReport) -> AgentUsage {
    match report {
        QuotaReport::Available(reading) => from_reading(agent, Some(&reading)),
        QuotaReport::Unavailable { reason, .. } => AgentUsage {
            problem: Some(reason),
            ..from_reading(agent, None)
        },
    }
}

/// Claude's usage from its two sources: a hosted session's status line report and the
/// hidden `/usage` read. The newer one gives the five-hour and weekly numbers, except that a
/// newer status line never lowers the `/usage` read's share of the same window; per-model
/// windows come only from `/usage`. `problem` is why the last `/usage` read failed.
fn claude_usage(
    report: QuotaReport,
    screen: Option<&QuotaReading>,
    problem: Option<&str>,
) -> AgentUsage {
    let status_line = match report {
        QuotaReport::Available(reading) => Some(reading),
        QuotaReport::Unavailable { reason, .. } => {
            if screen.is_none() {
                let mut usage = from_report(
                    Agent::Claude,
                    QuotaReport::Unavailable {
                        provider: Agent::Claude,
                        reason,
                    },
                );
                if let Some(problem) = problem {
                    usage.problem = Some(problem.to_owned());
                }
                return usage;
            }
            None
        }
    };
    let newest = match (&status_line, screen) {
        // A newer status-line report may still carry a session's older figures; a `/usage`
        // read newer than it is shown as read (fix-claude-usage-going-back D2).
        (Some(line), Some(screen)) if line.read_at > screen.read_at => QuotaReading {
            windows: line
                .windows
                .iter()
                .map(|window| quota::higher_of_same_period(window, &screen.windows))
                .collect(),
            ..line.clone()
        },
        (_, Some(screen)) => screen.clone(),
        (Some(line), None) => line.clone(),
        (None, None) => unreachable!("handled above"),
    };
    let mut reading = QuotaReading {
        windows: newest
            .windows
            .iter()
            .filter(|window| window.model.is_none())
            .cloned()
            .collect(),
        ..newest
    };
    if let Some(screen) = screen {
        reading.windows.extend(
            screen
                .windows
                .iter()
                .filter(|window| window.model.is_some())
                .cloned(),
        );
    }
    let mut usage = from_reading(Agent::Claude, Some(&reading));
    usage.problem = problem.map(str::to_owned);
    usage
}

pub(super) fn problem_text(response: Response) -> String {
    match response {
        Response::Error { message, .. } => message,
        other => format!("{other:?}"),
    }
}

/// Whether live agy statusLine windows differ meaningfully from the stored reading, or
/// enough time has passed to refresh the stored timestamp.
fn agy_windows_changed(
    existing: Option<&QuotaReading>,
    next: &[QuotaWindow],
    now_secs: u64,
) -> bool {
    let Some(existing) = existing else {
        return true;
    };
    if now_secs.saturating_sub(existing.read_at) >= 60 {
        return true;
    }
    if existing.windows.len() != next.len() {
        return true;
    }
    existing
        .windows
        .iter()
        .zip(next.iter())
        .any(|(left, right)| {
            left.model != right.model
                || left.duration_mins != right.duration_mins
                || (left.used_percent - right.used_percent).abs() >= 0.5
                || match (left.resets_at, right.resets_at) {
                    (Some(a), Some(b)) => a.abs_diff(b) > 5,
                    (None, None) => false,
                    _ => true,
                }
        })
}

/// The first of `folders` (most recent first) that `trusted` lists, comparing each folder
/// as given and resolved; the first folder when the trust record could not be read.
fn pick_trusted(folders: Vec<PathBuf>, trusted: Option<Vec<PathBuf>>) -> Result<PathBuf, String> {
    let Some(trusted) = trusted else {
        return folders
            .into_iter()
            .next()
            .ok_or_else(|| NO_TRUSTED_FOLDER.to_owned());
    };
    folders
        .into_iter()
        .find(|folder| {
            trusted.contains(folder)
                || std::fs::canonicalize(folder).is_ok_and(|real| trusted.contains(&real))
        })
        .ok_or_else(|| NO_TRUSTED_FOLDER.to_owned())
}

fn subscribed_usage_due(
    login_path_settled: bool,
    wanted: bool,
    reading: bool,
    started: Option<Instant>,
    interval: Duration,
) -> bool {
    login_path_settled
        && wanted
        && !reading
        && started.is_none_or(|started| started.elapsed() >= interval)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_signals::quota::QuotaWindow;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_read_skips_folders_claude_does_not_trust() {
        let recent_first = paths(&["/Users/me", "/Users/me/api", "/Users/me/web"]);
        let trusted = Some(paths(&["/Users/me/web", "/Users/me/api"]));
        assert_eq!(
            pick_trusted(recent_first.clone(), trusted),
            Ok(PathBuf::from("/Users/me/api")),
            "the home folder is skipped, the most recent trusted one wins"
        );
        assert_eq!(
            pick_trusted(recent_first.clone(), Some(paths(&["/elsewhere"]))),
            Err(NO_TRUSTED_FOLDER.to_owned())
        );
        assert_eq!(
            pick_trusted(recent_first, None),
            Ok(PathBuf::from("/Users/me")),
            "an unreadable record keeps the old choice"
        );
    }

    #[test]
    fn a_folder_matches_its_resolved_path() {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let link = std::env::temp_dir().join(format!("hq-trust-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let picked = pick_trusted(vec![link.clone()], Some(vec![dir]));
        std::fs::remove_file(&link).unwrap();
        assert_eq!(picked, Ok(link));
    }

    const WEEK: u64 = 7 * 24 * 60;
    const SATURDAY: u64 = 1_800_000_000;

    fn week(used_percent: f64, resets_at: u64) -> QuotaWindow {
        QuotaWindow {
            duration_mins: Some(WEEK),
            used_percent,
            resets_at: Some(resets_at),
            model: None,
        }
    }

    fn claude(windows: Vec<QuotaWindow>, read_at: u64) -> QuotaReading {
        QuotaReading {
            provider: Agent::Claude,
            windows,
            read_at,
        }
    }

    /// The week's share shown for a status-line reading and a `/usage` read.
    fn shown_week(line: QuotaReading, screen: QuotaReading) -> f64 {
        let usage = claude_usage(QuotaReport::Available(line), Some(&screen), None);
        usage
            .windows
            .iter()
            .find(|window| window.model.is_none())
            .map(|window| window.used_percent)
            .unwrap()
    }

    #[test]
    fn a_newer_status_line_never_lowers_the_week() {
        let screen = claude(vec![week(59.0, SATURDAY - 40)], 100);
        assert_eq!(
            shown_week(claude(vec![week(58.0, SATURDAY)], 200), screen.clone()),
            59.0,
            "an idle session redraws with its older 58%"
        );
        assert_eq!(
            shown_week(claude(vec![week(60.0, SATURDAY)], 200), screen.clone()),
            60.0
        );
        let next_week = SATURDAY + WEEK * 60;
        assert_eq!(
            shown_week(claude(vec![week(2.0, next_week)], 200), screen),
            2.0,
            "a new week starts low"
        );
    }

    #[test]
    fn a_newer_usage_read_is_shown_as_read() {
        let line = claude(vec![week(59.0, SATURDAY)], 100);
        let screen = claude(vec![week(57.0, SATURDAY - 40)], 200);
        assert_eq!(shown_week(line, screen), 57.0, "Refresh reads 57%");
    }

    #[test]
    fn subscribed_usage_waits_for_login_path_to_settle() {
        let interval = Duration::from_secs(60);
        assert!(
            !subscribed_usage_due(false, true, false, None, interval),
            "must not spawn agent before login-shell PATH settles"
        );
        assert!(subscribed_usage_due(true, true, false, None, interval));
        assert!(!subscribed_usage_due(true, true, true, None, interval));
        assert!(!subscribed_usage_due(
            true,
            true,
            false,
            Some(Instant::now()),
            interval
        ));
    }
}
