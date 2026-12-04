//! Central Provider Descriptor Registry (`refactor-provider-registry`): one static table
//! describing every hosted coding-agent CLI's identity, launch hook, close keys, and
//! runtime capabilities so adding future evidenced providers updates one place first.

use crate::adapters::{CloseKeys, LaunchContext, LaunchSpec, OwnerSettings, agy, claude, codex};
use crate::event::Agent;

const ESCAPE: &[u8] = b"\x1b";
const CTRL_C: &[u8] = b"\x03";
const CTRL_U: &[u8] = b"\x15";

/// Supported conversation-removal actions for a provider's past conversations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalCapability {
    Trash,
    Archive,
    Delete,
}

/// How Headquarter reads a provider's usage quota without spending tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaMechanism {
    /// Interactive `/usage` screen probe (Claude Code).
    UsageScreenProbe,
    /// Codex `app-server` JSON-RPC + local rollout snapshot.
    CodexAppServer,
    /// Dedicated JSON CLI subcommand (`agy usage --json`).
    CliJsonCommand,
    /// Provider exposes no local quota API.
    None,
}

/// Declarative runtime capability flags for a hosted provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCapabilities {
    /// Emits Headquarter's OSC 7501 structured status once queried.
    pub osc_7501: bool,
    /// Supports per-launch lifecycle hooks (e.g. Claude Code `--settings`).
    pub hooks: bool,
    /// Accepts a host-chosen conversation id at launch (`--session-id`).
    pub chosen_session_id: bool,
    /// Ties past conversations strictly to their original folder path.
    pub folder_locked_history: bool,
    /// How usage quota is read without spending tokens.
    pub quota: QuotaMechanism,
    /// Allowed conversation-removal actions in Add Sessions.
    pub removal: &'static [RemovalCapability],
}

/// Authoritative descriptor for one hosted coding-agent provider.
#[derive(Clone, Copy)]
pub struct ProviderSpec {
    pub agent: Agent,
    pub id: &'static str,
    pub display_name: &'static str,
    pub short_name: &'static str,
    pub binary: &'static str,
    pub close_keys: CloseKeys,
    pub capabilities: ProviderCapabilities,
    pub launch: fn(&LaunchContext<'_>, &OwnerSettings) -> LaunchSpec,
}

impl std::fmt::Debug for ProviderSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderSpec")
            .field("agent", &self.agent)
            .field("id", &self.id)
            .field("display_name", &self.display_name)
            .field("short_name", &self.short_name)
            .field("binary", &self.binary)
            .field("close_keys", &self.close_keys)
            .field("capabilities", &self.capabilities)
            .finish_non_exhaustive()
    }
}

fn launch_claude(ctx: &LaunchContext<'_>, owner: &OwnerSettings) -> LaunchSpec {
    claude::launch_spec(ctx, owner)
}

fn launch_codex(ctx: &LaunchContext<'_>, _owner: &OwnerSettings) -> LaunchSpec {
    codex::launch_spec(ctx.conversation)
}

fn launch_agy(ctx: &LaunchContext<'_>, _owner: &OwnerSettings) -> LaunchSpec {
    agy::launch_spec(ctx.conversation)
}

/// All hosted providers, in canonical UI display order matching [`Agent::ALL`].
pub const PROVIDERS: [ProviderSpec; 3] = [
    ProviderSpec {
        agent: Agent::Claude,
        id: "claude",
        display_name: "Claude Code",
        short_name: "Claude",
        binary: "claude",
        close_keys: CloseKeys {
            interrupt: ESCAPE,
            dismiss: b"",
            clear: CTRL_C,
            exit: &["/exit"],
        },
        capabilities: ProviderCapabilities {
            osc_7501: true,
            hooks: true,
            chosen_session_id: true,
            folder_locked_history: true,
            quota: QuotaMechanism::UsageScreenProbe,
            removal: &[RemovalCapability::Trash],
        },
        launch: launch_claude,
    },
    ProviderSpec {
        agent: Agent::Codex,
        id: "codex",
        display_name: "Codex",
        short_name: "Codex",
        binary: "codex",
        close_keys: CloseKeys {
            interrupt: ESCAPE,
            dismiss: b"",
            clear: CTRL_U,
            exit: &["/stop", "/quit"],
        },
        capabilities: ProviderCapabilities {
            osc_7501: true,
            hooks: false,
            chosen_session_id: false,
            folder_locked_history: false,
            quota: QuotaMechanism::CodexAppServer,
            removal: &[RemovalCapability::Archive, RemovalCapability::Delete],
        },
        launch: launch_codex,
    },
    ProviderSpec {
        agent: Agent::Agy,
        id: "agy",
        display_name: "Antigravity CLI",
        short_name: "Antigravity",
        binary: "agy",
        close_keys: CloseKeys {
            interrupt: ESCAPE,
            dismiss: ESCAPE,
            clear: CTRL_U,
            exit: &["/quit"],
        },
        capabilities: ProviderCapabilities {
            osc_7501: true,
            hooks: false,
            chosen_session_id: false,
            folder_locked_history: false,
            quota: QuotaMechanism::CliJsonCommand,
            removal: &[],
        },
        launch: launch_agy,
    },
];

/// Returns the descriptor for `agent` in O(1).
pub const fn spec_for(agent: Agent) -> &'static ProviderSpec {
    match agent {
        Agent::Claude => &PROVIDERS[0],
        Agent::Codex => &PROVIDERS[1],
        Agent::Agy => &PROVIDERS[2],
    }
}

/// Looks up a hosted provider descriptor by its wire/config identifier.
pub fn by_id(id: &str) -> Option<&'static ProviderSpec> {
    PROVIDERS.iter().find(|spec| spec.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_covers_every_agent_uniquely_and_consistently() {
        assert_eq!(PROVIDERS.len(), Agent::ALL.len());
        let mut seen = std::collections::HashSet::new();
        for (idx, agent) in Agent::ALL.into_iter().enumerate() {
            let spec = agent.spec();
            assert_eq!(spec.agent, agent);
            assert_eq!(PROVIDERS[idx].agent, agent);
            assert!(seen.insert(spec.id), "duplicate id {}", spec.id);
            assert!(!spec.display_name.is_empty());
            assert!(!spec.short_name.is_empty());
            assert!(!spec.binary.is_empty());
            assert!(!spec.close_keys.exit.is_empty());
            assert_eq!(by_id(spec.id).map(|found| found.agent), Some(agent));
        }
        assert!(by_id("unknown").is_none());
    }

    #[test]
    fn provider_capabilities_preserve_existing_contracts() {
        let claude = Agent::Claude.capabilities();
        assert!(claude.osc_7501 && claude.hooks && claude.chosen_session_id);
        assert!(claude.folder_locked_history);
        assert_eq!(claude.removal, &[RemovalCapability::Trash]);

        let codex = Agent::Codex.capabilities();
        assert!(codex.osc_7501 && !codex.hooks && !codex.folder_locked_history);
        assert_eq!(
            codex.removal,
            &[RemovalCapability::Archive, RemovalCapability::Delete]
        );

        let agy = Agent::Agy.capabilities();
        assert!(agy.osc_7501 && !agy.hooks && !agy.folder_locked_history);
        assert!(agy.removal.is_empty());
    }
}
