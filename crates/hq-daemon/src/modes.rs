//! The terminal modes in effect where a session's catch-up buffer starts. An agent sets
//! its modes once, at startup; when that output has left the buffer, a client attaching
//! later would never see them, so it is sent these first (fix-catch-up-terminal-modes).

use alacritty_terminal::vte::{Params, Parser, Perform};

/// Private modes (DECSET) a viewer needs to show and drive an agent, with their reset
/// state. Synchronized output (2026) is left out on purpose: replaying an update the
/// agent had not finished yet would hold the viewer's screen.
const TRACKED: [(u16, bool); 15] = [
    (1, false),    // application cursor keys
    (7, true),     // autowrap
    (12, false),   // cursor blinking
    (25, true),    // cursor visible
    (47, false),   // alternate screen
    (1047, false), // alternate screen
    (1049, false), // alternate screen, saving the cursor
    (1000, false), // mouse clicks
    (1002, false), // mouse drags
    (1003, false), // all mouse motion
    (1004, false), // focus reports
    (1005, false), // UTF-8 mouse encoding
    (1006, false), // SGR mouse encoding
    (1015, false), // urxvt mouse encoding
    (2004, false), // bracketed paste
];

pub struct Modes {
    parser: Parser,
    state: ModeState,
}

#[derive(Default)]
struct ModeState {
    /// Index into `TRACKED`: whether the mode is set.
    set: [Option<bool>; TRACKED.len()],
    /// The keyboard reports agy asks for, as `CSI = flags u` (kitty) and `CSI > 4 ; n m`
    /// (xterm), for `hq attach` in a terminal that has them.
    kitty_keys: Option<u16>,
    other_keys: Option<u16>,
}

impl Modes {
    pub fn new() -> Modes {
        Modes {
            parser: Parser::new(),
            state: ModeState::default(),
        }
    }

    /// Follows output leaving the catch-up buffer, in order.
    pub fn observe(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.state, bytes);
    }

    /// Whether the observed output left the terminal on its alternate screen, as a full-screen
    /// agent keeps it.
    pub fn alternate_screen(&self) -> bool {
        TRACKED.iter().enumerate().any(|(index, &(mode, _))| {
            matches!(mode, 47 | 1047 | 1049) && self.state.set[index] == Some(true)
        })
    }

    /// The sequences that put a fresh terminal in the observed modes: only modes away
    /// from their reset state.
    pub fn preamble(&self) -> Vec<u8> {
        self.sequences(false)
    }

    /// The sequences that put a terminal already in use in the observed modes, including
    /// those the agent has reset since.
    pub fn restate(&self) -> Vec<u8> {
        self.sequences(true)
    }

    fn sequences(&self, reset_too: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (index, &(mode, reset)) in TRACKED.iter().enumerate() {
            match self.state.set[index] {
                Some(set) if reset_too || set != reset => {
                    let action = if set { 'h' } else { 'l' };
                    bytes.extend(format!("\x1b[?{mode}{action}").into_bytes());
                }
                _ => {}
            }
        }
        if let Some(flags) = self
            .state
            .kitty_keys
            .filter(|&flags| reset_too || flags != 0)
        {
            bytes.extend(format!("\x1b[={flags};1u").into_bytes());
        }
        if let Some(level) = self
            .state
            .other_keys
            .filter(|&level| reset_too || level != 0)
        {
            bytes.extend(format!("\x1b[>4;{level}m").into_bytes());
        }
        bytes
    }
}

impl Perform for ModeState {
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let number = |index: usize| params.iter().nth(index).map_or(0, |param| param[0]);
        match (intermediates, action) {
            // The second number says how: 1, the default, replaces the flags.
            (b"=", 'u') if number(1) <= 1 => self.kitty_keys = Some(number(0)),
            (b">", 'm') if number(0) == 4 => self.other_keys = Some(number(1)),
            _ => {}
        }
        if intermediates != b"?" || !matches!(action, 'h' | 'l') {
            return;
        }
        for param in params.iter() {
            let Some(&mode) = param.first() else {
                continue;
            };
            if action == 'l' && matches!(mode, 47 | 1047 | 1049) {
                for (index, &(tracked, _)) in TRACKED.iter().enumerate() {
                    if matches!(tracked, 47 | 1047 | 1049) {
                        self.set[index] = Some(false);
                    }
                }
            } else if let Some(index) = TRACKED.iter().position(|&(tracked, _)| tracked == mode) {
                self.set[index] = Some(action == 'h');
            }
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        // RIS (ESC c): a full reset puts every mode back.
        if intermediates.is_empty() && byte == b'c' {
            *self = ModeState::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alternate_screen_is_known_until_left() {
        let mut modes = Modes::new();
        assert!(!modes.alternate_screen());
        modes.observe(b"\x1b[?1049h");
        assert!(modes.alternate_screen());
        modes.observe(b"\x1b[?1049l");
        assert!(!modes.alternate_screen(), "left again");
        modes.observe(b"\x1b[?47h");
        assert!(modes.alternate_screen(), "the older form too");
        modes.observe(b"\x1b[?1049l");
        assert!(
            !modes.alternate_screen(),
            "leaving via another alt-screen code clears all alt-screen flags"
        );
    }

    fn preamble_after(chunks: &[&[u8]]) -> String {
        let mut modes = Modes::new();
        for chunk in chunks {
            modes.observe(chunk);
        }
        String::from_utf8(modes.preamble()).unwrap()
    }

    #[test]
    fn modes_away_from_reset_are_replayed_in_a_fixed_order() {
        assert_eq!(
            preamble_after(&[b"\x1b[?2004h\x1b[?1049h\x1b[?1002;1006htext\x1b[?25l"]),
            "\x1b[?25l\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h"
        );
    }

    #[test]
    fn the_last_word_counts_and_resets_are_not_replayed() {
        assert_eq!(
            preamble_after(&[b"\x1b[?1004h\x1b[?1000h", b"\x1b[?1004l\x1b[?7h"]),
            "\x1b[?1000h"
        );
    }

    #[test]
    fn a_sequence_split_across_chunks_still_counts() {
        assert_eq!(preamble_after(&[b"\x1b[?10", b"49h"]), "\x1b[?1049h");
    }

    #[test]
    fn synchronized_updates_and_unknown_modes_are_left_out() {
        assert_eq!(preamble_after(&[b"\x1b[?2026h\x1b[?9999h\x1b[4h"]), "");
    }

    #[test]
    fn keyboard_reports_are_replayed_until_turned_off() {
        assert_eq!(
            preamble_after(&[b"\x1b[>4;2m\x1b[=5;1u\x1b[?u"]),
            "\x1b[=5;1u\x1b[>4;2m"
        );
        assert_eq!(
            preamble_after(&[b"\x1b[>4;2m\x1b[=5;1u\x1b[>4m\x1b[=0u"]),
            ""
        );
        assert_eq!(preamble_after(&[b"\x1b[=5;1u\x1bc"]), "");
    }

    #[test]
    fn restating_includes_modes_the_agent_has_reset() {
        let mut modes = Modes::new();
        modes.observe(b"\x1b[?25l\x1b[?25h\x1b[?2004h\x1b[=5;1u\x1b[=0;1u");
        assert_eq!(
            String::from_utf8(modes.restate()).unwrap(),
            "\x1b[?25h\x1b[?2004h\x1b[=0;1u"
        );
    }

    #[test]
    fn a_full_reset_forgets_earlier_modes() {
        assert_eq!(
            preamble_after(&[b"\x1b[?1049h\x1b[?2004h\x1bc\x1b[?1h"]),
            "\x1b[?1h"
        );
    }
}
