//! Claude Code's plan limits as its own `/usage` screen shows them, read from the
//! screen's text (`refresh-usage-on-activity` design D2). The layout is an unstable
//! external contract: blocks are found by their headings, unknown lines are skipped, and
//! a screen without any all-models block is an error rather than a guess. Observed with
//! Claude Code 2.1.304 to 2.1.306; 2.1.316 shows no "Current session" (five-hour) block,
//! only the weeks, after the session's own cost and token totals
//! (fix-claude-usage-week-only); 2.1.354 to 2.1.356 add a promotion's label to a heading.
//!
//! ```text
//! Current session
//! ███████▌                     15%used
//! Resets 11:30am (Asia/Jakarta)
//! Current week (all models)
//! █████████████                26%used
//! Resets Oct 24 at 3pm (Asia/Jakarta)
//! Current week (Fable)
//! ...
//! ```

use jiff::{
    SignedDuration, Zoned,
    civil::{Date, Time},
    tz::AmbiguousOffset,
};

use crate::quota::QuotaWindow;

const FIVE_HOURS_MINS: u64 = 5 * 60;
const WEEK_MINS: u64 = 7 * 24 * 60;
/// How many lines below a heading its percentage and reset time are looked for.
const BLOCK_LINES: usize = 4;

/// The windows on a `/usage` screen. Reset times are read as the local time of `now`,
/// which is the zone Claude Code prints them in.
pub fn parse_usage_screen(lines: &[String], now: &Zoned) -> Result<Vec<QuotaWindow>, String> {
    let mut windows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some((minutes, model)) = heading(line.trim()) else {
            continue;
        };
        // A block ends at the next heading, so one never takes another's number.
        let block: Vec<&String> = lines[index + 1..]
            .iter()
            .take(BLOCK_LINES)
            .take_while(|line| heading(line.trim()).is_none())
            .collect();
        let Some(used_percent) = block.iter().find_map(|line| percent_used(line)) else {
            continue;
        };
        let resets_at = block
            .iter()
            .find_map(|line| line.trim().strip_prefix("Resets "))
            .and_then(|text| reset_time(text, now));
        windows.push(QuotaWindow {
            duration_mins: Some(minutes),
            used_percent,
            resets_at,
            model,
        });
    }
    if !windows.iter().any(|window| window.model.is_none()) {
        return Err("Claude Code's /usage screen did not show its limits".to_owned());
    }
    Ok(windows)
}

/// A block heading: the window's length, and its model for a per-model window. Claude Code
/// may add a label to it, such as a promotion's "· Up to 2x", which says nothing here.
fn heading(line: &str) -> Option<(u64, Option<String>)> {
    let line = line.split(" · ").next()?.trim_end();
    if line == "Current session" {
        return Some((FIVE_HOURS_MINS, None));
    }
    let inside = line
        .strip_prefix("Current week (")?
        .strip_suffix(')')?
        .trim();
    if inside.is_empty() {
        return None;
    }
    let model = (inside != "all models").then(|| inside.to_owned());
    Some((WEEK_MINS, model))
}

/// `15` from a bar line ending in "15%used" or "15% used".
fn percent_used(line: &str) -> Option<f64> {
    let at = line.find('%')?;
    if !line[at + 1..].trim_start().starts_with("used") {
        return None;
    }
    let digits: String = line[..at]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// Unix seconds for "11:30am (Asia/Jakarta)" or "Oct 24 at 3pm (Asia/Jakarta)": the
/// next such time from `now`.
fn reset_time(text: &str, now: &Zoned) -> Option<u64> {
    let text = text.split(" (").next()?.trim();
    let (date, time) = match text.split_once(" at ") {
        Some((date, time)) => (Some(date.trim()), time.trim()),
        None => (None, text),
    };
    let time = clock(time)?;
    let local = |day: Date| {
        let at = now
            .time_zone()
            .to_ambiguous_timestamp(day.to_datetime(time));
        match at.offset() {
            AmbiguousOffset::Gap { .. } => None,
            _ => at.earlier().ok(),
        }
    };
    let today = now.date();
    let at = match date {
        None => {
            let at = local(today)?;
            if at < now.timestamp() {
                local(today.tomorrow().ok()?)?
            } else {
                at
            }
        }
        Some(date) => {
            let (month, day) = date.split_once(' ')?;
            let month = month_number(month)?;
            // Claude Code names the year once the reset falls in another one.
            let (day, year) = match day.split_once(',') {
                Some((day, year)) => (day, Some(year.trim().parse::<i16>().ok()?)),
                None => (day, None),
            };
            let day: i8 = day.trim().parse().ok()?;
            if let Some(year) = year {
                let at = local(Date::new(year, month, day).ok()?)?;
                return u64::try_from(at.as_second()).ok();
            }
            let at = local(Date::new(today.year(), month, day).ok()?)?;
            // "Jan 2" read in late December belongs to the next year.
            if now.timestamp().duration_since(at) > SignedDuration::from_hours(24) {
                local(Date::new(today.year() + 1, month, day).ok()?)?
            } else {
                at
            }
        }
    };
    u64::try_from(at.as_second()).ok()
}

/// "11:30am", "3pm", "12am".
fn clock(text: &str) -> Option<Time> {
    let lower = text.to_ascii_lowercase();
    let (digits, afternoon) = if let Some(rest) = lower.strip_suffix("pm") {
        (rest, true)
    } else {
        (lower.strip_suffix("am")?, false)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) => (hour.parse::<i8>().ok()?, minute.parse::<i8>().ok()?),
        None => (digits.parse::<i8>().ok()?, 0),
    };
    if !(1..=12).contains(&hour) {
        return None;
    }
    let hour = match (hour, afternoon) {
        (12, false) => 0,
        (12, true) => 12,
        (hour, true) => hour + 12,
        (hour, false) => hour,
    };
    Time::new(hour, minute, 0, 0).ok()
}

fn month_number(name: &str) -> Option<i8> {
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let name = name.get(..3)?.to_ascii_lowercase();
    months
        .iter()
        .position(|month| *month == name)
        .and_then(|index| i8::try_from(index + 1).ok())
}

#[cfg(test)]
mod tests {

    use super::*;

    /// The layout Claude Code 2.1.306 drew, with the owner's skills and costs replaced.
    const SCREEN: &str = "   Settings  Status   Config   Usage Stats
Session
Total cost:            $0.0000
Current session
███████▌                                          15%used
Resets 11:30am (Asia/Jakarta)
Current week (all models)
█████████████                                     26%used
Resets Oct 24 at 3pm (Asia/Jakarta)
Current week (Fable)
█▌                                                3%used
Resets Oct 24 at 3pm (Asia/Jakarta)
What's contributing to your limits usage?
97%  Placeholder advice line
Skills% of usage
/some-skill3%
Esc to cancel";

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    /// Wednesday 21 October 2026, 08:00 at UTC+7.
    fn now() -> Zoned {
        jiff::civil::date(2026, 10, 21)
            .at(8, 0, 0, 0)
            .in_tz("Asia/Jakarta")
            .unwrap()
    }

    fn at(day: i8, hour: i8, minute: i8) -> u64 {
        u64::try_from(
            jiff::civil::date(2026, 10, day)
                .at(hour, minute, 0, 0)
                .in_tz("Asia/Jakarta")
                .unwrap()
                .timestamp()
                .as_second(),
        )
        .unwrap()
    }

    #[test]
    fn every_block_with_its_reset() {
        let windows = parse_usage_screen(&lines(SCREEN), &now()).unwrap();
        assert_eq!(
            windows,
            vec![
                QuotaWindow {
                    duration_mins: Some(300),
                    used_percent: 15.0,
                    resets_at: Some(at(21, 11, 30)),
                    model: None,
                },
                QuotaWindow {
                    duration_mins: Some(WEEK_MINS),
                    used_percent: 26.0,
                    resets_at: Some(at(24, 15, 0)),
                    model: None,
                },
                QuotaWindow {
                    duration_mins: Some(WEEK_MINS),
                    used_percent: 3.0,
                    resets_at: Some(at(24, 15, 0)),
                    model: Some("Fable".into()),
                },
            ],
            "the advice line's 97% is not a window"
        );
    }

    #[test]
    fn reset_times_across_dst_skip_a_gap_and_use_the_first_repeated_time() {
        let spring = "2026-03-08T00:00-05:00[America/New_York]".parse().unwrap();
        assert_eq!(reset_time("2:30am", &spring), None);

        let fall = "2026-11-01T00:00-04:00[America/New_York]".parse().unwrap();
        let first = "2026-11-01T05:30:00Z".parse::<jiff::Timestamp>().unwrap();
        assert_eq!(reset_time("1:30am", &fall), Some(first.as_second() as u64));
    }

    #[test]
    fn a_time_already_passed_today_is_tomorrow() {
        assert_eq!(
            reset_time("7:15am (Asia/Jakarta)", &now()),
            Some(at(22, 7, 15))
        );
        assert_eq!(reset_time("12am", &now()), Some(at(22, 0, 0)));
        assert_eq!(reset_time("12pm", &now()), Some(at(21, 12, 0)));
    }

    /// Claude Code 2.1.358 on 2026-12-29: "Resets Jan 2, 2027 at 3pm (Asia/Jakarta) · day 3
    /// of 7" for the week, and without the day count for Fable's.
    #[test]
    fn a_reset_in_the_next_year_names_it() {
        let december = jiff::civil::date(2026, 12, 29)
            .at(10, 21, 0, 0)
            .in_tz("Asia/Jakarta")
            .unwrap();
        let expected = jiff::civil::date(2027, 1, 2)
            .at(15, 0, 0, 0)
            .in_tz("Asia/Jakarta")
            .unwrap();
        let expected = u64::try_from(expected.timestamp().as_second()).ok();
        for text in [
            "Jan 2, 2027 at 3pm (Asia/Jakarta) · day 3 of 7",
            "Jan 2, 2027 at 3pm (Asia/Jakarta)",
            "Jan 2 at 3pm (Asia/Jakarta)",
        ] {
            assert_eq!(reset_time(text, &december), expected, "{text}");
        }
        assert_eq!(reset_time("Jan 2, soon at 3pm", &december), None);
    }

    /// Claude Code 2.1.316's Usage tab, as observed 2026-11-02 (text only, no five-hour block).
    const SCREEN_2_1_316: &str = "Settings Status Config Usage Stats
Session
Total cost: $0.0000
Usage: 0 input, 0 output, 0 cache read, 0 cache write
Current week (all models)
███ 6% used
Resets Nov 7 at 3pm (Asia/Jakarta)
What's contributing to your usage?
Approximate · sessions on this machine only
Current week (Fable)
 0% used
Resets Nov 7 at 3pm (Asia/Jakarta)
Usage credits
Usage credits are off · /usage-credits to turn them on
Esc to cancel";

    #[test]
    fn a_screen_with_only_the_weeks_reads() {
        let windows = parse_usage_screen(&lines(SCREEN_2_1_316), &now()).unwrap();
        let read: Vec<(Option<u64>, f64, Option<&str>)> = windows
            .iter()
            .map(|window| {
                (
                    window.duration_mins,
                    window.used_percent,
                    window.model.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                (Some(WEEK_MINS), 6.0, None),
                (Some(WEEK_MINS), 0.0, Some("Fable"))
            ]
        );
        assert!(windows.iter().all(|window| window.resets_at.is_some()));
    }

    /// Claude Code 2.1.356's Usage tab during a promotion, as observed 2026-12-23 (text only).
    const SCREEN_2_1_356: &str = "Settings Status Config Usage Stats
Session
Estimated cost: $0.0000
Usage: 0 input, 0 output, 0 cache read, 0 cache write
Current week (all models) · Up to 2x
████████████████████████▌ ┃                       49%used
Resets Dec 26 at 3pm (Asia/Jakarta) · day 4 of 7
Up to 2x usage until Jan 3, 4pm PT · Terms apply: clau.de/2x-terms
Current week (Fable)
██████████████            ┃                       28%used
Resets Dec 26 at 3pm (Asia/Jakarta)
What's contributing to your usage?
Approximate · sessions on this computer only
Usage credits are off · /usage-credits to turn them on
Esc to close";

    #[test]
    fn a_label_after_a_heading_is_ignored() {
        let windows = parse_usage_screen(&lines(SCREEN_2_1_356), &now()).unwrap();
        let resets_at = jiff::civil::date(2026, 12, 26)
            .at(15, 0, 0, 0)
            .in_tz("Asia/Jakarta")
            .unwrap()
            .timestamp()
            .as_second();
        let week = |used_percent, model: Option<&str>| QuotaWindow {
            duration_mins: Some(WEEK_MINS),
            used_percent,
            resets_at: u64::try_from(resets_at).ok(),
            model: model.map(str::to_owned),
        };
        assert_eq!(windows, [week(49.0, None), week(28.0, Some("Fable"))]);

        let session = "Current session · Up to 2x\n██ 15%used\nResets 11:30am";
        let windows = parse_usage_screen(&lines(session), &now()).unwrap();
        assert_eq!(windows[0].duration_mins, Some(FIVE_HOURS_MINS));
    }

    #[test]
    fn missing_blocks_or_garbage_are_errors() {
        let only_session = "Current session\n██ 15%used\nResets 11:30am";
        assert!(
            parse_usage_screen(&lines(only_session), &now()).is_ok(),
            "one all-models window is enough"
        );
        let only_a_model = "Current week (Fable)\n██ 3%used";
        assert!(parse_usage_screen(&lines(only_a_model), &now()).is_err());
        assert!(parse_usage_screen(&lines("Loading…"), &now()).is_err());
        assert_eq!(reset_time("soon", &now()), None);
        assert_eq!(reset_time("Smarch 3 at 3pm", &now()), None);
    }

    #[test]
    fn a_block_without_a_reset_keeps_its_number() {
        let screen = "Current session\n██ 15% used\nCurrent week (all models)\n██ 26%used";
        let windows = parse_usage_screen(&lines(screen), &now()).unwrap();
        assert_eq!(windows[0].used_percent, 15.0);
        assert_eq!(windows[1].resets_at, None);
    }
}
