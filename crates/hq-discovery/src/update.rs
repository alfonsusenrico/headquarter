//! Install-method detection and update planning for discovered coding-agent CLIs
//! (`add-agent-updater`). Pure detection logic lives here so it can be tested without
//! touching the machine's real binaries or running network requests.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::platform::Platform;
use crate::search::{AgentReport, Found, Source};

/// How an installed agent CLI was placed on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum InstallMethod {
    HomebrewFormula { formula: String },
    HomebrewCask { cask: String },
    NpmGlobal { package: String, needs_sudo: bool },
    NodeManager { manager: String, package: String },
    NativeCli { binary: String },
    PinnedOrCustom,
}

impl InstallMethod {
    /// Short human-readable label for badges and summaries.
    pub fn label(&self) -> String {
        match self {
            InstallMethod::HomebrewFormula { .. } => "Homebrew formula".to_owned(),
            InstallMethod::HomebrewCask { .. } => "Homebrew cask".to_owned(),
            InstallMethod::NpmGlobal {
                needs_sudo: true, ..
            } => "npm global (sudo)".to_owned(),
            InstallMethod::NpmGlobal {
                needs_sudo: false, ..
            } => "npm global".to_owned(),
            InstallMethod::NodeManager { manager, .. } => format!("{manager} (user)"),
            InstallMethod::NativeCli { .. } => "Native CLI".to_owned(),
            InstallMethod::PinnedOrCustom => "Pinned / custom".to_owned(),
        }
    }
}

/// Complete update recommendation for one discovered agent CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub agent_id: String,
    pub agent_name: String,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub binary_path: Option<PathBuf>,
    pub resolved_path: Option<PathBuf>,
    pub method: InstallMethod,
    pub command: Vec<String>,
    pub display_command: String,
    pub needs_sudo: bool,
    pub can_run: bool,
    pub warnings: Vec<String>,
}

/// Public npm package name used to check latest upstream versions, when published on npm.
pub fn upstream_npm_package(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("@anthropic-ai/claude-code"),
        "codex" => Some("@openai/codex"),
        _ => None,
    }
}

/// Default Homebrew formula/cask name if the path does not name one explicitly.
fn default_brew_name(agent_id: &str) -> &str {
    match agent_id {
        "claude" => "claude-code",
        "codex" => "codex",
        other => other,
    }
}

/// Extracts the first `MAJOR.MINOR.PATCH` triple from an agent version string such as
/// `"2.1.42 (Claude Code)"` or `"codex-cli 0.173.0"`.
pub fn extract_semver(text: &str) -> Option<(u64, u64, u64)> {
    for token in text.split(|ch: char| ch.is_whitespace() || ch == '(' || ch == ')' || ch == ',') {
        let trimmed = token.trim_start_matches('v');
        let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
        let mut parts = core.split('.');
        let (Some(major), Some(minor), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if let (Ok(major), Ok(minor), Ok(patch)) = (
            major.parse::<u64>(),
            minor.parse::<u64>(),
            patch.parse::<u64>(),
        ) {
            return Some((major, minor, patch));
        }
    }
    None
}

/// True when `latest` parses to a strictly higher `MAJOR.MINOR.PATCH` than `installed`.
pub fn is_newer_version(installed: Option<&str>, latest: Option<&str>) -> bool {
    let (Some(installed), Some(latest)) = (installed, latest) else {
        return false;
    };
    let (Some(cur), Some(new)) = (extract_semver(installed), extract_semver(latest)) else {
        return false;
    };
    new > cur
}

/// Builds an [`UpdatePlan`] using the host's real filesystem permissions for writeability.
pub fn plan_for_report(
    report: &AgentReport,
    platform: &Platform,
    latest_version: Option<String>,
) -> UpdatePlan {
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    plan_update(report, platform, latest_version, &|dir| {
        is_dir_writable(dir, home.as_deref())
    })
}

/// Pure update planner with injectable directory writeability check for deterministic tests.
pub fn plan_update(
    report: &AgentReport,
    platform: &Platform,
    latest_version: Option<String>,
    writable: &dyn Fn(&Path) -> bool,
) -> UpdatePlan {
    let agent_id = report.agent.id.to_owned();
    let agent_name = report.agent.name.to_owned();
    let installed_version = report.version.clone();
    let update_available =
        is_newer_version(installed_version.as_deref(), latest_version.as_deref());

    let Some(used_idx) = report.used else {
        return UpdatePlan {
            agent_id,
            agent_name,
            installed_version,
            latest_version,
            update_available: false,
            binary_path: None,
            resolved_path: None,
            method: InstallMethod::PinnedOrCustom,
            command: Vec::new(),
            display_command: String::new(),
            needs_sudo: false,
            can_run: false,
            warnings: vec!["Agent binary is not installed on this computer.".to_owned()],
        };
    };

    let used = &report.found[used_idx];
    let resolved = used.target.clone().unwrap_or_else(|| used.path.clone());
    let mut warnings = shadowed_warnings(&report.found, used_idx);

    if used.source == Source::Settings {
        warnings.push(
            "This agent path is pinned in config.toml. Update it manually or remove the pin."
                .to_owned(),
        );
        return UpdatePlan {
            agent_id,
            agent_name,
            installed_version,
            latest_version,
            update_available,
            binary_path: Some(used.path.clone()),
            resolved_path: Some(resolved),
            method: InstallMethod::PinnedOrCustom,
            command: Vec::new(),
            display_command: String::new(),
            needs_sudo: false,
            can_run: false,
            warnings,
        };
    }

    let method = detect_method(report.agent.id, &used.path, &resolved, platform, writable);
    let (command, needs_sudo) = command_for_method(&method);
    if needs_sudo {
        warnings.push(
            "Global npm directory is not user-writable. You will be prompted for sudo authentication."
                .to_owned(),
        );
    }
    let display_command = format_command(&command);
    let can_run = !command.is_empty();

    UpdatePlan {
        agent_id,
        agent_name,
        installed_version,
        latest_version,
        update_available,
        binary_path: Some(used.path.clone()),
        resolved_path: Some(resolved),
        method,
        command,
        display_command,
        needs_sudo,
        can_run,
        warnings,
    }
}

fn shadowed_warnings(found: &[Found], used_idx: usize) -> Vec<String> {
    let used = &found[used_idx];
    let used_real = used.target.as_ref().unwrap_or(&used.path);
    let mut seen = HashSet::new();
    seen.insert(used_real.clone());
    let mut others = Vec::new();
    for (idx, item) in found.iter().enumerate() {
        if idx == used_idx {
            continue;
        }
        let real = item.target.as_ref().unwrap_or(&item.path);
        if seen.insert(real.clone()) {
            others.push(item.path.display().to_string());
        }
    }
    if others.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "Multiple installs detected (also found {}). Check PATH order after updating.",
            others.join(", ")
        )]
    }
}

fn detect_method(
    agent_id: &str,
    path: &Path,
    resolved: &Path,
    platform: &Platform,
    writable: &dyn Fn(&Path) -> bool,
) -> InstallMethod {
    let path_str = path.to_string_lossy();
    let resolved_str = resolved.to_string_lossy();

    // 1. Homebrew Caskroom / Cellar.
    if let Some(cask) = segment_after(&resolved_str, "Caskroom/") {
        return InstallMethod::HomebrewCask {
            cask: cask.to_owned(),
        };
    }
    if let Some(formula) = segment_after(&resolved_str, "Cellar/") {
        return InstallMethod::HomebrewFormula {
            formula: formula.to_owned(),
        };
    }

    // 2. User-level Node managers (no sudo).
    if let Some(package) = upstream_npm_package(agent_id) {
        for (needle, manager) in [
            ("/.nvm/", "nvm"),
            ("/.fnm/", "fnm"),
            ("/fnm_multishells/", "fnm"),
            ("/Library/Application Support/fnm/", "fnm"),
            ("/.volta/", "volta"),
            ("/.bun/", "bun"),
            ("/.yarn/", "yarn"),
            ("/.config/yarn/global/", "yarn"),
            ("/pnpm/", "pnpm"),
            ("/Library/pnpm/", "pnpm"),
            ("/.local/share/pnpm/", "pnpm"),
            ("/.local/share/mise/", "mise"),
            ("/.asdf/", "asdf"),
            ("/.npm-global/", "npm-global"),
        ] {
            if resolved_str.contains(needle) || path_str.contains(needle) {
                return InstallMethod::NodeManager {
                    manager: manager.to_owned(),
                    package: package.to_owned(),
                };
            }
        }

        // 3. Global node_modules (check writeability of node_modules, installed package +
        // scope directories, and binary symlink parent for sudo).
        if let Some(node_modules) = node_modules_root(resolved).or_else(|| node_modules_root(path))
        {
            let needs_sudo = !npm_global_writable(&node_modules, path, resolved, writable);
            return InstallMethod::NpmGlobal {
                package: package.to_owned(),
                needs_sudo,
            };
        }
    }

    // 4. Direct Homebrew bin symlink/binary (e.g. `/opt/homebrew/bin/codex` or `<prefix>/opt/...`).
    // Never match arbitrary `/usr/local/bin/*` symlinks on Intel macOS unless they resolve into
    // Homebrew's Cellar/Caskroom/opt tree, because Intel `/usr/local` is shared with npm and manual installs.
    if let Some(prefix) = &platform.homebrew {
        let in_brew_opt = resolved.starts_with(prefix.join("opt"));
        let non_usr_local = prefix != Path::new("/usr/local")
            && (resolved.starts_with(prefix) || path.starts_with(prefix));
        if in_brew_opt || non_usr_local {
            return InstallMethod::HomebrewFormula {
                formula: default_brew_name(agent_id).to_owned(),
            };
        }
    }

    // 5. Native self-updating CLIs (`claude update`, `agy update`).
    if matches!(agent_id, "claude" | "agy") {
        return InstallMethod::NativeCli {
            binary: agent_id.to_owned(),
        };
    }

    // 6. Fallback when npm package is known (e.g. custom prefix or Intel `/usr/local/bin`).
    if let Some(package) = upstream_npm_package(agent_id) {
        let bin_dir = path.parent().unwrap_or(path);
        let resolved_dir = resolved.parent().unwrap_or(resolved);
        return InstallMethod::NpmGlobal {
            package: package.to_owned(),
            needs_sudo: !writable(bin_dir) || !writable(resolved_dir),
        };
    }

    InstallMethod::PinnedOrCustom
}

fn segment_after<'a>(haystack: &'a str, marker: &str) -> Option<&'a str> {
    let idx = haystack.find(marker)?;
    let rest = &haystack[idx + marker.len()..];
    rest.split('/').next().filter(|seg| !seg.is_empty())
}

fn node_modules_root(path: &Path) -> Option<PathBuf> {
    let mut current = PathBuf::new();
    for comp in path.components() {
        current.push(comp);
        if comp.as_os_str() == "node_modules" {
            return Some(current);
        }
    }
    None
}

/// Checks whether a global `npm install -g` can replace the package and its binary symlink
/// without `sudo`: requires write access to `node_modules`, the installed package directory
/// (and its `@scope` directory when scoped), and the binary symlink's parent directory.
fn npm_global_writable(
    node_modules: &Path,
    binary_path: &Path,
    resolved: &Path,
    writable: &dyn Fn(&Path) -> bool,
) -> bool {
    if !writable(node_modules) {
        return false;
    }
    if let Some(bin_dir) = binary_path.parent()
        && !writable(bin_dir)
    {
        return false;
    }
    if let Ok(rel) = resolved.strip_prefix(node_modules) {
        let mut comps = rel.components();
        if let Some(first) = comps.next() {
            let first_dir = node_modules.join(first.as_os_str());
            if !writable(&first_dir) {
                return false;
            }
            // Scoped package (`@openai/codex`): check the package directory itself as well.
            if first.as_os_str().to_string_lossy().starts_with('@')
                && let Some(second) = comps.next()
            {
                let pkg_dir = first_dir.join(second.as_os_str());
                if !writable(&pkg_dir) {
                    return false;
                }
            }
        }
    }
    true
}

fn command_for_method(method: &InstallMethod) -> (Vec<String>, bool) {
    match method {
        InstallMethod::HomebrewFormula { formula } => (
            vec!["brew".into(), "upgrade".into(), formula.clone()],
            false,
        ),
        InstallMethod::HomebrewCask { cask } => (
            vec![
                "brew".into(),
                "upgrade".into(),
                "--cask".into(),
                cask.clone(),
            ],
            false,
        ),
        InstallMethod::NpmGlobal {
            package,
            needs_sudo,
        } => {
            let mut cmd = Vec::new();
            if *needs_sudo {
                cmd.push("sudo".into());
            }
            cmd.extend([
                "npm".into(),
                "install".into(),
                "-g".into(),
                format!("{package}@latest"),
            ]);
            (cmd, *needs_sudo)
        }
        InstallMethod::NodeManager { manager, package } => {
            let spec = format!("{package}@latest");
            let cmd = match manager.as_str() {
                "pnpm" => vec!["pnpm".into(), "add".into(), "-g".into(), spec],
                "bun" => vec!["bun".into(), "install".into(), "-g".into(), spec],
                "yarn" => vec!["yarn".into(), "global".into(), "add".into(), spec],
                _ => vec!["npm".into(), "install".into(), "-g".into(), spec],
            };
            (cmd, false)
        }
        InstallMethod::NativeCli { binary } => (vec![binary.clone(), "update".into()], false),
        InstallMethod::PinnedOrCustom => (Vec::new(), false),
    }
}

fn format_command(command: &[String]) -> String {
    command
        .iter()
        .map(|arg| {
            if arg.contains(' ') {
                format!("'{arg}'")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Accurate writeability check on Unix via POSIX `access(W_OK)`, respecting effective
/// UID/GID, supplementary groups, ACLs, and read-only mounts. Falls back to the nearest
/// existing ancestor if `dir` does not exist yet.
#[cfg(unix)]
fn is_dir_writable(dir: &Path, _home: Option<&Path>) -> bool {
    let mut current = Some(dir);
    while let Some(path) = current {
        if path.exists() {
            return rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok();
        }
        current = path.parent();
    }
    false
}

#[cfg(not(unix))]
fn is_dir_writable(dir: &Path, _home: Option<&Path>) -> bool {
    std::fs::metadata(dir).is_ok_and(|meta| !meta.permissions().readonly())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::known;
    use crate::platform::Os;

    fn mac_platform() -> Platform {
        Platform {
            os: Os::Macos,
            arch: "aarch64".into(),
            distro: None,
            wsl: false,
            homebrew: Some(PathBuf::from("/opt/homebrew")),
        }
    }

    fn report_with(
        id: &str,
        version: Option<&str>,
        found: Vec<Found>,
        used: Option<usize>,
    ) -> AgentReport {
        AgentReport {
            agent: known(id).unwrap(),
            found,
            used,
            searched: Vec::new(),
            version: version.map(str::to_owned),
            pin_problem: None,
        }
    }

    #[test]
    fn semver_extraction_and_comparison_handle_agent_version_strings() {
        assert_eq!(extract_semver("2.1.42 (Claude Code)"), Some((2, 1, 42)));
        assert_eq!(extract_semver("codex-cli 0.173.0"), Some((0, 173, 0)));
        assert!(is_newer_version(Some("codex-cli 0.173.0"), Some("0.174.0")));
        assert!(!is_newer_version(
            Some("2.1.42 (Claude Code)"),
            Some("2.1.42")
        ));
        assert!(!is_newer_version(Some("2.2.0"), Some("2.1.99")));
    }

    #[test]
    fn detects_homebrew_formula_and_cask_without_sudo() {
        let report = report_with(
            "codex",
            Some("codex-cli 0.170.0"),
            vec![Found {
                path: PathBuf::from("/opt/homebrew/bin/codex"),
                target: Some(PathBuf::from(
                    "/opt/homebrew/Cellar/codex/0.170.0/bin/codex",
                )),
                source: Source::LoginShell,
            }],
            Some(0),
        );
        let plan = plan_update(&report, &mac_platform(), Some("0.173.0".into()), &|_| false);
        assert_eq!(
            plan.method,
            InstallMethod::HomebrewFormula {
                formula: "codex".into()
            }
        );
        assert_eq!(plan.display_command, "brew upgrade codex");
        assert!(!plan.needs_sudo);
        assert!(plan.update_available);

        let cask_report = report_with(
            "claude",
            Some("2.1.40"),
            vec![Found {
                path: PathBuf::from("/opt/homebrew/bin/claude"),
                target: Some(PathBuf::from(
                    "/opt/homebrew/Caskroom/claude-code/2.1.40/claude",
                )),
                source: Source::LoginShell,
            }],
            Some(0),
        );
        let cask_plan = plan_update(
            &cask_report,
            &mac_platform(),
            Some("2.1.42".into()),
            &|_| false,
        );
        assert_eq!(
            cask_plan.method,
            InstallMethod::HomebrewCask {
                cask: "claude-code".into()
            }
        );
        assert_eq!(cask_plan.display_command, "brew upgrade --cask claude-code");
    }

    #[test]
    fn detects_npm_global_sudo_only_when_node_modules_not_writable() {
        let report = report_with(
            "codex",
            Some("0.170.0"),
            vec![Found {
                path: PathBuf::from("/usr/local/bin/codex"),
                target: Some(PathBuf::from(
                    "/usr/local/lib/node_modules/@openai/codex/bin/codex.js",
                )),
                source: Source::ProcessPath,
            }],
            Some(0),
        );
        let root_owned = plan_update(&report, &mac_platform(), Some("0.173.0".into()), &|_| false);
        assert!(root_owned.needs_sudo);
        assert_eq!(
            root_owned.display_command,
            "sudo npm install -g @openai/codex@latest"
        );
        assert!(root_owned.warnings.iter().any(|w| w.contains("sudo")));

        let user_owned = plan_update(&report, &mac_platform(), Some("0.173.0".into()), &|_| true);
        assert!(!user_owned.needs_sudo);
        assert_eq!(
            user_owned.display_command,
            "npm install -g @openai/codex@latest"
        );
    }

    #[test]
    fn detects_node_managers_and_native_cli_and_shadowed_installs() {
        let nvm_report = report_with(
            "codex",
            Some("0.170.0"),
            vec![
                Found {
                    path: PathBuf::from("/Users/me/.nvm/versions/node/v22.1.0/bin/codex"),
                    target: None,
                    source: Source::LoginShell,
                },
                Found {
                    path: PathBuf::from("/opt/homebrew/bin/codex"),
                    target: Some(PathBuf::from(
                        "/opt/homebrew/Cellar/codex/0.160.0/bin/codex",
                    )),
                    source: Source::KnownFolder,
                },
            ],
            Some(0),
        );
        let nvm_plan = plan_update(
            &nvm_report,
            &mac_platform(),
            Some("0.173.0".into()),
            &|_| false,
        );
        assert!(!nvm_plan.needs_sudo);
        assert_eq!(
            nvm_plan.display_command,
            "npm install -g @openai/codex@latest"
        );
        assert!(
            nvm_plan
                .warnings
                .iter()
                .any(|w| w.contains("Multiple installs")),
            "warns on shadowed duplicate install"
        );

        let agy_report = report_with(
            "agy",
            Some("1.5.24"),
            vec![Found {
                path: PathBuf::from("/Users/me/.local/bin/agy"),
                target: None,
                source: Source::KnownFolder,
            }],
            Some(0),
        );
        let agy_plan = plan_update(&agy_report, &mac_platform(), None, &|_| true);
        assert_eq!(agy_plan.display_command, "agy update");
        assert!(agy_plan.can_run);
        assert!(!agy_plan.needs_sudo);
    }

    #[test]
    fn settings_pinned_binary_does_not_auto_run() {
        let pinned = report_with(
            "claude",
            Some("2.1.40"),
            vec![Found {
                path: PathBuf::from("/opt/custom/bin/claude"),
                target: None,
                source: Source::Settings,
            }],
            Some(0),
        );
        let plan = plan_update(&pinned, &mac_platform(), Some("2.1.42".into()), &|_| true);
        assert_eq!(plan.method, InstallMethod::PinnedOrCustom);
        assert!(!plan.can_run);
        assert!(plan.warnings.iter().any(|w| w.contains("pinned")));
    }

    #[test]
    fn intel_usr_local_is_not_assumed_homebrew_and_partial_npm_ownership_requires_sudo() {
        let intel_mac = Platform {
            os: Os::Macos,
            arch: "x86_64".into(),
            distro: None,
            wsl: false,
            homebrew: Some(PathBuf::from("/usr/local")),
        };
        let codex_intel = report_with(
            "codex",
            Some("0.173.0"),
            vec![Found {
                path: PathBuf::from("/usr/local/bin/codex"),
                target: Some(PathBuf::from("/usr/local/bin/codex")),
                source: Source::ProcessPath,
            }],
            Some(0),
        );
        let plan = plan_update(&codex_intel, &intel_mac, Some("0.174.0".into()), &|_| false);
        assert_eq!(
            plan.method,
            InstallMethod::NpmGlobal {
                package: "@openai/codex".into(),
                needs_sudo: true,
            }
        );

        // Writable node_modules + bin, but root-owned @openai/codex still needs sudo.
        let scoped_codex = report_with(
            "codex",
            Some("0.173.0"),
            vec![Found {
                path: PathBuf::from("/usr/local/bin/codex"),
                target: Some(PathBuf::from(
                    "/usr/local/lib/node_modules/@openai/codex/bin/codex.js",
                )),
                source: Source::ProcessPath,
            }],
            Some(0),
        );
        let partial = plan_update(&scoped_codex, &intel_mac, Some("0.174.0".into()), &|dir| {
            dir != Path::new("/usr/local/lib/node_modules/@openai/codex")
        });
        assert!(partial.needs_sudo);
        assert_eq!(
            partial.display_command,
            "sudo npm install -g @openai/codex@latest"
        );
    }

    #[test]
    fn yarn_and_fnm_node_managers_are_detected() {
        let yarn_report = report_with(
            "codex",
            Some("0.173.0"),
            vec![Found {
                path: PathBuf::from("/Users/me/.config/yarn/global/node_modules/.bin/codex"),
                target: None,
                source: Source::ProcessPath,
            }],
            Some(0),
        );
        let yarn_plan = plan_update(
            &yarn_report,
            &mac_platform(),
            Some("0.174.0".into()),
            &|_| false,
        );
        assert_eq!(
            yarn_plan.display_command,
            "yarn global add @openai/codex@latest"
        );
        assert!(!yarn_plan.needs_sudo);

        let fnm_report = report_with(
            "codex",
            Some("0.173.0"),
            vec![Found {
                path: PathBuf::from("/Users/me/.fnm/node-versions/v22/installation/bin/codex"),
                target: None,
                source: Source::ProcessPath,
            }],
            Some(0),
        );
        let fnm_plan = plan_update(
            &fnm_report,
            &mac_platform(),
            Some("0.174.0".into()),
            &|_| false,
        );
        assert_eq!(
            fnm_plan.display_command,
            "npm install -g @openai/codex@latest"
        );
        assert!(!fnm_plan.needs_sudo);
    }
}
