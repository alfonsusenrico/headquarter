//! Desktop adapter over `hq_protocol::notifications` (add-notifications D1, D2;
//! add-phone-notifications D2).

use std::time::Instant;

use hq_config::Notifications;
use hq_protocol::SessionInfo;
use hq_protocol::notifications as shared;
pub use hq_protocol::notifications::{Notice, clicked, start_failures};

fn to_shared(settings: Notifications) -> shared::NotifySettings {
    shared::NotifySettings {
        needs_you: settings.needs_you,
        replied: settings.replied,
    }
}

/// The notification for a session that changed from `previous` to `current`, if any.
/// `watched` is true while it is shown in the focused pane of the active window.
pub fn notice(
    previous: Option<&SessionInfo>,
    current: &SessionInfo,
    watched: bool,
    settings: Notifications,
) -> Option<Notice> {
    shared::notice(previous, current, watched, to_shared(settings))
}

/// The "replied" notification for a session whose reply has settled, unless the owner
/// is watching it, it left the sidebar, or replies are turned off.
pub fn replied(current: &SessionInfo, watched: bool, settings: Notifications) -> Option<Notice> {
    shared::replied(current, watched, to_shared(settings))
}

/// Replies waiting to be announced (fix-false-done D1).
#[derive(Debug, Default)]
pub struct PendingReplies(shared::PendingReplies);

impl PendingReplies {
    pub fn track(
        &mut self,
        previous: Option<&SessionInfo>,
        current: &SessionInfo,
        settings: Notifications,
        now: Instant,
    ) {
        self.0.track(previous, current, to_shared(settings), now);
    }

    pub fn due(&mut self, now: Instant) -> Vec<String> {
        self.0.due(now)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
