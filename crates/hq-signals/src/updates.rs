//! When an unfinished synchronized update (`CSI ? 2026 h`) ends by itself. The terminal
//! library holds everything after it until the agent ends the update and leaves the limit to
//! the program, so an agent that never does would freeze its terminal
//! (fix-phone-link-and-screen D3).

use std::time::{Duration, Instant};

/// An update is over when nothing has come for this long. Its parts can arrive well apart
/// over a relay, so the limit counts from the last output and not from the start.
const QUIET: Duration = Duration::from_millis(500);
/// The longest an update is held, for an agent that goes on printing.
const HELD_AT_MOST: Duration = Duration::from_secs(5);

/// Follows whether one terminal is inside an update.
#[derive(Debug, Default)]
pub struct UpdateLimit {
    held: Option<Held>,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    since: Instant,
    last_output: Instant,
}

impl UpdateLimit {
    /// Output was fed to the terminal, which is now `inside` an update or not.
    pub fn fed(&mut self, inside: bool, now: Instant) {
        self.held = inside.then(|| Held {
            since: self.held.map_or(now, |held| held.since),
            last_output: now,
        });
    }

    /// When to end the update, if the terminal is inside one.
    pub fn ends(&self) -> Option<Instant> {
        self.held
            .map(|held| (held.last_output + QUIET).min(held.since + HELD_AT_MOST))
    }

    /// Whether the update is over at `now`. The terminal must then end it.
    pub fn over(&mut self, now: Instant) -> bool {
        let over = self.ends().is_some_and(|ends| ends <= now);
        if over {
            self.held = None;
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_ends_after_half_a_second_of_silence() {
        let start = Instant::now();
        let mut limit = UpdateLimit::default();
        assert_eq!(limit.ends(), None);
        limit.fed(true, start);
        let later = start + Duration::from_millis(400);
        limit.fed(true, later);
        assert!(!limit.over(start + QUIET), "output came meanwhile");
        assert!(limit.over(later + QUIET));
        assert_eq!(limit.ends(), None, "ended once");
    }

    #[test]
    fn an_update_that_goes_on_ends_after_five_seconds() {
        let start = Instant::now();
        let mut limit = UpdateLimit::default();
        for tenth in 0..50 {
            let now = start + Duration::from_millis(tenth * 100);
            assert!(!limit.over(now));
            limit.fed(true, now);
        }
        assert!(limit.over(start + HELD_AT_MOST));
    }

    #[test]
    fn a_finished_update_has_no_limit() {
        let mut limit = UpdateLimit::default();
        limit.fed(true, Instant::now());
        limit.fed(false, Instant::now());
        assert_eq!(limit.ends(), None);
    }
}
