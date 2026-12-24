//! A time in words, at the start of a to-do: `tomorrow 9am`, `in 2h`,
//! `fri 14:30`, `2026-12-28 09:00`. Only words that are a time whole are
//! taken as one; anything else is the to-do's own text.

use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::{Span, Timestamp, Unit, Zoned};

/// When a day named without a time of day is due.
const MORNING: Time = Time::constant(9, 0, 0, 0);
/// When `tonight` is.
const EVENING: Time = Time::constant(20, 0, 0, 0);

/// The forms a time can take, for whoever wrote one that is none.
pub const FORMS: &str = "in 2h, 5pm, tomorrow 9am, fri 14:30, next week, 2026-12-28 09:00";

/// The words of a text, each with where it ends.
struct Words<'a> {
    all: Vec<(&'a str, usize)>,
}

impl<'a> Words<'a> {
    fn of(text: &'a str) -> Self {
        let mut all = Vec::new();
        let mut at = 0;
        while let Some(skip) = text[at..].find(|c: char| !c.is_whitespace()) {
            let from = at + skip;
            let end = text[from..].find(char::is_whitespace).map_or(text.len(), |n| from + n);
            all.push((&text[from..end], end));
            at = end;
        }
        Self { all }
    }

    /// Word `i` in lowercase, without the `,` or `:` that ends a time.
    fn low(&self, i: usize) -> String {
        self.all
            .get(i)
            .map(|(w, _)| w.trim_end_matches([',', ':']).to_lowercase())
            .unwrap_or_default()
    }
}

/// The time `text` starts with, if it does, and the rest of it, trimmed.
/// `now` says the day and the time zone.
pub fn take<'a>(text: &'a str, now: &Zoned) -> (Option<Timestamp>, &'a str) {
    let words = Words::of(text);
    match at_start(&words, now) {
        Some((at, n)) => (Some(at), text[words.all[n - 1].1..].trim()),
        None => (None, text.trim()),
    }
}

/// `text`, all of it, as a time.
pub fn whole(text: &str, now: &Zoned) -> Option<Timestamp> {
    match take(text, now) {
        (Some(at), "") => Some(at),
        _ => None,
    }
}

/// The time the words start with, and how many of them say it.
fn at_start(w: &Words, now: &Zoned) -> Option<(Timestamp, usize)> {
    let first = w.low(0);
    // One word that is a moment by itself, as an agent writes it.
    let raw = w.all.first()?.0;
    if let Ok(t) = raw.parse::<Timestamp>() {
        return Some((t, 1));
    }
    if raw.contains('T')
        && let Ok(d) = raw.parse::<DateTime>()
    {
        return Some((d.to_zoned(now.time_zone().clone()).ok()?.timestamp(), 1));
    }
    if first == "in" {
        return ahead(w, now);
    }
    // A day, then maybe a time of it.
    if let Some((date, n)) = day(w, 0, now) {
        if let Some((time, m)) = clock(w, n) {
            return Some((on(date, time, now)?, n + m));
        }
        let at = match first.as_str() {
            "today" => now.timestamp(),
            "tonight" => on(date, EVENING, now)?,
            _ => on(date, MORNING, now)?,
        };
        return Some((at, n));
    }
    // A time, then maybe its day; with none, the next time it is that.
    let (time, n) = clock(w, 0)?;
    if let Some((date, m)) = day(w, n, now) {
        return Some((on(date, time, now)?, n + m));
    }
    let today = on(now.date(), time, now)?;
    let at = if today > now.timestamp() {
        today
    } else {
        on(now.date().tomorrow().ok()?, time, now)?
    };
    Some((at, n))
}

fn on(date: Date, time: Time, now: &Zoned) -> Option<Timestamp> {
    let z = date.to_datetime(time).to_zoned(now.time_zone().clone()).ok()?;
    Some(z.timestamp())
}

/// `in 2h`, `in 1h30m`, `in 3 days`, `in an hour`.
fn ahead(w: &Words, now: &Zoned) -> Option<(Timestamp, usize)> {
    let much = w.low(1);
    if let Some(d) = rl_core::time::parse_duration(&much) {
        return Some((now.timestamp().checked_add(d).ok()?, 2));
    }
    let n: i64 = match much.as_str() {
        "a" | "an" => 1,
        n => n.parse().ok().filter(|n| (1..=10_000).contains(n))?,
    };
    let span = match w.low(2).as_str() {
        "m" | "min" | "mins" | "minute" | "minutes" => Span::new().minutes(n),
        "h" | "hr" | "hrs" | "hour" | "hours" => Span::new().hours(n),
        "d" | "day" | "days" => Span::new().days(n),
        "w" | "week" | "weeks" => Span::new().weeks(n),
        _ => return None,
    };
    Some((now.checked_add(span).ok()?.timestamp(), 3))
}

/// The day word `i` names (`tomorrow`, `on friday`, `next week`,
/// `2026-12-28`), and how many words say it. A weekday is the next one,
/// never today.
fn day(w: &Words, i: usize, now: &Zoned) -> Option<(Date, usize)> {
    let today = now.date();
    let word = w.low(i);
    match word.as_str() {
        "today" | "tonight" => return Some((today, 1)),
        "tomorrow" => return Some((today.tomorrow().ok()?, 1)),
        "next" if w.low(i + 1) == "week" => return Some((today.nth_weekday(1, Weekday::Monday).ok()?, 2)),
        "on" | "next" => {
            let d = weekday(&w.low(i + 1))?;
            return Some((today.nth_weekday(1, d).ok()?, 2));
        }
        _ => {}
    }
    if let Some(d) = weekday(&word) {
        return Some((today.nth_weekday(1, d).ok()?, 1));
    }
    let iso = word.len() == 10 && word.bytes().filter(|b| *b == b'-').count() == 2;
    iso.then(|| word.parse::<Date>().ok()).flatten().map(|d| (d, 1))
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "mon" | "monday" => Weekday::Monday,
        "tue" | "tues" | "tuesday" => Weekday::Tuesday,
        "wed" | "wednesday" => Weekday::Wednesday,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thursday,
        "fri" | "friday" => Weekday::Friday,
        "sat" | "saturday" => Weekday::Saturday,
        "sun" | "sunday" => Weekday::Sunday,
        _ => return None,
    })
}

/// The time of day at word `i` (`9am`, `9:30pm`, `14:30`, `noon`, `at 9`),
/// and how many words say it. A bare number is one only after `at`.
fn clock(w: &Words, i: usize) -> Option<(Time, usize)> {
    if w.low(i) == "at" {
        let word = w.low(i + 1);
        return time(&word)
            .or_else(|| Time::new(word.parse().ok()?, 0, 0, 0).ok())
            .map(|t| (t, 2));
    }
    time(&w.low(i)).map(|t| (t, 1))
}

fn time(word: &str) -> Option<Time> {
    if word == "noon" {
        return Some(Time::constant(12, 0, 0, 0));
    }
    let (digits, half) = match word.strip_suffix("am") {
        Some(d) => (d, Some(0)),
        None => match word.strip_suffix("pm") {
            Some(d) => (d, Some(12)),
            None => (word, None),
        },
    };
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m.parse::<i8>().ok()?),
        Some(_) => return None,
        None if half.is_some() => (digits, 0),
        None => return None,
    };
    let h: i8 = h.parse().ok()?;
    let h = match half {
        Some(add) if (1..=12).contains(&h) => h % 12 + add,
        Some(_) => return None,
        None => h,
    };
    Time::new(h, m, 0, 0).ok()
}

/// A time to come in the words a list has room for: `today 17:00`,
/// `tomorrow 09:00`, `Mon 09:00`, `28 Dec 09:00`; past, how long: `due 2h`.
pub fn say(at: Timestamp, now: &Zoned) -> String {
    if at <= now.timestamp() {
        let ago = now.timestamp().duration_since(at).as_secs();
        return match ago {
            s if s < 60 => "due now".into(),
            _ => format!("due {}", rl_core::time::fmt_age(at, now.timestamp())),
        };
    }
    let z = at.to_zoned(now.time_zone().clone());
    let days = now
        .date()
        .until((Unit::Day, z.date()))
        .map_or(i32::MAX, |s| s.get_days());
    let how = match days {
        0 => "today %H:%M",
        1 => "tomorrow %H:%M",
        2..=6 => "%a %H:%M",
        _ if z.year() == now.year() => "%-d %b %H:%M",
        _ => "%-d %b %Y",
    };
    z.strftime(how).to_string()
}

/// `at` as `take` reads it back, to be edited: `2026-12-28 09:00`.
pub fn editable(at: Timestamp, now: &Zoned) -> String {
    at.to_zoned(now.time_zone().clone())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Thursday, 16:30 in Zurich.
    fn now() -> Zoned {
        "2026-12-24T16:30:00+01:00[Europe/Zurich]".parse().unwrap()
    }

    fn read(text: &str) -> (Option<String>, &str) {
        let (at, rest) = take(text, &now());
        (at.map(|t| editable(t, &now())), rest)
    }

    #[test]
    fn a_time_at_the_start_is_taken_and_the_rest_is_the_text() {
        for (text, at) in [
            ("in 2h", "2026-12-24 18:30"),
            ("in 1h30m", "2026-12-24 18:00"),
            ("in 45 minutes", "2026-12-24 17:15"),
            ("in an hour", "2026-12-24 17:30"),
            ("in 3 days", "2026-12-27 16:30"),
            ("in 2 weeks", "2027-01-07 16:30"),
            ("today", "2026-12-24 16:30"),
            ("tonight", "2026-12-24 20:00"),
            ("today 18:15", "2026-12-24 18:15"),
            ("tomorrow", "2026-12-25 09:00"),
            ("Tomorrow 3pm", "2026-12-25 15:00"),
            ("tomorrow at 8", "2026-12-25 08:00"),
            ("9am tomorrow", "2026-12-25 09:00"),
            ("fri", "2026-12-25 09:00"),
            ("on monday 14:30", "2026-12-28 14:30"),
            // Never today: a week on.
            ("thursday", "2026-12-31 09:00"),
            ("next week", "2026-12-28 09:00"),
            ("next tuesday noon", "2026-12-29 12:00"),
            ("5pm", "2026-12-24 17:00"),
            // Past today: tomorrow's.
            ("9:30am", "2026-12-25 09:30"),
            ("12am", "2026-12-25 00:00"),
            ("at 18", "2026-12-24 18:00"),
            ("2026-12-28", "2026-12-28 09:00"),
            ("2026-12-28 07:45", "2026-12-28 07:45"),
            ("2026-12-28T07:45", "2026-12-28 07:45"),
            ("2026-12-28T07:45:00Z", "2026-12-28 08:45"),
        ] {
            let said = format!("{text} merge the PR");
            assert_eq!(read(&said), (Some(at.into()), "merge the PR"), "{text}");
            assert!(whole(text, &now()).is_some(), "{text}");
        }
        assert_eq!(read("tomorrow: merge").1, "merge");
        assert_eq!(read("tomorrow"), (Some("2026-12-25 09:00".into()), ""));
    }

    #[test]
    fn words_that_are_no_time_are_the_text() {
        for text in [
            "",
            "merge the PR",
            "in two places the port is wrong",
            "in 2 places the port is wrong",
            "3 tests fail",
            "2d drawing is slow",
            "next steps",
            "on call notes",
            "at the end, tidy up",
            "25:00 is no time",
            "13pm neither",
            "2026-13-40 nor this",
        ] {
            assert_eq!(read(text), (None, text), "{text}");
        }
        assert_eq!(whole("tomorrow merge", &now()), None);
    }

    #[test]
    fn a_time_is_said_as_near_as_it_is() {
        let say = |text: &str| super::say(whole(text, &now()).unwrap(), &now());
        assert_eq!(say("5pm"), "today 17:00");
        assert_eq!(say("tomorrow"), "tomorrow 09:00");
        assert_eq!(say("monday"), "Mon 09:00");
        assert_eq!(say("2026-12-31"), "31 Dec 09:00");
        assert_eq!(say("2027-01-02"), "2 Jan 2027");
        assert_eq!(say("today"), "due now");
        assert_eq!(say("today 14:30"), "due 2h");
    }
}
