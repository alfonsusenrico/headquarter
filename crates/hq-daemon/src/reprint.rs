//! Finds an agent printing its whole conversation again after a size change
//! (fix-agy-reprint-on-open D3). agy erases the screen and the scrollback and prints every
//! line; forwarded as it comes, the chat scrolls past on each open and takes seconds over
//! a relay. The session keeps such a reprint to itself and sends the finished screen.

use std::time::{Duration, Instant};

/// How long after a size change an erased scrollback still counts as its answer. agy waits
/// 150 ms before it prints; a busy agent takes longer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
/// A pause this long ends a reprint once the conversation is back.
const SETTLED_AFTER: Duration = Duration::from_millis(100);
/// Until it is back, a longer pause: agy erases first and then lays out the whole chat,
/// 20 ms for 500 lines (2026-12-29), and viewers must not be sent the blank in between.
const BLANK_FOR: Duration = Duration::from_millis(500);
/// The longest a reprint is kept once the conversation is back, for an agent that goes on
/// printing.
const PRINTS_FOR: Duration = Duration::from_secs(1);
/// The longest it is kept at all.
const KEPT_AT_MOST: Duration = Duration::from_secs(2);
/// The longest unfinished escape sequence remembered between two reads.
const CARRY_MAX: usize = 64;
/// How far before the scrollback's erase the screen's own erase may start and still be
/// part of it, so viewers are not left blank in between.
const ERASE_SPAN: usize = 16;

#[derive(Default)]
pub struct Reprint {
    expected_until: Option<Instant>,
    kept: Option<Kept>,
    /// An escape sequence cut by the end of the last read.
    carry: Vec<u8>,
    generation: u64,
}

struct Kept {
    since: Instant,
    last_output: Instant,
    /// When the conversation was back, as far as the scrollback tells.
    back_since: Option<Instant>,
}

/// What to do with a part of the agent's output, in order.
#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// Forward it to viewers.
    Show(&'a [u8]),
    /// A reprint starts here.
    Begin,
    /// Part of the reprint: only the host's own terminal gets it.
    Keep(&'a [u8]),
    /// A question in the reprint for viewers' terminals to answer now. agy asks for the
    /// keyboard mode each time. The host's own terminal gets it with what is kept.
    Ask(Vec<u8>),
    /// Send viewers the screen as it is now, then these bytes, which the host's terminal
    /// already has.
    Finish(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    EraseScreen,
    EraseScrollback,
    /// The agent waits for an answer that does not depend on what the screen shows.
    Question,
    /// It asks where the cursor is, or leaves the normal screen: viewers must have the
    /// screen first.
    Direct,
}

impl Reprint {
    /// The agent's terminal changed size: it may answer with a reprint.
    pub fn expect(&mut self, now: Instant) {
        self.expected_until = Some(now + ANSWERS_WITHIN);
    }

    pub fn keeping(&self) -> bool {
        self.kept.is_some()
    }

    /// Names the reprint being kept, so a timer ends only its own.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How long until reprint `generation` is over, zero when it is; `None` when it is no
    /// longer kept.
    pub fn time_left(&self, generation: u64, now: Instant) -> Option<Duration> {
        let kept = self
            .kept
            .as_ref()
            .filter(|_| self.generation == generation)?;
        let end = match kept.back_since {
            Some(back) => (kept.last_output + SETTLED_AFTER).min(back + PRINTS_FOR),
            None => kept.last_output + BLANK_FOR,
        }
        .min(kept.since + KEPT_AT_MOST);
        Some(end.saturating_duration_since(now))
    }

    /// The conversation being printed again is long enough to scroll again, as it did before
    /// the erase, or it never was.
    pub fn conversation_back(&mut self, now: Instant) {
        if let Some(kept) = &mut self.kept {
            kept.back_since.get_or_insert(now);
        }
    }

    pub fn end(&mut self) {
        self.kept = None;
    }

    pub fn split<'a>(&mut self, bytes: &'a [u8], now: Instant) -> Vec<Part<'a>> {
        if self.expected_until.is_some_and(|until| now > until) {
            self.expected_until = None;
        }
        if self.expected_until.is_none() && self.kept.is_none() {
            self.carry.clear();
            return vec![Part::Show(bytes)];
        }
        let carried = self.carry.len();
        let mut joined = std::mem::take(&mut self.carry);
        joined.extend_from_slice(bytes);
        let (marks, unfinished) = marks(&joined);

        let mut parts = Vec::new();
        let mut done = 0;
        let mut screen_erased = None;
        for (at, end, mark) in marks {
            let start = at.saturating_sub(carried);
            match mark {
                Mark::EraseScreen => screen_erased = Some(at),
                Mark::EraseScrollback if self.kept.is_none() && self.expected_until.is_some() => {
                    let start = screen_erased
                        .filter(|erased| at - erased <= ERASE_SPAN)
                        .map_or(start, |erased| erased.saturating_sub(carried))
                        .max(done);
                    if start > done {
                        parts.push(Part::Show(&bytes[done..start]));
                    }
                    parts.push(Part::Begin);
                    done = start;
                    self.generation += 1;
                    self.kept = Some(Kept {
                        since: now,
                        last_output: now,
                        back_since: None,
                    });
                }
                Mark::Question if self.kept.is_some() => {
                    parts.push(Part::Ask(joined[at..end].to_vec()));
                }
                Mark::Direct if self.kept.is_some() => {
                    if start > done {
                        parts.push(Part::Keep(&bytes[done..start]));
                    }
                    parts.push(Part::Finish(joined[at.min(carried)..carried].to_vec()));
                    done = start;
                    self.kept = None;
                    self.expected_until = None;
                }
                // Another size change during the reprint: it starts over.
                Mark::EraseScrollback => {
                    if let Some(kept) = &mut self.kept {
                        kept.back_since = None;
                    }
                }
                Mark::Question | Mark::Direct => {}
            }
        }
        if done < bytes.len() {
            let rest = &bytes[done..];
            parts.push(if self.kept.is_some() {
                Part::Keep(rest)
            } else {
                Part::Show(rest)
            });
        }
        if let Some(kept) = &mut self.kept {
            kept.last_output = now;
        }
        if joined.len() - unfinished <= CARRY_MAX {
            self.carry = joined.split_off(unfinished);
        }
        parts
    }
}

/// The sequences in `bytes` that matter here, with where each starts and ends, and where an
/// unfinished sequence at the end starts (the length when there is none).
fn marks(bytes: &[u8]) -> (Vec<(usize, usize, Mark)>, usize) {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(escape) = bytes[at..].iter().position(|&byte| byte == 0x1b) {
        let start = at + escape;
        let Some(&kind) = bytes.get(start + 1) else {
            return (found, start);
        };
        let body = &bytes[start + 2..];
        let end = match kind {
            b'[' => body.iter().position(|byte| !(0x20..=0x3f).contains(byte)),
            // Ended by BEL, or by `ESC \`.
            b']' => body.iter().enumerate().position(|(index, byte)| {
                *byte == 0x07 || (*byte == b'\\' && index > 0 && body[index - 1] == 0x1b)
            }),
            _ => {
                at = start + 1;
                continue;
            }
        };
        let Some(end) = end else {
            return (found, start);
        };
        let mark = if kind == b'[' {
            csi_mark(&body[..end], body[end])
        } else {
            // `OSC 11 ; ?` and the like ask for a colour.
            let text = body[..end].strip_suffix(b"\x1b").unwrap_or(&body[..end]);
            text.ends_with(b";?").then_some(Mark::Question)
        };
        at = start + 2 + end + 1;
        if let Some(mark) = mark {
            found.push((start, at, mark));
        }
    }
    (found, bytes.len())
}

fn csi_mark(params: &[u8], last: u8) -> Option<Mark> {
    match (params, last) {
        (b"2", b'J') => Some(Mark::EraseScreen),
        (b"3", b'J') => Some(Mark::EraseScrollback),
        (b"6" | b"?6", b'n') => Some(Mark::Direct),
        // Status, device attributes, mode, keyboard and version.
        (_, b'n' | b'c') => Some(Mark::Question),
        (_, b'p') if params.ends_with(b"$") => Some(Mark::Question),
        (b"?", b'u') => Some(Mark::Question),
        (_, b'q') if params.starts_with(b">") => Some(Mark::Question),
        (b"?47" | b"?1047" | b"?1049", b'h') => Some(Mark::Direct),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expecting(now: Instant) -> Reprint {
        let mut reprint = Reprint::default();
        reprint.expect(now);
        reprint
    }

    #[test]
    fn output_is_shown_unless_a_size_change_was_answered() {
        let now = Instant::now();
        let clear = b"\x1b[2J\x1b[3J\x1b[Hchat";
        assert_eq!(
            Reprint::default().split(clear, now),
            vec![Part::Show(clear)]
        );
        let mut late = expecting(now);
        assert_eq!(
            late.split(clear, now + Duration::from_secs(3)),
            vec![Part::Show(clear)]
        );
        // An agent repainting in place is never held back.
        let in_place = b"\x1b[2J\x1b[Hscreen";
        assert_eq!(
            expecting(now).split(in_place, now),
            vec![Part::Show(in_place)]
        );
    }

    #[test]
    fn a_reprint_is_kept_from_its_erase_until_it_pauses() {
        let now = Instant::now();
        let mut reprint = expecting(now);
        assert_eq!(
            reprint.split(b"tail\r\x1b[m\x1b[2J\x1b[3J\x1b[Hone", now),
            vec![
                Part::Show(b"tail\r\x1b[m"),
                Part::Begin,
                Part::Keep(b"\x1b[2J\x1b[3J\x1b[Hone")
            ]
        );
        let generation = reprint.generation();
        let later = now + Duration::from_millis(40);
        assert_eq!(reprint.split(b"two", later), vec![Part::Keep(b"two")]);
        assert_eq!(
            reprint.time_left(generation, later),
            Some(BLANK_FOR),
            "the agent is still laying the conversation out"
        );
        reprint.conversation_back(later);
        assert_eq!(reprint.time_left(generation, later), Some(SETTLED_AFTER));
        assert_eq!(
            reprint.time_left(generation, later + SETTLED_AFTER),
            Some(Duration::ZERO)
        );
        reprint.end();
        assert_eq!(reprint.time_left(generation, later), None);
    }

    #[test]
    fn output_that_never_pauses_is_shown_in_time() {
        for back in [true, false] {
            let now = Instant::now();
            let mut reprint = expecting(now);
            reprint.split(b"\x1b[3J", now);
            if back {
                reprint.conversation_back(now);
            }
            let limit = if back { PRINTS_FOR } else { KEPT_AT_MOST };
            let mut at = now;
            while at < now + limit {
                reprint.split(b"more", at);
                assert_ne!(
                    reprint.time_left(reprint.generation(), at),
                    Some(Duration::ZERO)
                );
                at += Duration::from_millis(10);
            }
            assert_eq!(
                reprint.time_left(reprint.generation(), at),
                Some(Duration::ZERO)
            );
        }
    }

    #[test]
    fn a_second_erase_starts_the_reprint_over() {
        let now = Instant::now();
        let mut reprint = expecting(now);
        reprint.split(b"\x1b[3Jone", now);
        reprint.conversation_back(now);
        reprint.split(b"\x1b[3J", now);
        assert_eq!(
            reprint.time_left(reprint.generation(), now),
            Some(BLANK_FOR)
        );
    }

    #[test]
    fn an_erase_cut_between_two_reads_is_found() {
        let now = Instant::now();
        let erase = b"\x1b[3J";
        for cut in 1..erase.len() {
            let mut reprint = expecting(now);
            assert_eq!(
                reprint.split(&erase[..cut], now),
                vec![Part::Show(&erase[..cut])]
            );
            assert_eq!(
                reprint.split(&erase[cut..], now),
                vec![Part::Begin, Part::Keep(&erase[cut..])],
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn a_question_is_passed_on_while_the_reprint_is_kept() {
        let now = Instant::now();
        let questions: [&[u8]; 8] = [
            b"\x1b[?u",
            b"\x1b[5n",
            b"\x1b[c",
            b"\x1b[>0c",
            b"\x1b[?2026$p",
            b"\x1b[>q",
            b"\x1b]11;?\x07",
            b"\x1b]11;?\x1b\\",
        ];
        for question in questions {
            let chunk = [b"\x1b[3Jone", question, b"two"].concat();
            // Whole, and cut anywhere inside the question.
            for cut in 8..8 + question.len() {
                let mut reprint = expecting(now);
                let mut parts = reprint.split(&chunk[..cut], now);
                parts.extend(reprint.split(&chunk[cut..], now));
                let asked: Vec<_> = parts
                    .iter()
                    .filter(|part| matches!(part, Part::Ask(_)))
                    .collect();
                assert_eq!(asked, [&Part::Ask(question.to_vec())], "cut at {cut}");
                assert!(reprint.keeping());
            }
        }
        // Styles, cursor shapes, keyboard modes and links are not questions.
        let output =
            b"\x1b[3J\x1b[1;31m\x1b[2 q\x1b[>4;2m\x1b[=5;1u\x1b]8;;https://a.b/?\x07x\x1b(B";
        assert_eq!(
            expecting(now).split(output, now),
            vec![Part::Begin, Part::Keep(output)]
        );
    }

    #[test]
    fn the_cursors_place_and_a_full_screen_end_the_reprint() {
        let now = Instant::now();
        for direct in [b"\x1b[6n".as_slice(), b"\x1b[?1049h"] {
            let mut reprint = expecting(now);
            let chunk = [b"\x1b[3Jone", direct, b"two"].concat();
            let tail = [direct, b"two"].concat();
            assert_eq!(
                reprint.split(&chunk, now),
                vec![
                    Part::Begin,
                    Part::Keep(b"\x1b[3Jone"),
                    Part::Finish(Vec::new()),
                    Part::Show(&tail)
                ]
            );
            assert!(!reprint.keeping());
        }
    }

    #[test]
    fn a_cursor_question_cut_between_two_reads_arrives_whole() {
        let now = Instant::now();
        let mut reprint = expecting(now);
        reprint.split(b"\x1b[3Jone\x1b[6", now);
        assert_eq!(
            reprint.split(b"ntwo", now),
            vec![Part::Finish(b"\x1b[6".to_vec()), Part::Show(b"ntwo")]
        );
    }
}
