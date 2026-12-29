//! Provider usage windows from documented local sources.
//!
//! - Codex: `account/rateLimits/read` on a short-lived `codex app-server`.
//! - Claude Code: `rate_limits` in the status line input of a session Headquarter
//!   launched, saved as a snapshot.
//! - agy: its dedicated `agy usage --json` subcommand (agy 1.5.22+, falling back to
//!   `agy -p /usage --output-format json` on older agy), plus live `quota` pushes from
//!   hosted sessions' `statusLine` telemetry. agy keeps a 5-hour and a weekly window per
//!   pool of models; each pool's windows carry the pool's name, as Claude's per-model
//!   windows do.
//!
//! What the limits belong to (a subscription and its plan, an API key, a cloud
//! provider) comes from `account/read` for Codex, `claude auth status --json` for
//! Claude, and `plan_tier` in agy's statusLine. Only the account's kind and plan are
//! kept: the answers also carry the owner's email and organization, which are dropped
//! unread.
//!
//! No source reads, copies, or sends provider credentials.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::event::Agent;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub duration_mins: Option<u64>,
    pub used_percent: f64,
    /// Unix seconds.
    pub resets_at: Option<u64>,
    /// The model a per-model window counts ("Fable"); `None` for all models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl QuotaWindow {
    /// A window is stale when it has reset since the reading was taken.
    pub fn is_stale(&self, read_at_secs: u64, now_secs: u64) -> bool {
        self.resets_at
            .is_some_and(|reset| reset <= now_secs && read_at_secs < reset)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaReading {
    pub provider: Agent,
    pub windows: Vec<QuotaWindow>,
    /// Unix seconds.
    pub read_at: u64,
}

/// How the owner is signed in to an agent's provider, which decides what usage limits
/// apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Account {
    /// A subscription, with its plan as the provider names it ("max", "plus").
    Subscription {
        plan: Option<String>,
    },
    ApiKey,
    /// A cloud provider's API ("bedrock", "vertex").
    Cloud {
        provider: String,
    },
}

/// The account from Codex's `account/read` result: `{"account": {"type": "chatgpt",
/// "planType": "plus", ...}}` or `{"type": "apiKey"}`; `None` when signed out.
pub fn parse_codex_account(result: &Value) -> Option<Account> {
    let account = result.get("account")?;
    match account.get("type")?.as_str()? {
        "chatgpt" => Some(Account::Subscription {
            plan: account
                .get("planType")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }),
        "apiKey" => Some(Account::ApiKey),
        _ => None,
    }
}

/// The account from `claude auth status --json` (fields seen in claude 2.1.304:
/// `loggedIn`, `authMethod`, `apiProvider`, `subscriptionType`); `None` when signed
/// out or the method is unknown.
pub fn parse_claude_auth_status(status: &Value) -> Option<Account> {
    if status.get("loggedIn").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    if let Some(provider) = status.get("apiProvider").and_then(Value::as_str)
        && provider != "firstParty"
    {
        return Some(Account::Cloud {
            provider: provider.to_owned(),
        });
    }
    match status.get("authMethod")?.as_str()? {
        "claude.ai" => Some(Account::Subscription {
            plan: status
                .get("subscriptionType")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }),
        "oauth_token" => Some(Account::Subscription { plan: None }),
        "api_key" => Some(Account::ApiKey),
        _ => None,
    }
}

/// Runs `executable auth status --json`; `None` when it fails, is slow, or reports
/// no known account.
pub fn read_claude_account(executable: &Path, timeout: Duration) -> Option<Account> {
    let mut command = Command::new(executable);
    command
        .args(["auth", "status", "--json"])
        .env("PATH", hq_discovery::shell::agent_path(executable))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for marker in crate::adapters::PARENT_SESSION_MARKERS {
        command.env_remove(marker);
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut BufReader::new(stdout), &mut text);
        let _ = done_tx.send(text);
    });
    let text = done_rx.recv_timeout(timeout).ok();
    let _ = child.kill();
    let _ = child.wait();
    parse_claude_auth_status(&serde_json::from_str(&text?).ok()?)
}

#[derive(Debug, Clone, PartialEq)]
pub enum QuotaReport {
    Available(QuotaReading),
    Unavailable { provider: Agent, reason: String },
}

const FIVE_HOURS_MINS: u64 = 5 * 60;
const WEEK_MINS: u64 = 7 * 24 * 60;

/// Human label for a window length: `5h`, `week`, `2d`, or minutes.
pub fn window_label(duration_mins: Option<u64>) -> String {
    match duration_mins {
        Some(WEEK_MINS) => "week".to_owned(),
        Some(mins) if mins > 0 && mins % (24 * 60) == 0 => format!("{}d", mins / (24 * 60)),
        Some(mins) if mins > 0 && mins % 60 == 0 => format!("{}h", mins / 60),
        Some(mins) => format!("{mins}m"),
        None => "window".to_owned(),
    }
}

/// Windows from an `account/rateLimits/read` result, labelled by their own length.
pub fn parse_codex_rate_limits(result: &Value) -> Result<Vec<QuotaWindow>, String> {
    let limits = result
        .get("rateLimits")
        .ok_or("response has no rateLimits")?;
    let windows: Vec<QuotaWindow> = ["primary", "secondary"]
        .iter()
        .filter_map(|slot| limits.get(*slot).filter(|window| !window.is_null()))
        .filter_map(|window| {
            Some(QuotaWindow {
                duration_mins: window.get("windowDurationMins").and_then(Value::as_u64),
                used_percent: window.get("usedPercent")?.as_f64()?,
                resets_at: window.get("resetsAt").and_then(Value::as_u64),
                model: None,
            })
        })
        .collect();
    if windows.is_empty() {
        return Err("response has no usage windows".to_owned());
    }
    Ok(windows)
}

/// Reads Codex usage and account by starting `executable app-server`; the executable
/// is the one discovery found, since a host started from a desktop launcher lacks the
/// shell's `PATH`.
pub fn read_codex(
    executable: &Path,
    timeout: Duration,
    now_secs: u64,
) -> (QuotaReport, Option<Account>) {
    let unavailable = |reason| QuotaReport::Unavailable {
        provider: Agent::Codex,
        reason,
    };
    match query_codex(executable, timeout) {
        Ok(answers) => {
            let account = answers.account.as_ref().and_then(parse_codex_account);
            let report = match answers
                .rate_limits
                .and_then(|result| parse_codex_rate_limits(&result))
            {
                Ok(windows) => QuotaReport::Available(QuotaReading {
                    provider: Agent::Codex,
                    windows,
                    read_at: now_secs,
                }),
                Err(reason) => unavailable(reason),
            };
            (report, account)
        }
        Err(reason) => (unavailable(reason), None),
    }
}

struct CodexAnswers {
    rate_limits: Result<Value, String>,
    /// `account/read`'s result, when it answered in time.
    account: Option<Value>,
}

const RATE_LIMITS_ID: u64 = 2;
const ACCOUNT_ID: u64 = 3;

fn query_codex(executable: &Path, timeout: Duration) -> Result<CodexAnswers, String> {
    let mut command = Command::new(executable);
    command
        .arg("app-server")
        .env("PATH", hq_discovery::shell::agent_path(executable))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for marker in crate::adapters::PARENT_SESSION_MARKERS {
        command.env_remove(marker);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start `codex app-server`: {error}"))?;
    let result = exchange_codex(&mut child, timeout);
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn exchange_codex(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<CodexAnswers, String> {
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (lines_tx, lines_rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });

    let messages = [
        json!({"id": 1, "method": "initialize",
               "params": {"clientInfo": {"name": "hq-probe", "version": env!("CARGO_PKG_VERSION")}}}),
        json!({"method": "initialized"}),
        json!({"id": RATE_LIMITS_ID, "method": "account/rateLimits/read",
               "params": {"excludeResetCreditDetails": true}}),
        json!({"id": ACCOUNT_ID, "method": "account/read", "params": {}}),
    ];
    for message in messages {
        writeln!(stdin, "{message}").map_err(|error| format!("app-server write: {error}"))?;
    }
    stdin
        .flush()
        .map_err(|error| format!("app-server write: {error}"))?;

    let deadline = Instant::now() + timeout;
    let mut rate_limits = None;
    let mut account = None;
    while rate_limits.is_none() || account.is_none() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Ok(line) = lines_rx.recv_timeout(remaining) else {
            break;
        };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match message.get("id").and_then(Value::as_u64) {
            Some(RATE_LIMITS_ID) => rate_limits = Some(answer(&message, "account/rateLimits/read")),
            // A failed account read only leaves the account unknown.
            Some(ACCOUNT_ID) => account = Some(answer(&message, "account/read").ok()),
            _ => {}
        }
    }
    Ok(CodexAnswers {
        rate_limits: rate_limits
            .unwrap_or_else(|| Err("codex app-server did not answer in time".to_owned())),
        account: account.flatten(),
    })
}

/// A JSON-RPC answer's result, or its error as text.
fn answer(message: &Value, method: &str) -> Result<Value, String> {
    if let Some(error) = message.get("error") {
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(format!("{method} failed: {text}"));
    }
    message
        .get("result")
        .cloned()
        .ok_or_else(|| format!("{method} returned no result"))
}

/// The windows an agent always has, in minutes, for agents that leave a window out of
/// a report: Claude Code drops its week from its status line input once it resets, until
/// it is used again. Its five-hour window is not standing: 2.1.316 reports none at all
/// (fix-claude-usage-week-only D2).
pub fn standing_windows(agent: Agent) -> &'static [u64] {
    match agent {
        Agent::Claude => &[WEEK_MINS],
        Agent::Codex | Agent::Agy => &[],
    }
}

/// Windows from Claude Code status line input (`rate_limits.five_hour` and
/// `rate_limits.seven_day`). `None` when the input carries no limits.
pub fn parse_claude_status_line(input: &Value) -> Option<Vec<QuotaWindow>> {
    let limits = input.get("rate_limits")?;
    let windows: Vec<QuotaWindow> = [("five_hour", FIVE_HOURS_MINS), ("seven_day", WEEK_MINS)]
        .iter()
        .filter_map(|(key, mins)| {
            let window = limits.get(*key)?;
            Some(QuotaWindow {
                duration_mins: Some(*mins),
                used_percent: window.get("used_percentage")?.as_f64()?,
                resets_at: window.get("resets_at").and_then(Value::as_u64),
                model: None,
            })
        })
        .collect();
    (!windows.is_empty()).then_some(windows)
}

/// Replaces the snapshot atomically so readers never see a partial file.
pub fn save_snapshot(path: &Path, reading: &QuotaReading) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&partial, serde_json::to_vec(reading)?)?;
    std::fs::rename(&partial, path)
}

/// Resets this close together belong to one period: the `/usage` screen gives minutes and
/// the status line seconds, and a window's next period resets at least five hours later.
const SAME_PERIOD_SECS: u64 = 60 * 60;

/// Whether two windows count the same period: the same length and model, resetting together.
/// A window without a reset time matches none.
pub fn same_period(a: &QuotaWindow, b: &QuotaWindow) -> bool {
    let resets_together = match (a.resets_at, b.resets_at) {
        (Some(first), Some(second)) => first.abs_diff(second) < SAME_PERIOD_SECS,
        _ => false,
    };
    a.duration_mins == b.duration_mins && a.model == b.model && resets_together
}

/// Whether `report` holds older figures than `kept`: one of its windows counts less than
/// `kept`'s window of the same period. A share only grows until its window resets, so a
/// lower one comes from an older response (fix-claude-usage-going-back D1).
pub fn is_behind(report: &[QuotaWindow], kept: &[QuotaWindow]) -> bool {
    report.iter().any(|window| {
        kept.iter()
            .any(|other| same_period(window, other) && window.used_percent < other.used_percent)
    })
}

/// `window`, or the window of the same period in `others` when that one counts more
/// (fix-claude-usage-going-back D2).
pub fn higher_of_same_period(window: &QuotaWindow, others: &[QuotaWindow]) -> QuotaWindow {
    others
        .iter()
        .find(|other| same_period(window, other) && other.used_percent > window.used_percent)
        .unwrap_or(window)
        .clone()
}

/// Saves a status-line reading unless the saved one holds newer figures: Claude Code also
/// runs the status line with a session's older limits (on resume, a mode change or prompt
/// cache expiry). Returns whether it was saved.
pub fn save_status_line_reading(path: &Path, reading: &QuotaReading) -> std::io::Result<bool> {
    if let QuotaReport::Available(saved) = read_snapshot(path, reading.provider)
        && is_behind(&reading.windows, &saved.windows)
    {
        return Ok(false);
    }
    save_snapshot(path, reading)?;
    Ok(true)
}

pub fn read_snapshot(path: &Path, provider: Agent) -> QuotaReport {
    let unavailable = |reason: &str| QuotaReport::Unavailable {
        provider,
        reason: reason.to_owned(),
    };
    let Ok(bytes) = std::fs::read(path) else {
        return unavailable("no session launched by Headquarter has reported limits yet");
    };
    match serde_json::from_slice::<QuotaReading>(&bytes) {
        Ok(reading) if reading.provider == provider => QuotaReport::Available(reading),
        Ok(_) => unavailable("snapshot belongs to another provider"),
        Err(_) => unavailable("snapshot is unreadable"),
    }
}

/// Copies a snapshot from an old location when the current one is missing.
pub fn migrate_snapshot(old: &Path, current: &Path) -> std::io::Result<bool> {
    if current.exists() || !old.exists() {
        return Ok(false);
    }
    if let Some(dir) = current.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::copy(old, current)?;
    Ok(true)
}

/// The plain line for an agent whose usage Headquarter cannot read at all, the same
/// for every agent: "Agy usage not available", without how the agent keeps it (owner,
/// 2026-10-23).
pub fn not_available_text(agent: Agent) -> String {
    let id = agent.id();
    let mut name = id[..1].to_uppercase();
    name.push_str(&id[1..]);
    format!("{name} usage not available")
}

/// Why agy gave no usage, so the owner is told what to do and an agent's update is not
/// blamed for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyFailureCause {
    /// Google refuses the account until the owner acts: signed out, or it wants the
    /// account verified.
    Account,
    /// agy could not reach its service.
    Connection,
    /// Anything else, including an answer Headquarter cannot read.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyFailure {
    pub cause: AgyFailureCause,
    /// For the host log only.
    pub reason: String,
}

impl AgyFailure {
    fn other(reason: String) -> Self {
        AgyFailure {
            cause: AgyFailureCause::Other,
            reason,
        }
    }

    /// The failure agy describes in `errors`, its standard error, which it writes instead
    /// of an answer.
    fn described(errors: &str) -> Self {
        let Some(line) = errors
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("Error:"))
            .or_else(|| errors.lines().map(str::trim).find(|line| !line.is_empty()))
        else {
            return Self::other("agy's /usage answer had no usage windows".to_owned());
        };
        AgyFailure {
            cause: agy_failure_cause(errors),
            reason: format!("agy: {}", loggable(line)),
        }
    }
}

fn agy_failure_cause(errors: &str) -> AgyFailureCause {
    const CONNECTION: [&str; 7] = [
        "dial tcp",
        "no such host",
        "connection refused",
        "network is unreachable",
        "deadline exceeded",
        "i/o timeout",
        "handshake timeout",
    ];
    const ACCOUNT: [&str; 7] = [
        "permission_denied",
        "unauthenticated",
        "verify your account",
        "not eligible",
        "not logged in",
        "not signed in",
        "sign in",
    ];
    let errors = errors.to_ascii_lowercase();
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| errors.contains(phrase));
    // Offline, renewing the sign-in fails too: the connection is what to fix.
    if says(&CONNECTION) {
        AgyFailureCause::Connection
    } else if says(&ACCOUNT) {
        AgyFailureCause::Account
    } else {
        AgyFailureCause::Other
    }
}

/// `line` for the host log: links and addresses can identify the account, so they are left
/// out, and it is kept short.
fn loggable(line: &str) -> String {
    line.split_whitespace()
        .map(|word| {
            if word.contains("://") {
                "<link>"
            } else if word.contains('@') {
                "<address>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect()
}

/// Runs agy's usage command in `folder` and reads its windows. Prefers the faster
/// `agy usage --json` subcommand (agy 1.5.22+) and falls back to the older
/// `agy -p /usage --output-format json` within the remaining time, unless agy already said
/// its account or connection is the trouble, which the other command would only repeat.
pub fn read_agy(
    executable: &Path,
    folder: &Path,
    timeout: Duration,
    now: u64,
) -> Result<QuotaReading, AgyFailure> {
    let deadline = Instant::now() + timeout;
    let mut failure = None;
    for args in [
        ["usage", "--json"].as_slice(),
        ["-p", "/usage", "--output-format", "json"].as_slice(),
    ] {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(AgyFailure::other(format!(
                "agy did not answer within {}s",
                timeout.as_secs()
            )));
        }
        let answer = run_agy_usage_command(executable, args, folder, remaining)
            .map_err(AgyFailure::other)?;
        let windows = serde_json::from_str::<Value>(&answer.output)
            .ok()
            .and_then(|answer| parse_agy_usage(&answer));
        if let Some(windows) = windows {
            return Ok(QuotaReading {
                provider: Agent::Agy,
                windows,
                read_at: now,
            });
        }
        let described = AgyFailure::described(&answer.errors);
        if described.cause != AgyFailureCause::Other {
            return Err(described);
        }
        failure = Some(described);
    }
    Err(failure.unwrap_or_else(|| AgyFailure::described("")))
}

struct AgyAnswer {
    output: String,
    errors: String,
}

/// How long agy's errors may take to arrive once its output has ended.
const AGY_ERRORS_WAIT: Duration = Duration::from_secs(1);

fn run_agy_usage_command(
    executable: &Path,
    args: &[&str],
    folder: &Path,
    timeout: Duration,
) -> Result<AgyAnswer, String> {
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(folder)
        .env("PATH", hq_discovery::shell::agent_path(executable))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for marker in crate::adapters::PARENT_SESSION_MARKERS {
        command.env_remove(marker);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start agy: {error}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("agy's output is not readable".to_owned());
    };
    let output = read_in_background(stdout);
    let errors = read_in_background(stderr);
    let output = output.recv_timeout(timeout);
    let errors = match &output {
        Ok(_) => errors.recv_timeout(AGY_ERRORS_WAIT).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let _ = child.kill();
    let _ = child.wait();
    let output = output.map_err(|_| format!("agy did not answer within {}s", timeout.as_secs()))?;
    Ok(AgyAnswer { output, errors })
}

/// Reads `source` to its end on a thread of its own and sends the text.
fn read_in_background(mut source: impl std::io::Read + Send + 'static) -> mpsc::Receiver<String> {
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = source.read_to_end(&mut bytes);
        let _ = done_tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    done_rx
}

/// The windows in agy's `/usage` answer: `command.data.groups[].buckets[]`, each with a
/// `window` ("5h", "weekly"), the `remaining_fraction`, and a `reset_time` (RFC 3339).
/// Windows of unknown length are left out; `None` when none is usable.
pub fn parse_agy_usage(answer: &Value) -> Option<Vec<QuotaWindow>> {
    if answer.get("status").and_then(Value::as_str) != Some("SUCCESS") {
        return None;
    }
    let groups = answer.pointer("/command/data/groups")?.as_array()?;
    let mut windows = Vec::new();
    for group in groups {
        let pool = group
            .get("name")
            .and_then(Value::as_str)
            .map(pool_name)
            .filter(|name| !name.is_empty());
        for bucket in group
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let minutes = match bucket.get("window").and_then(Value::as_str) {
                Some("5h") => FIVE_HOURS_MINS,
                Some("weekly") => WEEK_MINS,
                _ => continue,
            };
            let Some(remaining) = bucket
                .get("remaining_fraction")
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
            else {
                continue;
            };
            let resets_at = parse_agy_reset_time(bucket.get("reset_time"));
            windows.push(QuotaWindow {
                duration_mins: Some(minutes),
                used_percent: ((1.0 - remaining) * 100.0).clamp(0.0, 100.0),
                resets_at,
                model: pool.clone(),
            });
        }
    }
    (!windows.is_empty()).then_some(windows)
}

/// Parses agy 1.5's statusLine `quota` map (`{ "<pool>-5h": { remaining_fraction, reset_time, ... } }`).
/// Disabled or unrecognised buckets are skipped; unused buckets with epoch-0 reset times
/// (`1970-01-01T00:00:00Z`) keep `resets_at: None`.
pub fn parse_agy_status_line_quota(value: &Value) -> Option<Vec<QuotaWindow>> {
    let quota = value.get("quota")?.as_object()?;
    let mut windows = Vec::new();
    for (bucket_id, bucket) in quota {
        if bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some((pool, minutes)) = agy_bucket_pool_and_window(bucket_id, bucket) else {
            continue;
        };
        let Some(remaining) = bucket
            .get("remaining_fraction")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
        else {
            continue;
        };
        windows.push(QuotaWindow {
            duration_mins: Some(minutes),
            used_percent: ((1.0 - remaining) * 100.0).clamp(0.0, 100.0),
            resets_at: parse_agy_reset_time(bucket.get("reset_time")),
            model: Some(pool),
        });
    }
    if windows.is_empty() {
        return None;
    }
    // Keep deterministic pool and duration order matching `agy usage --json`.
    windows.sort_by(|left, right| {
        agy_pool_order(left.model.as_deref())
            .cmp(&agy_pool_order(right.model.as_deref()))
            .then_with(|| left.model.cmp(&right.model))
            .then_with(|| right.duration_mins.cmp(&left.duration_mins))
    });
    Some(windows)
}

fn parse_agy_reset_time(value: Option<&Value>) -> Option<u64> {
    value
        .and_then(Value::as_str)
        .and_then(|at| at.parse::<jiff::Timestamp>().ok())
        .and_then(|at| u64::try_from(at.as_second()).ok())
        .filter(|secs| *secs > 0)
}

fn agy_bucket_pool_and_window(bucket_id: &str, bucket: &Value) -> Option<(String, u64)> {
    let (prefix, minutes) = if let Some(prefix) = bucket_id.strip_suffix("-5h") {
        (prefix, FIVE_HOURS_MINS)
    } else if let Some(prefix) = bucket_id.strip_suffix("-weekly") {
        (prefix, WEEK_MINS)
    } else {
        let minutes = match bucket.get("window").and_then(Value::as_str) {
            Some("5h") => FIVE_HOURS_MINS,
            Some("weekly") => WEEK_MINS,
            _ => return None,
        };
        (bucket_id, minutes)
    };
    let pool = match prefix {
        "gemini" => "Gemini".to_owned(),
        "3p" => "Claude and GPT".to_owned(),
        other => {
            let formatted: String = other
                .split('-')
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => {
                            let mut word = first.to_uppercase().to_string();
                            word.push_str(chars.as_str());
                            word
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            if formatted.is_empty() {
                return None;
            }
            formatted
        }
    };
    Some((pool, minutes))
}

fn agy_pool_order(pool: Option<&str>) -> u8 {
    match pool {
        Some("Gemini") => 0,
        Some("Claude and GPT") => 1,
        _ => 2,
    }
}

/// "Gemini Models" → "Gemini", "Claude and GPT models" → "Claude and GPT".
fn pool_name(name: &str) -> String {
    let trimmed = name.trim();
    const SUFFIX: &str = " models";
    if trimmed.len() >= SUFFIX.len()
        && trimmed.is_char_boundary(trimmed.len() - SUFFIX.len())
        && trimmed[trimmed.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX)
    {
        trimmed[..trimmed.len() - SUFFIX.len()].to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_windows_are_labelled_by_duration() {
        let result = json!({"rateLimits": {
            "primary": {"usedPercent": 1, "windowDurationMins": 300, "resetsAt": 1792477739},
            "secondary": {"usedPercent": 20, "windowDurationMins": 10080, "resetsAt": 1792983466},
            "planType": "pro"
        }});
        let windows = parse_codex_rate_limits(&result).unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(window_label(windows[0].duration_mins), "5h");
        assert_eq!(window_label(windows[1].duration_mins), "week");
        assert_eq!(window_label(Some(2 * 24 * 60)), "2d");
        assert_eq!(windows[1].used_percent, 20.0);
    }

    #[test]
    fn accounts_keep_only_their_kind_and_plan() {
        let codex = |account: Value| parse_codex_account(&json!({ "account": account }));
        assert_eq!(
            codex(json!({"type": "chatgpt", "email": "a@b.c", "planType": "pro"})),
            Some(Account::Subscription {
                plan: Some("pro".into())
            })
        );
        assert_eq!(codex(json!({"type": "apiKey"})), Some(Account::ApiKey));
        assert_eq!(codex(Value::Null), None);
        assert_eq!(codex(json!({"type": "somethingNew"})), None);

        let claude = |status: Value| parse_claude_auth_status(&status);
        assert_eq!(
            claude(
                json!({"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
                          "email": "a@b.c", "subscriptionType": "max"})
            ),
            Some(Account::Subscription {
                plan: Some("max".into())
            })
        );
        assert_eq!(
            claude(json!({"loggedIn": true, "authMethod": "api_key", "apiProvider": "firstParty"})),
            Some(Account::ApiKey)
        );
        assert_eq!(
            claude(json!({"loggedIn": true, "authMethod": "none", "apiProvider": "bedrock"})),
            Some(Account::Cloud {
                provider: "bedrock".into()
            })
        );
        assert_eq!(
            claude(json!({"loggedIn": false, "authMethod": "claude.ai"})),
            None
        );
        let kept = serde_json::to_string(&Account::Subscription {
            plan: Some("max".into()),
        })
        .unwrap();
        assert_eq!(kept, r#"{"kind":"subscription","plan":"max"}"#);
    }

    #[test]
    fn claude_account_is_read_through_the_given_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("claude-auth");
        let stub = dir.join("claude");
        std::fs::write(
            &stub,
            "#!/bin/sh\n[ \"$1 $2 $3\" = 'auth status --json' ] || exit 3\necho '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"apiProvider\":\"firstParty\",\"subscriptionType\":\"pro\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            read_claude_account(&stub, Duration::from_secs(5)),
            Some(Account::Subscription {
                plan: Some("pro".into())
            })
        );
        assert_eq!(
            read_claude_account(&dir.join("missing"), Duration::from_secs(1)),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_without_windows_is_an_error() {
        assert!(parse_codex_rate_limits(&json!({})).is_err());
        assert!(parse_codex_rate_limits(&json!({"rateLimits": {"primary": null}})).is_err());
    }

    #[test]
    fn claude_status_line_limits() {
        let input = json!({"session_id": "s", "rate_limits": {
            "five_hour": {"used_percentage": 83.5, "resets_at": 1000},
            "seven_day": {"used_percentage": 64, "resets_at": 2000}
        }});
        let windows = parse_claude_status_line(&input).unwrap();
        assert_eq!(windows[0].duration_mins, Some(300));
        assert_eq!(windows[0].used_percent, 83.5);
        assert_eq!(windows[1].resets_at, Some(2000));
        assert_eq!(parse_claude_status_line(&json!({"session_id": "s"})), None);
    }

    #[test]
    fn staleness() {
        let window = QuotaWindow {
            duration_mins: Some(300),
            used_percent: 50.0,
            resets_at: Some(1000),
            model: None,
        };
        assert!(!window.is_stale(900, 999));
        assert!(window.is_stale(900, 1000));
        assert!(!window.is_stale(1000, 1500));
    }

    #[test]
    fn snapshot_round_trip_and_missing() {
        let path = std::env::temp_dir().join(format!("hq-quota-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(matches!(
            read_snapshot(&path, Agent::Claude),
            QuotaReport::Unavailable { .. }
        ));
        let reading = QuotaReading {
            provider: Agent::Claude,
            windows: vec![],
            read_at: 5,
        };
        save_snapshot(&path, &reading).unwrap();
        assert_eq!(
            read_snapshot(&path, Agent::Claude),
            QuotaReport::Available(reading)
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_agent_without_a_usage_source_gets_one_plain_line() {
        assert_eq!(not_available_text(Agent::Agy), "Agy usage not available");
        assert_eq!(
            not_available_text(Agent::Codex),
            "Codex usage not available"
        );
    }

    /// The shape agy 1.4.4 printed on 2026-10-23 (research/evidence/agy-usage).
    fn agy_answer() -> Value {
        json!({
            "conversation_id": "",
            "status": "SUCCESS",
            "num_turns": 0,
            "command": {
                "name": "usage",
                "data": {
                    "description": "Quota",
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.89, "reset_time": "2026-10-24T04:44:50Z"},
                                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "2026-10-23T06:14:15Z"}
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {"id": "3p-5h", "window": "5h", "remaining_fraction": 0.25, "reset_time": "2026-10-23T06:14:15Z"},
                                {"id": "3p-daily", "window": "daily", "remaining_fraction": 0.5}
                            ]
                        },
                        {
                            "name": "Gemini 4 Argon",
                            "buckets": [
                                {"id": "gemini-argon-wtu-weekly", "window": "weekly", "remaining_fraction": 1.0, "reset_time": "2026-10-30T01:14:15Z"}
                            ]
                        }
                    ]
                }
            }
        })
    }

    #[test]
    fn agy_usage_gives_each_pool_its_windows() {
        let windows = parse_agy_usage(&agy_answer()).unwrap();
        let shown: Vec<(Option<u64>, i64, Option<&str>)> = windows
            .iter()
            .map(|window| {
                (
                    window.duration_mins,
                    window.used_percent.round() as i64,
                    window.model.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                (Some(WEEK_MINS), 11, Some("Gemini")),
                (Some(FIVE_HOURS_MINS), 0, Some("Gemini")),
                (Some(FIVE_HOURS_MINS), 75, Some("Claude and GPT")),
                (Some(WEEK_MINS), 0, Some("Gemini 4 Argon")),
            ],
            "a window of unknown length is left out"
        );
        assert_eq!(windows[0].resets_at, Some(1_792_817_090));
    }

    #[test]
    fn a_failed_or_empty_agy_answer_has_no_usage() {
        let mut failed = agy_answer();
        failed["status"] = json!("ERROR");
        assert_eq!(parse_agy_usage(&failed), None);
        assert_eq!(
            parse_agy_usage(&json!({"status": "SUCCESS", "command": {"data": {"groups": []}}})),
            None
        );
    }

    #[test]
    fn agy_status_line_quota_maps_pools_and_drops_epoch_zero() {
        let payload = json!({
            "quota": {
                "3p-5h": {"remaining_fraction": 1.0, "reset_in_seconds": 0, "reset_time": "1970-01-01T00:00:00Z"},
                "3p-weekly": {"remaining_fraction": 0.75, "reset_in_seconds": 1000, "reset_time": "2026-12-13T00:45:36Z"},
                "gemini-5h": {"remaining_fraction": 0.84, "reset_in_seconds": 396, "reset_time": "2026-12-08T10:10:13Z"},
                "gemini-weekly": {"remaining_fraction": 0.77, "reset_in_seconds": 398519, "reset_time": "2026-12-13T00:45:36Z"},
                "disabled-5h": {"remaining_fraction": 0.1, "disabled": true}
            }
        });
        let windows = parse_agy_status_line_quota(&payload).unwrap();
        let summary: Vec<(Option<&str>, Option<u64>, i64, bool)> = windows
            .iter()
            .map(|window| {
                (
                    window.model.as_deref(),
                    window.duration_mins,
                    window.used_percent.round() as i64,
                    window.resets_at.is_some(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (Some("Gemini"), Some(WEEK_MINS), 23, true),
                (Some("Gemini"), Some(FIVE_HOURS_MINS), 16, true),
                (Some("Claude and GPT"), Some(WEEK_MINS), 25, true),
                (Some("Claude and GPT"), Some(FIVE_HOURS_MINS), 0, false),
            ]
        );
    }

    #[test]
    fn read_agy_prefers_usage_subcommand_and_falls_back_to_headless() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("agy-usage-fallback");
        let answer = agy_answer().to_string();

        // New agy: answers `usage --json` directly.
        let fast = dir.join("agy-fast");
        std::fs::write(
            &fast,
            format!("#!/bin/sh\n[ \"$1 $2\" = 'usage --json' ] || exit 2\necho '{answer}'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&fast, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_agy(&fast, &dir, Duration::from_secs(5), 100).is_ok());

        // Older agy: rejects `usage --json`, answers `-p /usage --output-format json`.
        let legacy = dir.join("agy-legacy");
        std::fs::write(
            &legacy,
            format!(
                "#!/bin/sh\nif [ \"$1 $2 $3 $4\" = '-p /usage --output-format json' ]; then\n  echo '{answer}'\nelse\n  exit 2\nfi\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&legacy, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_agy(&legacy, &dir, Duration::from_secs(5), 100).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What agy 1.6.4 wrote without a connection on 2026-12-29, and the words its log had on
    /// 2026-12-25 when Google wanted the account verified.
    #[test]
    fn an_agy_refusal_says_why_and_is_not_asked_twice() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("agy-refusal");
        let agy = dir.join("agy");
        let failure = |script: &str| {
            let _ = std::fs::remove_file(dir.join("runs"));
            std::fs::write(&agy, format!("#!/bin/sh\necho run >> runs\n{script}\n")).unwrap();
            std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
            let failure = read_agy(&agy, &dir, Duration::from_secs(5), 100).unwrap_err();
            let runs = std::fs::read_to_string(dir.join("runs")).unwrap();
            (failure.cause, failure.reason, runs.lines().count())
        };

        let (cause, reason, runs) = failure(
            r#"echo 'Error: retrieving quota summary: Post "https://daily.example/v1:load?user=me": dial tcp: lookup daily.example: no such host' >&2; exit 1"#,
        );
        assert_eq!((cause, runs), (AgyFailureCause::Connection, 1));
        assert!(reason.contains("no such host"), "{reason}");
        assert!(!reason.contains("daily.example/v1"), "no links: {reason}");

        let (cause, reason, runs) = failure(
            "echo 'Error: PERMISSION_DENIED (code 403): Verify your account to continue. me@example.com' >&2; exit 1",
        );
        assert_eq!((cause, runs), (AgyFailureCause::Account, 1));
        assert!(reason.contains("Verify your account"), "{reason}");
        assert!(!reason.contains("me@example.com"), "{reason}");

        let (cause, reason, runs) = failure("echo 'not json'");
        assert_eq!((cause, runs), (AgyFailureCause::Other, 2));
        assert_eq!(reason, "agy's /usage answer had no usage windows");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hq-quota-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn codex_is_read_through_the_given_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("stub");
        let stub = dir.join("my codex");
        std::fs::write(
            &stub,
            "#!/bin/sh\n[ \"$1\" = app-server ] || exit 3\nwhile read line; do case \"$line\" in *rateLimits*) echo '{\"id\":2,\"result\":{\"rateLimits\":{\"primary\":{\"usedPercent\":42,\"windowDurationMins\":300,\"resetsAt\":2000}}}}';; *account/read*) echo '{\"id\":3,\"result\":{\"account\":{\"type\":\"chatgpt\",\"email\":\"someone@example.com\",\"planType\":\"plus\"}}}';; esac; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (report, account) = read_codex(&stub, Duration::from_secs(5), 1_000);
        assert_eq!(
            account,
            Some(Account::Subscription {
                plan: Some("plus".into())
            })
        );
        match report {
            QuotaReport::Available(reading) => {
                assert_eq!(reading.provider, Agent::Codex);
                assert_eq!(reading.read_at, 1_000);
                assert_eq!(reading.windows[0].used_percent, 42.0);
            }
            other => panic!("unexpected {other:?}"),
        }
        match read_codex(&dir.join("missing"), Duration::from_secs(1), 1_000) {
            (QuotaReport::Unavailable { reason, .. }, None) => {
                assert!(reason.contains("cannot start"), "{reason}");
            }
            other => panic!("unexpected {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_snapshot_is_copied_once() {
        let dir = scratch("migrate");
        let old = dir.join("probe/quota-claude.json");
        let current = dir.join("quota/claude.json");
        assert!(
            !migrate_snapshot(&old, &current).unwrap(),
            "nothing to copy"
        );
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"old").unwrap();
        assert!(migrate_snapshot(&old, &current).unwrap());
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        std::fs::write(&current, b"new").unwrap();
        assert!(!migrate_snapshot(&old, &current).unwrap(), "never replaces");
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn week(used_percent: f64, resets_at: u64) -> QuotaWindow {
        QuotaWindow {
            duration_mins: Some(WEEK_MINS),
            used_percent,
            resets_at: Some(resets_at),
            model: None,
        }
    }

    fn claude_reading(windows: Vec<QuotaWindow>, read_at: u64) -> QuotaReading {
        QuotaReading {
            provider: Agent::Claude,
            windows,
            read_at,
        }
    }

    const SATURDAY: u64 = 1_800_000_000;

    #[test]
    fn windows_of_one_period_reset_within_the_hour() {
        let screen = week(59.0, SATURDAY - 40);
        assert!(
            same_period(&week(58.0, SATURDAY), &screen),
            "minutes against seconds"
        );
        assert!(!same_period(&week(2.0, SATURDAY + WEEK_MINS * 60), &screen));
        let five_hours = QuotaWindow {
            duration_mins: Some(FIVE_HOURS_MINS),
            ..week(59.0, SATURDAY)
        };
        assert!(!same_period(&five_hours, &screen), "another length");
        let fable = QuotaWindow {
            model: Some("Fable".into()),
            ..week(59.0, SATURDAY)
        };
        assert!(!same_period(&fable, &screen), "another model");
        let no_reset = QuotaWindow {
            resets_at: None,
            ..week(59.0, SATURDAY)
        };
        assert!(!same_period(&no_reset, &no_reset));
    }

    #[test]
    fn an_older_status_line_report_is_not_saved() {
        let dir = scratch("status-line");
        let path = dir.join("claude.json");
        assert!(
            save_status_line_reading(&path, &claude_reading(vec![week(59.0, SATURDAY)], 100))
                .unwrap(),
            "nothing saved yet"
        );
        assert!(
            !save_status_line_reading(&path, &claude_reading(vec![week(58.0, SATURDAY)], 200))
                .unwrap(),
            "an idle session re-sends 58%"
        );
        let saved = |path: &Path| match read_snapshot(path, Agent::Claude) {
            QuotaReport::Available(reading) => (reading.windows[0].used_percent, reading.read_at),
            other => panic!("{other:?}"),
        };
        assert_eq!(saved(&path), (59.0, 100));
        assert!(
            save_status_line_reading(&path, &claude_reading(vec![week(59.0, SATURDAY)], 300))
                .unwrap()
        );
        assert_eq!(saved(&path), (59.0, 300), "the same figures keep it fresh");
        assert!(
            save_status_line_reading(&path, &claude_reading(vec![week(60.0, SATURDAY)], 400))
                .unwrap()
        );
        assert_eq!(saved(&path), (60.0, 400));
        let next_week = SATURDAY + WEEK_MINS * 60;
        assert!(
            save_status_line_reading(&path, &claude_reading(vec![week(2.0, next_week)], 500))
                .unwrap()
        );
        assert_eq!(saved(&path), (2.0, 500), "a new week starts low");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_higher_share_of_one_period_wins() {
        let screen = [week(59.0, SATURDAY - 40)];
        assert_eq!(
            higher_of_same_period(&week(58.0, SATURDAY), &screen).used_percent,
            59.0
        );
        assert_eq!(
            higher_of_same_period(&week(60.0, SATURDAY), &screen).used_percent,
            60.0
        );
        let next_week = week(2.0, SATURDAY + WEEK_MINS * 60);
        assert_eq!(higher_of_same_period(&next_week, &screen), next_week);
    }

    #[test]
    fn pool_name_handles_non_ascii_safely() {
        assert_eq!(pool_name("Gemini Models"), "Gemini");
        assert_eq!(pool_name("İstanbul Models"), "İstanbul");
        assert_eq!(pool_name("İstanbul"), "İstanbul");
    }
}
