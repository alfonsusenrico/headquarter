//! Antigravity CLI: passes a per-session `statusLine` via `--settings` (agy 1.5+, never
//! saved to disk) for header details, live background subagents/tasks, conversation id,
//! and live quota pushes, chaining the owner's own status line when configured. Turn
//! status itself still comes from OSC 7501; output activity is the fallback until the
//! first such report.

use std::path::Path;

use serde_json::{Value, json};

use super::{Conversation, LaunchContext, LaunchSpec, OwnerSettings, shell_quote};
use crate::event::NeedsReason;
use crate::paths;
use crate::scanner::ProgramStatus;

/// agy 1.4.7 ends a turn that leaves an artifact to review with `blocked`, kind permission,
/// and the message "Approve plan", though its prompt is ready and the review is optional
/// (fix-agy-artifact-review). The message is base64 and compared as sent.
const ARTIFACT_REVIEW: &str = "QXBwcm92ZSBwbGFu";

/// The owner's existing agy `statusLine` configuration, read-only so Headquarter chains it
/// and keeps its stacking and padding behaviour intact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgyStatusLine {
    pub command: String,
    pub stack_with_default: bool,
    pub padding: Option<u64>,
}

/// Whether `status` is agy's artifact review rather than a wait for the owner.
pub fn is_artifact_review(status: &ProgramStatus) -> bool {
    status.kind == Some(NeedsReason::Permission)
        && status
            .message
            .as_ref()
            .is_some_and(|message| message.0 == ARTIFACT_REVIEW)
}

/// Reads the owner's active agy status line configuration from project settings then user
/// settings, read-only. Returns `None` when none is set or the owner disabled it
/// (`enabled: false`).
pub fn owner_status_line(cwd: &Path) -> Option<AgyStatusLine> {
    let mut candidates = vec![cwd.join(".agents").join("settings.json")];
    if let Some(dir) = paths::agy_dir() {
        candidates.push(dir.join("settings.json"));
    }
    candidates
        .iter()
        .find_map(|path| status_line_from(&std::fs::read_to_string(path).ok()?))
}

fn status_line_from(settings: &str) -> Option<AgyStatusLine> {
    let value: Value = serde_json::from_str(settings).ok()?;
    let block = value.get("statusLine")?.as_object()?;
    if block.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let command = block
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty())?
        .to_owned();
    let stack_with_default = block
        .get("stack_with_default")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let padding = block.get("padding").and_then(Value::as_u64);
    Some(AgyStatusLine {
        command,
        stack_with_default,
        padding,
    })
}

/// agy has no conversation picker, so resuming without a known id starts a new
/// conversation in the folder. Per-session `--settings` injects Headquarter's statusLine
/// collector without modifying `~/.gemini/antigravity-cli/settings.json`.
pub fn launch_spec(ctx: &LaunchContext<'_>, owner: &OwnerSettings) -> LaunchSpec {
    let exe = shell_quote(&ctx.helper_exe.to_string_lossy());
    let mut status_line = format!(
        "{exe} hook-statusline --agent agy --socket {}",
        shell_quote(&ctx.hook_socket.to_string_lossy())
    );
    let (stack_with_default, padding) = match &owner.agy_status_line {
        Some(existing) => {
            status_line.push_str(" --chain ");
            status_line.push_str(&shell_quote(&existing.command));
            (existing.stack_with_default, existing.padding)
        }
        None => (true, Some(0)),
    };

    let mut sl = serde_json::Map::new();
    sl.insert("type".to_owned(), json!("command"));
    sl.insert("command".to_owned(), json!(status_line));
    sl.insert("enabled".to_owned(), json!(true));
    sl.insert("stack_with_default".to_owned(), json!(stack_with_default));
    if let Some(padding) = padding {
        sl.insert("padding".to_owned(), json!(padding));
    }
    let settings = json!({ "statusLine": Value::Object(sl) });

    let mut args = match ctx.conversation {
        Conversation::Resume(Some(id)) => vec!["--conversation".to_owned(), id.to_owned()],
        Conversation::Resume(None) | Conversation::New { .. } => Vec::new(),
    };
    args.push("--settings".to_owned());
    args.push(settings.to_string());

    LaunchSpec {
        program: "agy".to_owned(),
        args,
        structured: false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn spec_for(owner: &OwnerSettings, conversation: Conversation<'_>) -> LaunchSpec {
        let exe = PathBuf::from("/opt/hq/hq");
        let socket = PathBuf::from("/tmp/hq.sock");
        launch_spec(
            &LaunchContext {
                helper_exe: &exe,
                hook_socket: &socket,
                conversation,
                background: None,
            },
            owner,
        )
    }

    #[test]
    fn launches_with_stacked_status_line_when_owner_has_none() {
        let spec = spec_for(
            &OwnerSettings::default(),
            Conversation::New { id: "unused" },
        );
        assert_eq!(spec.program, "agy");
        assert!(!spec.structured);
        assert_eq!(spec.args[0], "--settings");
        let settings: Value = serde_json::from_str(&spec.args[1]).unwrap();
        assert_eq!(settings["statusLine"]["type"], "command");
        assert_eq!(settings["statusLine"]["enabled"], true);
        assert_eq!(settings["statusLine"]["stack_with_default"], true);
        assert_eq!(settings["statusLine"]["padding"], 0);
        assert_eq!(
            settings["statusLine"]["command"],
            "'/opt/hq/hq' hook-statusline --agent agy --socket '/tmp/hq.sock'"
        );
    }

    #[test]
    fn resume_known_conversation_chains_owner_status_line() {
        let owner = OwnerSettings {
            agy_status_line: Some(AgyStatusLine {
                command: "sh ~/.gemini/status.sh 'a'".into(),
                stack_with_default: false,
                padding: Some(1),
            }),
            ..OwnerSettings::default()
        };
        let spec = spec_for(&owner, Conversation::Resume(Some("c1")));
        assert_eq!(spec.args[0], "--conversation");
        assert_eq!(spec.args[1], "c1");
        assert_eq!(spec.args[2], "--settings");
        let settings: Value = serde_json::from_str(&spec.args[3]).unwrap();
        assert_eq!(settings["statusLine"]["stack_with_default"], false);
        assert_eq!(settings["statusLine"]["padding"], 1);
        assert_eq!(
            settings["statusLine"]["command"],
            r#"'/opt/hq/hq' hook-statusline --agent agy --socket '/tmp/hq.sock' --chain 'sh ~/.gemini/status.sh '\''a'\'''"#
        );

        let fresh = spec_for(&OwnerSettings::default(), Conversation::Resume(None));
        assert_eq!(fresh.args[0], "--settings");
    }

    #[test]
    fn parses_owner_status_line_and_skips_disabled() {
        assert_eq!(
            status_line_from(
                r#"{"statusLine":{"command":"echo ok","stack_with_default":true,"padding":2}}"#
            ),
            Some(AgyStatusLine {
                command: "echo ok".into(),
                stack_with_default: true,
                padding: Some(2),
            })
        );
        assert_eq!(
            status_line_from(r#"{"statusLine":{"command":"echo ok","enabled":false}}"#),
            None
        );
        assert_eq!(
            status_line_from(r#"{"statusLine":{"command":"   "}}"#),
            None
        );
    }
}
