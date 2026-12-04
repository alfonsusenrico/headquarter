//! Background discovery and daily cached upstream version checks for coding-agent CLIs
//! (`add-agent-updater`). Runs strictly off the UI thread and degrades quietly offline.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use hq_discovery::search::VERSION_TIMEOUT;
use hq_discovery::update::{UpdatePlan, plan_for_report, upstream_npm_package};
use hq_discovery::{KNOWN_AGENTS, SearchContext, add_versions, search};
use hq_protocol::{AgentCheck, SessionInfo};
use hq_signals::event::Agent;
use hq_signals::status::Status;
use serde::{Deserialize, Serialize};

/// Upstream npm version cache lifetime (24 hours).
const CACHE_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Default)]
pub struct AgentUpdateSnapshot {
    pub plans: HashMap<Agent, UpdatePlan>,
}

impl AgentUpdateSnapshot {
    pub fn has_update(&self, agent: Agent) -> bool {
        self.plans
            .get(&agent)
            .is_some_and(|plan| plan.update_available)
    }

    pub fn plan(&self, agent: Agent) -> Option<&UpdatePlan> {
        self.plans.get(&agent)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VersionCache {
    checked_at: u64,
    latest: HashMap<String, String>,
}

/// Counts `(live_sessions, working_sessions)` currently running for `agent` across the
/// workspace so the updater modal can warn before proceeding (`D3.3`).
pub fn active_session_counts(sessions: &[SessionInfo], agent: Agent) -> (usize, usize) {
    let mut live = 0usize;
    let mut working = 0usize;
    for session in sessions {
        if session.agent == agent && session.live {
            live += 1;
            if session.status == Status::Working {
                working += 1;
            }
        }
    }
    (live, working)
}

/// Discovers locally installed agents and resolves their update plans using a 24-hour
/// cached upstream version lookup.
pub fn discover_plans(force_refresh: bool) -> AgentUpdateSnapshot {
    let now = hq_signals::now_ms() / 1_000;
    let cache_path = cache_file_path();
    let cached = cache_path
        .as_deref()
        .and_then(load_cache)
        .filter(|cache| !force_refresh && now.saturating_sub(cache.checked_at) < CACHE_TTL_SECS);

    let latest_map = if let Some(cache) = cached {
        cache.latest
    } else {
        let mut latest = HashMap::new();
        for agent in Agent::ALL {
            if let Some(pkg) = upstream_npm_package(agent.id())
                && let Some(ver) = fetch_npm_latest(pkg)
            {
                latest.insert(agent.id().to_owned(), ver);
            }
        }
        if !latest.is_empty()
            && let Some(path) = cache_path.as_deref()
        {
            let _ = save_cache(
                path,
                &VersionCache {
                    checked_at: now,
                    latest: latest.clone(),
                },
            );
        }
        latest
    };

    let ids: Vec<&str> = KNOWN_AGENTS.iter().map(|agent| agent.id).collect();
    let settings: hq_config::Settings = hq_config::settings_path()
        .and_then(|path| hq_config::load(&path, &ids).ok())
        .unwrap_or_default();
    let login_path = if settings.login_shell {
        hq_discovery::shell::login_shell_path(hq_discovery::shell::LOGIN_SHELL_TIMEOUT)
    } else {
        None
    };
    let platform = hq_discovery::platform::detect();
    let context = SearchContext::current(platform.clone(), login_path);
    let mut reports = KNOWN_AGENTS
        .iter()
        .filter(|known| known.hostable)
        .map(|known| search(&context, known, settings.agent_path(known.id)))
        .collect::<Vec<_>>();
    add_versions(&mut reports, VERSION_TIMEOUT);

    let mut plans = HashMap::new();
    for report in &reports {
        let Some(agent) = Agent::from_id(report.agent.id) else {
            continue;
        };
        let latest = latest_map.get(report.agent.id).cloned();
        let plan = plan_for_report(report, &platform, latest);
        plans.insert(agent, plan);
    }

    AgentUpdateSnapshot { plans }
}

/// Runs the local host's post-update contract check (`Request::CheckAgents`) without
/// spending tokens and returns the result for `agent`.
#[cfg(unix)]
pub fn run_post_update_check(agent: Agent) -> Result<Option<AgentCheck>, String> {
    use hq_client::{Connect, Host, HostPaths, expect_ok};
    use hq_protocol::{Request, Response};

    let paths = HostPaths::standard().ok_or_else(|| "cannot resolve data directory".to_owned())?;
    let host = Host::Local(paths);
    let mut client = host.connect_or_start().map_err(|error| error.to_string())?;
    let response = client
        .request(&Request::CheckAgents {})
        .map_err(|error| error.to_string())?;
    match expect_ok(response).map_err(|error| error.to_string())? {
        Response::AgentChecks { checks } => {
            Ok(checks.into_iter().find(|check| check.agent == agent))
        }
        other => Err(format!("unexpected check response: {other:?}")),
    }
}

#[cfg(not(unix))]
pub fn run_post_update_check(_agent: Agent) -> Result<Option<AgentCheck>, String> {
    Ok(None)
}

fn cache_file_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HQ_DATA_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(dir).join("agent-updates-cache.json"));
    }
    hq_signals::paths::home().map(|home| {
        home.join(".local/share/headquarter")
            .join("agent-updates-cache.json")
    })
}

fn load_cache(path: &Path) -> Option<VersionCache> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_cache(path: &Path, cache: &VersionCache) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(cache).unwrap_or_default();
    std::fs::write(path, body)
}

/// Queries npm's `latest` dist-tag metadata via `curl` with a short timeout; returns
/// `None` offline or on any HTTP/parse failure.
fn fetch_npm_latest(package: &str) -> Option<String> {
    let url = format!("https://registry.npmjs.org/{package}/latest");
    let output = crate::process::quiet("curl")
        .args(["-fsSL", "--max-time", "6", &url])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    value
        .get("version")
        .and_then(|version| version.as_str())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session(agent: Agent, live: bool, status: Status) -> SessionInfo {
        SessionInfo {
            id: "s".into(),
            agent,
            cwd: "/tmp".into(),
            name: "s".into(),
            agent_session_id: None,
            status,
            needs_reason: None,
            created_at: 0,
            last_activity_at: 0,
            ended_at: None,
            live,
            origin: hq_protocol::Origin::Hosted,
            title: None,
            external: None,
            in_sidebar: true,
            group: None,
            owner_named: false,
            starting: false,
            start_error: None,
            offered: true,
            phone: None,
            background: hq_signals::work::BackgroundWork::default(),
            review: false,
        }
    }

    #[test]
    fn active_session_counts_separates_live_and_working_for_target_agent() {
        let sessions = vec![
            test_session(Agent::Codex, true, Status::Working),
            test_session(Agent::Codex, true, Status::Done),
            test_session(Agent::Codex, false, Status::Inactive),
            test_session(Agent::Claude, true, Status::Working),
        ];
        assert_eq!(active_session_counts(&sessions, Agent::Codex), (2, 1));
        assert_eq!(active_session_counts(&sessions, Agent::Claude), (1, 1));
        assert_eq!(active_session_counts(&sessions, Agent::Agy), (0, 0));
    }

    #[test]
    fn version_cache_round_trips() {
        let dir = std::env::temp_dir().join(format!("hq-upd-cache-{}", std::process::id()));
        let path = dir.join("cache.json");
        let mut latest = HashMap::new();
        latest.insert("codex".to_owned(), "0.175.0".to_owned());
        save_cache(
            &path,
            &VersionCache {
                checked_at: 1_700_000_000,
                latest,
            },
        )
        .unwrap();
        let loaded = load_cache(&path).unwrap();
        assert_eq!(loaded.checked_at, 1_700_000_000);
        assert_eq!(
            loaded.latest.get("codex").map(String::as_str),
            Some("0.175.0")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
