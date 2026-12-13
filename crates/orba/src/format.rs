//! Sizes, durations, times and shortcuts written for people, in the app's
//! language. Counts of things are [`locale::plural`](crate::locale::plural).
//!
//! ```
//! use std::time::Duration;
//!
//! assert_eq!(orba::format::bytes(2048), "2.0 KB");
//! assert_eq!(orba::format::duration(Duration::from_millis(142)), "142 ms");
//! assert_eq!(orba::format::duration(Duration::from_secs(95)), "1 min 35 s");
//! ```

use std::time::{Duration, SystemTime};

use gpui_kit::SharedString;

use crate::locale::{decimal, plural};

/// A size in bytes: `512 B`, `2.0 KB`, `3.4 MB`, `1.2 GB`.
pub fn bytes(bytes: u64) -> SharedString {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KB {
        crate::t!("orba.format.bytes", value = bytes)
    } else if size < KB * KB {
        crate::t!("orba.format.kilobytes", value = decimal(size / KB, 1))
    } else if size < KB * KB * KB {
        crate::t!("orba.format.megabytes", value = decimal(size / (KB * KB), 1))
    } else {
        crate::t!("orba.format.gigabytes", value = decimal(size / (KB * KB * KB), 1))
    }
}

/// How long something took: `0.25 ms`, `142 ms`, `2.50 s`, `1 min 35 s`.
pub fn duration(duration: Duration) -> SharedString {
    let ms = duration.as_secs_f64() * 1000.0;
    if ms < 1.0 {
        crate::t!("orba.format.milliseconds", value = decimal(ms, 2))
    } else if ms < 1000.0 {
        crate::t!("orba.format.milliseconds", value = ms.round() as u64)
    } else if ms < 60_000.0 {
        crate::t!("orba.format.seconds", value = decimal(ms / 1000.0, 2))
    } else {
        let seconds = duration.as_secs();
        crate::t!("orba.format.minutes_seconds", minutes = seconds / 60, seconds = seconds % 60)
    }
}

/// How long ago a moment was: `just now`, `5 minutes ago`, `3 hours ago`,
/// `2 days ago`. A moment in the future reads as `just now`.
pub fn ago(then: SystemTime) -> SharedString {
    ago_seconds(SystemTime::now().duration_since(then).map_or(0, |since| since.as_secs()))
}

/// [`ago`], for a moment kept as seconds since 1970.
pub fn ago_unix(then: i64) -> SharedString {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    ago_seconds((now - then).max(0) as u64)
}

fn ago_seconds(seconds: u64) -> SharedString {
    match seconds {
        0..60 => crate::locale::t("orba.format.just_now"),
        60..3600 => plural("orba.format.minutes_ago", seconds / 60),
        3600..86_400 => plural("orba.format.hours_ago", seconds / 3600),
        _ => plural("orba.format.days_ago", seconds / 86_400),
    }
}

/// How old something is, short, as `kubectl` writes it: `45s`, `5m12s`,
/// `42m`, `3h20m`, `9h`, `2d4h`, `30d`, `2y`. Detail drops away as the age
/// grows. A moment in the future is `0s`.
pub fn age(seconds: i64) -> SharedString {
    let s = seconds.max(0) as u64;
    let (m, h, d) = (s / 60, s / 3600, s / 86_400);
    match s {
        0..120 => crate::t!("orba.format.age_seconds", s = s),
        120..600 if s % 60 != 0 => crate::t!("orba.format.age_minutes_seconds", m = m, s = s % 60),
        120..10_800 => crate::t!("orba.format.age_minutes", m = m),
        10_800..28_800 if m % 60 != 0 => crate::t!("orba.format.age_hours_minutes", h = h, m = m % 60),
        10_800..172_800 => crate::t!("orba.format.age_hours", h = h),
        172_800..691_200 if h % 24 != 0 => crate::t!("orba.format.age_days_hours", d = d, h = h % 24),
        172_800..63_072_000 => crate::t!("orba.format.age_days", d = d),
        _ => crate::t!("orba.format.age_years", y = d / 365),
    }
}

/// [`age`] of a moment kept as seconds since 1970, as of now.
pub fn age_unix(then: i64) -> SharedString {
    age(now_unix() - then)
}

/// Now, as seconds since 1970.
pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}

/// How long until a moment: `in a moment`, `in 5 minutes`, `in 3 hours`,
/// `in 2 days`. A moment already past reads as `in a moment`; check for
/// that first if "expired" must be told apart.
pub fn until(then: SystemTime) -> SharedString {
    until_seconds(then.duration_since(SystemTime::now()).map_or(0, |left| left.as_secs()))
}

fn until_seconds(seconds: u64) -> SharedString {
    match seconds {
        0..60 => crate::locale::t("orba.format.in_moment"),
        // Rounded up, so "in 5 minutes" is never already too late.
        60..3600 => plural("orba.format.in_minutes", seconds.div_ceil(60)),
        3600..86_400 => plural("orba.format.in_hours", seconds / 3600),
        _ => plural("orba.format.in_days", seconds / 86_400),
    }
}

/// A unit for [`duration_in`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Milliseconds,
    Seconds,
}

/// A duration in one unit with a fixed number of decimal places, for a
/// column of timings that must line up: `duration_in(d, Unit::Milliseconds, 1)`
/// is `142.0 ms` and `2500.0 ms`, where [`duration`] would switch to seconds.
pub fn duration_in(duration: Duration, unit: Unit, places: usize) -> SharedString {
    match unit {
        Unit::Milliseconds => crate::t!("orba.format.milliseconds", value = decimal(duration.as_secs_f64() * 1000.0, places)),
        Unit::Seconds => crate::t!("orba.format.seconds", value = decimal(duration.as_secs_f64(), places)),
    }
}

/// The time of day at a moment, on this computer's clock, by the 24-hour
/// clock: `14:02`, or `14:02:11` with seconds.
pub fn time(moment: SystemTime, seconds: bool) -> SharedString {
    local(moment).map(|at| clock(at.time(), seconds)).unwrap_or_default().into()
}

/// The date of a moment, on this computer's clock, written the current
/// language's way: `Nov 3, 2026`, or `3 nov 2026` in Spanish. The year is
/// left out when it is this year.
pub fn date(moment: SystemTime) -> SharedString {
    let (Some(at), Some(now)) = (local(moment), local(SystemTime::now())) else { return SharedString::default() };
    day(at.date(), at.year() == now.year())
}

/// The date and time of a moment: `Nov 3, 14:02:11`. For something that
/// happened today, only the time.
pub fn date_time(moment: SystemTime, seconds: bool) -> SharedString {
    let (Some(at), Some(now)) = (local(moment), local(SystemTime::now())) else { return SharedString::default() };
    let time = clock(at.time(), seconds);
    if at.date() == now.date() {
        return time.into();
    }
    crate::t!("orba.format.date_time", date = day(at.date(), at.year() == now.year()), time = time)
}

/// [`date_time`], for a moment kept as milliseconds since 1970.
pub fn date_time_unix_ms(moment: i64, seconds: bool) -> SharedString {
    date_time(SystemTime::UNIX_EPOCH + Duration::from_millis(moment.max(0) as u64), seconds)
}

fn local(moment: SystemTime) -> Option<jiff::ZonedDateTime> {
    Some(jiff::Timestamp::try_from(moment).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system()))
}

fn clock(time: jiff::civil::Time, seconds: bool) -> String {
    if seconds { format!("{:02}:{:02}:{:02}", time.hour(), time.minute(), time.second()) } else { format!("{:02}:{:02}", time.hour(), time.minute()) }
}

fn day(date: jiff::civil::Date, this_year: bool) -> SharedString {
    let months = crate::locale::t("orba.format.months");
    let month = months.split(',').nth(date.month() as usize - 1).unwrap_or_default().to_string();
    if this_year {
        crate::t!("orba.format.date_short", month = month, day = date.day())
    } else {
        crate::t!("orba.format.date", month = month, day = date.day(), year = date.year())
    }
}

/// A shortcut as the platform writes it, for hints and tooltips:
/// `shortcut("cmd-shift-k")` is `⇧⌘K` on macOS and `Ctrl+Shift+K`
/// elsewhere. Off macOS `cmd` and `ctrl` both mean Ctrl, as
/// [`app::bind`](crate::app::bind) has it, so the text from
/// [`app::shortcut`](crate::app::shortcut) can be passed straight in. On
/// macOS `ctrl` is the Control key, `⌃`: `ctrl-tab` is `⌃⇥`.
pub fn shortcut(keys: &str) -> String {
    shortcut_for(keys, cfg!(target_os = "macos"))
}

fn shortcut_for(keys: &str, mac: bool) -> String {
    let mut parts: Vec<&str> = keys.split('-').collect();
    // A trailing `-` is the minus key itself.
    let key = match parts.pop() {
        Some("") => "-".to_string(),
        Some(key) => key.to_string(),
        None => return String::new(),
    };
    let has = |names: &[&str]| parts.iter().any(|part| names.contains(part));
    let (main, shift, alt) = if mac { (has(&["cmd", "secondary"]), has(&["shift"]), has(&["alt", "option"])) } else { (has(&["cmd", "ctrl", "secondary"]), has(&["shift"]), has(&["alt", "option"])) };
    let control = mac && has(&["ctrl"]);
    let key = match key.as_str() {
        "enter" if mac => "\u{21a9}".to_string(),
        "enter" => "Enter".to_string(),
        "backspace" if mac => "\u{232b}".to_string(),
        "backspace" => "Backspace".to_string(),
        "escape" => "Esc".to_string(),
        "tab" if mac => "\u{21e5}".to_string(),
        "tab" => "Tab".to_string(),
        "space" => "Space".to_string(),
        "up" => "\u{2191}".to_string(),
        "down" => "\u{2193}".to_string(),
        "left" => "\u{2190}".to_string(),
        "right" => "\u{2192}".to_string(),
        other => other.to_uppercase(),
    };
    if mac {
        // The order macOS menus use: Control, Option, Shift, Command.
        format!("{}{}{}{}{key}", if control { "\u{2303}" } else { "" }, if alt { "\u{2325}" } else { "" }, if shift { "\u{21e7}" } else { "" }, if main { "\u{2318}" } else { "" })
    } else {
        let mut text = String::new();
        for (held, name) in [(main, "Ctrl"), (alt, "Alt"), (shift, "Shift")] {
            if held {
                text.push_str(name);
                text.push('+');
            }
        }
        text + &key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_written_as_each_platform_does() {
        assert_eq!(shortcut_for("cmd-k", true), "\u{2318}K");
        assert_eq!(shortcut_for("ctrl-k", false), "Ctrl+K");
        assert_eq!(shortcut_for("cmd-shift-z", true), "\u{21e7}\u{2318}Z");
        assert_eq!(shortcut_for("ctrl-shift-z", false), "Ctrl+Shift+Z");
        assert_eq!(shortcut_for("cmd-alt-enter", true), "\u{2325}\u{2318}\u{21a9}");
        assert_eq!(shortcut_for("ctrl--", false), "Ctrl+-");
        assert_eq!(shortcut_for("f11", false), "F11");
        // On macOS Control is a key of its own, as a binding has it.
        assert_eq!(shortcut_for("ctrl-tab", true), "\u{2303}\u{21e5}");
        assert_eq!(shortcut_for("ctrl-shift-tab", false), "Ctrl+Shift+Tab");
    }

    #[test]
    fn ages_are_short_as_kubectl_writes_them() {
        let cases = [
            (-5, "0s"),
            (45, "45s"),
            (119, "119s"),
            (312, "5m12s"),
            (300, "5m"),
            (2520, "42m"),
            (12_000, "3h20m"),
            (10_800, "3h"),
            (32_400, "9h"),
            (187_200, "2d4h"),
            (172_800, "2d"),
            (2_592_000, "30d"),
            (63_072_000, "2y"),
        ];
        for (seconds, written) in cases {
            assert_eq!(age(seconds), written, "{seconds} seconds");
        }
    }

    #[test]
    fn sizes_durations_and_ages_read_naturally() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024), "5.0 GB");
        assert_eq!(duration(Duration::from_micros(250)), "0.25 ms");
        assert_eq!(duration(Duration::from_millis(2500)), "2.50 s");
        assert_eq!(ago_seconds(5), "just now");
        assert_eq!(ago_seconds(60), "1 minute ago");
        assert_eq!(ago_seconds(7200), "2 hours ago");
        assert_eq!(ago_seconds(3 * 86_400), "3 days ago");
        assert_eq!(until_seconds(20), "in a moment");
        assert_eq!(until_seconds(241), "in 5 minutes");
        assert_eq!(until_seconds(7200), "in 2 hours");
        assert_eq!(duration_in(Duration::from_millis(2500), Unit::Milliseconds, 1), "2500.0 ms");
        assert_eq!(duration_in(Duration::from_millis(2500), Unit::Seconds, 3), "2.500 s");
        let third = jiff::civil::date(2026, 11, 3);
        assert_eq!(day(third, true), "Nov 3");
        assert_eq!(day(third, false), "Nov 3, 2026");
        assert_eq!(clock(jiff::civil::time(14, 2, 11, 0), true), "14:02:11");
        assert_eq!(clock(jiff::civil::time(9, 5, 0, 0), false), "09:05");
    }
}
