//! Background discovery and daily cached upstream version checks for coding-agent CLIs
//! (`add-agent-updater`). Runs strictly off the UI thread, degrades quietly offline, and
//! detects external updates via zero-idle-polling file stat fingerprints.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use hq_discovery::search::VERSION_TIMEOUT;
use hq_discovery::update::{UpdatePlan, plan_for_report, upstream_npm_package};
use hq_discovery::{KNOWN_AGENTS, SearchContext, add_versions, search};
#[cfg(unix)]
use hq_protocol::AgentCheck;
use hq_protocol::{SessionInfo, sidebar};
use hq_signals::event::Agent;
use hq_signals::status::Status;
use serde::{Deserialize, Serialize};

/// Upstream npm version cache lifetime (24 hours).
const CACHE_TTL_SECS: u64 = 24 * 60 * 60;

/// Metadata fingerprint of a single file path on disk: `(mtime_nanos, inode, size)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    mtime_nanos: u128,
    inode: u64,
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchedPath {
    path: PathBuf,
    follow_symlinks: bool,
    stamp: Option<FileStamp>,
}

#[derive(Debug, Clone, Default)]
pub struct AgentUpdateSnapshot {
    pub plans: HashMap<Agent, UpdatePlan>,
    /// Unix seconds when this snapshot was produced (0 if not yet populated).
    pub checked_at: u64,
    /// Watched local binary / target / package.json paths whose `stat` fingerprints change
    /// whenever an agent CLI is updated outside Headquarter.
    watched: Vec<WatchedPath>,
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

    /// True if any watched local binary, symlink target, or npm `package.json` changed on
    /// disk since this snapshot was captured. Uses `stat` only (zero subprocesses).
    pub fn binaries_changed(&self) -> bool {
        self.watched
            .iter()
            .any(|item| stat_fingerprint(&item.path, item.follow_symlinks) != item.stamp)
    }

    /// True when the snapshot has never been populated, the 24-hour upstream window elapsed,
    /// or any installed agent binary changed on disk outside Headquarter.
    pub fn needs_refresh(&self, now_secs: u64) -> bool {
        self.checked_at == 0
            || now_secs.saturating_sub(self.checked_at) >= CACHE_TTL_SECS
            || self.binaries_changed()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VersionCache {
    checked_at: u64,
    latest: HashMap<String, String>,
}

/// Counts `(live_sessions, working_sessions)` currently running for `agent` on the local
/// host so the updater modal can warn before proceeding (`D3.3`). One whose turn has ended
/// but whose background work still runs counts as working.
pub fn active_session_counts(sessions: &[SessionInfo], agent: Agent) -> (usize, usize) {
    let mut live = 0usize;
    let mut working = 0usize;
    for session in sessions {
        if session.agent == agent && session.live {
            live += 1;
            let in_background = sidebar::beside(session) == Some(sidebar::Beside::Background);
            if session.status == Status::Working || in_background {
                working += 1;
            }
        }
    }
    (live, working)
}

/// Discovers locally installed agents and resolves their update plans using a 24-hour
/// cached upstream version lookup. Honors `check_upstream = false` (`updates.check = false`)
/// and merges partial npm results instead of wiping cached versions offline.
pub fn discover_plans(force_upstream: bool, check_upstream: bool) -> AgentUpdateSnapshot {
    let now = hq_signals::now_ms() / 1_000;
    let cache_path = cache_file_path();
    let existing = cache_path.as_deref().and_then(load_cache);
    let cache_fresh = existing.as_ref().is_some_and(|cache| {
        !force_upstream && now.saturating_sub(cache.checked_at) < CACHE_TTL_SECS
    });

    let latest_map = if !check_upstream {
        HashMap::new()
    } else if cache_fresh {
        existing.map(|cache| cache.latest).unwrap_or_default()
    } else {
        let mut fetched = HashMap::new();
        for agent in Agent::ALL {
            if let Some(pkg) = upstream_npm_package(agent.id())
                && let Some(ver) = fetch_npm_latest(pkg)
            {
                fetched.insert(agent.id().to_owned(), ver);
            }
        }
        let merged = merge_cache_versions(existing.as_ref().map(|cache| &cache.latest), &fetched);
        if !fetched.is_empty()
            && let Some(path) = cache_path.as_deref()
        {
            let _ = save_cache(
                path,
                &VersionCache {
                    checked_at: now,
                    latest: merged.clone(),
                },
            );
        }
        merged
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
    if let Some(path) = &login_path {
        hq_discovery::shell::remember_login_path(path);
    }
    let platform = hq_discovery::platform::detect();
    let context = SearchContext::current(platform.clone(), login_path);
    let mut reports = KNOWN_AGENTS
        .iter()
        .filter(|known| known.hostable)
        .map(|known| search(&context, known, settings.agent_path(known.id)))
        .collect::<Vec<_>>();
    add_versions(&mut reports, VERSION_TIMEOUT);

    let mut plans = HashMap::new();
    let mut watched = Vec::new();
    for report in &reports {
        let Some(agent) = Agent::from_id(report.agent.id) else {
            continue;
        };
        let latest = latest_map.get(report.agent.id).cloned();
        let plan = plan_for_report(report, &platform, latest);
        collect_watched_paths(&plan, &mut watched);
        plans.insert(agent, plan);
    }

    AgentUpdateSnapshot {
        plans,
        checked_at: now,
        watched,
    }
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

fn cache_file_path() -> Option<PathBuf> {
    hq_signals::paths::data_dir().map(|dir| dir.join("agent-updates-cache.json"))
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

fn merge_cache_versions(
    previous: Option<&HashMap<String, String>>,
    fetched: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut merged = previous.cloned().unwrap_or_default();
    for (agent, version) in fetched {
        merged.insert(agent.clone(), version.clone());
    }
    merged
}

fn collect_watched_paths(plan: &UpdatePlan, out: &mut Vec<WatchedPath>) {
    if let Some(binary) = &plan.binary_path {
        out.push(WatchedPath {
            path: binary.clone(),
            follow_symlinks: false,
            stamp: stat_fingerprint(binary, false),
        });
        out.push(WatchedPath {
            path: binary.clone(),
            follow_symlinks: true,
            stamp: stat_fingerprint(binary, true),
        });
    }
    if let Some(resolved) = &plan.resolved_path {
        if plan.binary_path.as_ref() != Some(resolved) {
            out.push(WatchedPath {
                path: resolved.clone(),
                follow_symlinks: true,
                stamp: stat_fingerprint(resolved, true),
            });
        }
        if let Some(pkg_json) = npm_package_json(resolved) {
            out.push(WatchedPath {
                path: pkg_json.clone(),
                follow_symlinks: true,
                stamp: stat_fingerprint(&pkg_json, true),
            });
        }
    }
}

/// Locates the `package.json` of an npm-installed binary (e.g.
/// `.../node_modules/@openai/codex/bin/codex.js` -> `.../node_modules/@openai/codex/package.json`)
/// so external `npm install -g` updates flip the fingerprint even if the bin shim stays identical.
fn npm_package_json(resolved: &Path) -> Option<PathBuf> {
    let mut current = resolved.parent();
    while let Some(dir) = current {
        let candidate = dir.join("package.json");
        if candidate.is_file() {
            return Some(candidate);
        }
        if dir.file_name().is_some_and(|name| name == "node_modules") {
            break;
        }
        current = dir.parent();
    }
    None
}

fn stat_fingerprint(path: &Path, follow_symlinks: bool) -> Option<FileStamp> {
    let meta = if follow_symlinks {
        std::fs::metadata(path).ok()?
    } else {
        std::fs::symlink_metadata(path).ok()?
    };
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some(FileStamp {
        mtime_nanos,
        inode,
        size: meta.len(),
    })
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
            folder_exists: true,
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

        let mut waiting = test_session(Agent::Agy, true, Status::DoneUnread);
        waiting.background.commands = 1;
        assert_eq!(active_session_counts(&[waiting], Agent::Agy), (1, 1));
    }

    #[test]
    fn version_cache_round_trips_and_merges_partial_updates() {
        let dir = std::env::temp_dir().join(format!("hq-upd-cache-{}", std::process::id()));
        let path = dir.join("cache.json");
        let mut latest = HashMap::new();
        latest.insert("codex".to_owned(), "0.174.0".to_owned());
        latest.insert("claude".to_owned(), "2.1.339".to_owned());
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
        let mut partial = HashMap::new();
        partial.insert("codex".to_owned(), "0.175.0".to_owned());
        let merged = merge_cache_versions(Some(&loaded.latest), &partial);
        assert_eq!(merged.get("codex").map(String::as_str), Some("0.175.0"));
        assert_eq!(merged.get("claude").map(String::as_str), Some("2.1.339"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_fingerprint_detects_external_update_without_spawning() {
        let dir = std::env::temp_dir().join(format!("hq-upd-fp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("codex");
        std::fs::write(&bin, b"v1").unwrap();

        let watched = vec![WatchedPath {
            path: bin.clone(),
            follow_symlinks: true,
            stamp: stat_fingerprint(&bin, true),
        }];
        let snapshot = AgentUpdateSnapshot {
            plans: HashMap::new(),
            checked_at: 1_700_000_000,
            watched,
        };
        assert!(!snapshot.binaries_changed());
        assert!(!snapshot.needs_refresh(1_700_000_100));
        assert!(snapshot.needs_refresh(1_700_000_000 + CACHE_TTL_SECS));

        // Simulate external update replacing binary with different size/content.
        std::fs::write(&bin, b"v2-updated-binary").unwrap();
        assert!(snapshot.binaries_changed());
        assert!(snapshot.needs_refresh(1_700_000_100));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
