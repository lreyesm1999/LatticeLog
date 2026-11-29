//! Raw text lines: timestamp and level detection at the start of a line, ANSI stripping.
use super::*;

pub(super) fn import_text(
    input: &mut impl BufRead,
    file_name: &str,
    service: Option<&str>,
    now: i64,
    previous_time: Option<i64>,
    writer: &mut Writer<'_>,
) -> Result<()> {
    let mut file_context = 0;
    let mut last: Option<i64> = previous_time;
    let mut leading: Vec<Record> = Vec::new();
    let mut line = Vec::new();
    let stamp = |mut record: Record, time: i64, status: &str| {
        record.time = time;
        record.attributes.insert(0, pair(ATTR_PARSE, json!(status)));
        record
    };
    while let Some(newline) = next_line(input, &mut line)? {
        if file_context == 0 {
            let resource = writer.resource(service)?;
            file_context = writer.context(
                "Custom",
                Some("file"),
                vec![pair(ATTR_FILE, json!(file_name))],
                resource,
            )?;
        }
        let (time, severity) = parse_line_start(&line, now);
        let time = time.map(|time| time.resolve(last, now));
        let record = Record {
            observed: now,
            context: file_context,
            flags: FLAG_RAW,
            severity,
            body: Some(bytes_value(&line)),
            attributes: if newline {
                Vec::new()
            } else {
                vec![pair(ATTR_NO_FINAL_NEWLINE, json!(true))]
            },
            ..Record::default()
        };
        if let Some(time) = time {
            last = Some(time);
            for waiting in leading.drain(..) {
                writer.record(stamp(waiting, time, PARSE_INHERITED_NEXT))?;
            }
            writer.record(Record { time, ..record })?;
        } else if let Some(previous) = last {
            writer.record(stamp(record, previous, PARSE_INHERITED_PREVIOUS))?;
        } else {
            leading.push(record);
            if leading.len() >= MAX_LEADING_LINES {
                for waiting in leading.drain(..) {
                    writer.record(stamp(waiting, now, PARSE_IMPORT_TIME))?;
                }
                last = Some(now);
            }
        }
    }
    for waiting in leading {
        writer.record(stamp(waiting, now, PARSE_IMPORT_TIME))?;
    }
    Ok(())
}

/// Timestamp and level at the start of a raw line. The body keeps the exact bytes; ANSI colour codes are
/// skipped for parsing only.
pub fn parse_prefix(line: &[u8]) -> (Option<i64>, u8) {
    let (time, severity) = parse_line_start(line, now_nanos());
    (time.map(|t| t.resolve(None, now_nanos())), severity)
}

pub(super) const DAY_NANOS: i64 = 86_400_000_000_000;

/// The time a raw line starts with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineTime {
    At(i64),
    /// A time of day without a date (`12:00:05 INFO …`): nanoseconds after midnight and the UTC offset.
    TimeOfDay {
        nanos: i64,
        offset_seconds: i64,
    },
}

impl LineTime {
    /// A time of day takes the date of the previous timestamped line (crossing midnight forward), else the date of
    /// `now`.
    pub fn resolve(self, previous: Option<i64>, now: i64) -> i64 {
        match self {
            LineTime::At(time) => time,
            LineTime::TimeOfDay {
                nanos,
                offset_seconds,
            } => {
                let base = previous.unwrap_or(now);
                let mut time =
                    base.div_euclid(DAY_NANOS) * DAY_NANOS + nanos - offset_seconds * 1_000_000_000;
                if let Some(previous) = previous {
                    if time < previous - DAY_NANOS / 2 {
                        time += DAY_NANOS;
                    } else if time > previous + DAY_NANOS / 2 {
                        time -= DAY_NANOS;
                    }
                }
                time
            }
        }
    }
}

/// Timestamp and level at the start of a raw line. `now` dates formats without a year (syslog, klog). The body keeps
/// the exact bytes; ANSI colour codes are skipped for parsing only.
pub fn parse_line_start(line: &[u8], now: i64) -> (Option<LineTime>, u8) {
    let line = &line[..line.len().min(PREFIX_BYTES)];
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    let text = match std::str::from_utf8(line) {
        Ok(text) => text.to_owned(),
        Err(_) => line.iter().map(|&b| b as char).collect(),
    };
    let text = strip_ansi(&text);
    let parts: Vec<&str> = text
        .split([' ', '\t', '[', ']', '|'])
        .filter(|p| !p.is_empty())
        .collect();
    // Access logs put the client first ("127.0.0.1 - - [05/Jan/2024:12:00:00 +0000]"): that unambiguous form is
    // also found a few tokens in.
    let found = line_timestamp(&parts, now).or_else(|| {
        (1..parts.len().min(4)).find_map(|skip| {
            access_log_time(&parts[skip..])
                .map(|(time, used)| (LineTime::At(time), skip + used, None))
        })
    });
    let consumed = found.map_or(0, |(_, used, _)| used);
    let level = found.and_then(|(_, _, level)| level).or_else(|| {
        // A level word in the first tokens, or right after the timestamp.
        parts
            .iter()
            .take(4)
            .chain(parts.iter().skip(consumed).take(4))
            .find_map(|part| {
                if part.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                parse_severity(part.trim_matches([':', ',']))
            })
    });
    (found.map(|(time, _, _)| time), level.unwrap_or(0))
}

/// The timestamp at the start of `parts`: the time, how many tokens it used, and a level it carries (klog).
pub(super) fn line_timestamp(parts: &[&str], now: i64) -> Option<(LineTime, usize, Option<u8>)> {
    let at = |time: i64, used: usize| Some((LineTime::At(time), used, None));
    let first = *parts.first()?;
    // ISO 8601 / RFC 3339, with the time in the same token or the next one ("2024-01-01 12:00:00 +01:00").
    if parts.len() > 1 && !first.contains(':') && parts[1].starts_with(|c: char| c.is_ascii_digit())
    {
        let joined = format!("{first}T{}", parts[1]);
        if let Some(offset) = parts.get(2).and_then(|z| zone(z)) {
            let zone = if offset == 0 {
                "Z".to_owned()
            } else {
                offset_text(offset)
            };
            if let Some(time) = parse_timestamp(&format!("{joined}{zone}")) {
                return at(time, 3);
            }
        }
        if let Some(time) = parse_timestamp(&joined) {
            return at(time, 2);
        }
    }
    if let Some(time) = parse_timestamp(first) {
        return at(time, 1);
    }
    // klog (Kubernetes, glog): "I0105 12:00:00.123456" — level letter and month-day, no year.
    if let [letter, month_day @ ..] = first.as_bytes()
        && month_day.len() == 4
        && month_day.iter().all(u8::is_ascii_digit)
        && let Some(level) = match letter {
            b'I' => Some(9),
            b'W' => Some(13),
            b'E' => Some(17),
            b'F' => Some(21),
            _ => None,
        }
        && let Some(clock) = parts.get(1).and_then(|t| clock(t))
    {
        let month = u32::from(month_day[0] - b'0') * 10 + u32::from(month_day[1] - b'0');
        let day = u32::from(month_day[2] - b'0') * 10 + u32::from(month_day[3] - b'0');
        let time = yearless(month, day, clock, 0, now)?;
        return Some((LineTime::At(time), 2, Some(level)));
    }
    if let Some((time, used)) = access_log_time(parts) {
        return at(time, used);
    }
    if let Some(found) = named_month(parts, now) {
        return Some(found);
    }
    // Numeric dates with the year last: 05.01.2024 (day first), 01/05/2024 and 01-05-2024 (month first unless the
    // first number cannot be a month).
    if let Some(separator) = ['.', '/', '-'].into_iter().find(|s| first.contains(*s))
        && let [a, b, year] = first.split(separator).collect::<Vec<_>>()[..]
        && let (Some(a), Some(b), Some(year)) =
            (number(a, 1, 2), number(b, 1, 2), number(year, 4, 4))
    {
        let (month, day) = if separator == '.' || a > 12 {
            (b, a)
        } else {
            (a, b)
        };
        let mut used = 1;
        let mut clock_value = (0, 0, 0, 0);
        if let Some(found) = parts.get(1).and_then(|t| clock(t)) {
            clock_value = found;
            used = 2;
            if let Some(adjusted) = parts.get(2).and_then(|t| meridiem(clock_value, t)) {
                clock_value = adjusted;
                used = 3;
            }
        }
        let offset = parts.get(used).and_then(|z| zone(z));
        let time = build(year as i32, month, day, clock_value, offset.unwrap_or(0))?;
        return at(time, used + usize::from(offset.is_some()));
    }
    // Unix time: 1704110400.123, or 13/16/19 digits (ms, µs, ns), or plain seconds followed by a level word.
    if let Some(time) = epoch(
        first,
        parts
            .get(1)
            .is_some_and(|next| parse_severity(next.trim_matches(':')).is_some()),
    ) {
        return at(time, 1);
    }
    // A time of day alone: the date comes from the previous line.
    let clock = clock(first)?;
    let (mut clock, mut used) = (clock, 1);
    if let Some(adjusted) = parts.get(1).and_then(|t| meridiem(clock, t)) {
        clock = adjusted;
        used = 2;
    }
    let offset = parts.get(used).and_then(|z| zone(z));
    let (h, m, s, ns) = clock;
    let nanos = (i64::from(h) * 3600 + i64::from(m) * 60 + i64::from(s)) * 1_000_000_000 + ns;
    Some((
        LineTime::TimeOfDay {
            nanos,
            offset_seconds: offset.unwrap_or(0),
        },
        used + usize::from(offset.is_some()),
        None,
    ))
}

/// Apache / Nginx access-log time: "05/Jan/2024:12:00:00 +0000". Returns the time and the tokens it used.
pub(super) fn access_log_time(parts: &[&str]) -> Option<(i64, usize)> {
    let (date, time) = parts.first()?.split_once(':')?;
    let [day, month, year] = date.split('/').collect::<Vec<_>>()[..] else {
        return None;
    };
    let (day, month, year) = (number(day, 1, 2)?, month_name(month)?, number(year, 4, 4)?);
    let clock = clock(time)?;
    let offset = parts.get(1).and_then(|z| zone(z));
    let time = build(year as i32, month, day, clock, offset.unwrap_or(0))?;
    Some((time, 1 + usize::from(offset.is_some())))
}

/// Dates written with a month name: "Jan  5 12:00:00" (syslog), "Wed Jan 5 12:00:00 2024" (ctime),
/// "Jan 5, 2024 12:00:00 PM", "Fri, 05 Jan 2024 12:00:00 GMT" (RFC 2822) and "5 January 2024".
pub(super) fn named_month(parts: &[&str], now: i64) -> Option<(LineTime, usize, Option<u8>)> {
    let mut i = usize::from(weekday(parts.first()?));
    let (month, day) = if let Some(month) = parts.get(i).and_then(|t| month_name(t)) {
        let day = number(parts.get(i + 1)?.trim_end_matches([',', '.']), 1, 2)?;
        i += 2;
        (month, day)
    } else {
        let day = number(parts.get(i)?.trim_end_matches('.'), 1, 2)?;
        let month = month_name(parts.get(i + 1)?)?;
        i += 2;
        (month, day)
    };
    let year_at = |i: usize| {
        parts
            .get(i)
            .and_then(|t| number(t.trim_end_matches(','), 4, 4))
    };
    let mut year = year_at(i);
    if year.is_some() {
        i += 1;
    }
    let mut clock_value = None;
    if let Some(found) = parts.get(i).and_then(|t| clock(t)) {
        let mut found = found;
        i += 1;
        if let Some(adjusted) = parts.get(i).and_then(|t| meridiem(found, t)) {
            found = adjusted;
            i += 1;
        }
        clock_value = Some(found);
        if year.is_none()
            && let Some(after) = year_at(i)
        {
            year = Some(after);
            i += 1;
        }
    }
    // A month name and a day alone ("May 5 people") is not a timestamp: a year or a time is required.
    if year.is_none() && clock_value.is_none() {
        return None;
    }
    let offset = parts.get(i).and_then(|z| zone(z));
    let used = i + usize::from(offset.is_some());
    let clock_value = clock_value.unwrap_or((0, 0, 0, 0));
    let time = match year {
        Some(year) => build(year as i32, month, day, clock_value, offset.unwrap_or(0))?,
        None => yearless(month, day, clock_value, offset.unwrap_or(0), now)?,
    };
    Some((LineTime::At(time), used, None))
}

pub(super) fn number(text: &str, min: usize, max: usize) -> Option<u32> {
    (text.len() >= min && text.len() <= max && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

pub(super) fn month_name(text: &str) -> Option<u32> {
    const NAMES: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let word = text.trim_end_matches(['.', ',']).to_ascii_lowercase();
    if word.len() < 3 {
        return None;
    }
    let index = NAMES
        .iter()
        .position(|name| *name == word || (word.len() == 3 && name.starts_with(&word)))
        .or_else(|| (word == "sept").then_some(8))?;
    Some(index as u32 + 1)
}

pub(super) fn weekday(text: &str) -> bool {
    const NAMES: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let word = text.trim_end_matches(',').to_ascii_lowercase();
    word.len() >= 3
        && NAMES
            .iter()
            .any(|name| *name == word || (word.len() == 3 && name.starts_with(&word)))
}

/// `H:MM:SS` with an optional `.` or `,` and up to nine fraction digits: (hour, minute, second, nanoseconds).
pub(super) fn clock(text: &str) -> Option<(u32, u32, u32, i64)> {
    let text = text.trim_end_matches(',');
    let (main, fraction) = match text.find(['.', ',']) {
        Some(i) => (&text[..i], Some(&text[i + 1..])),
        None => (text, None),
    };
    let [h, m, s] = main.split(':').collect::<Vec<_>>()[..] else {
        return None;
    };
    let (h, m, s) = (number(h, 1, 2)?, number(m, 2, 2)?, number(s, 2, 2)?);
    if h > 23 || m > 59 || s > 60 {
        return None;
    }
    let nanos = match fraction {
        None => 0,
        Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{f:0<9}").parse().ok()?
        }
        Some(_) => return None,
    };
    Some((h, m, s.min(59), nanos))
}

/// `AM`/`PM` after a 12-hour time.
pub(super) fn meridiem(
    (h, m, s, ns): (u32, u32, u32, i64),
    text: &str,
) -> Option<(u32, u32, u32, i64)> {
    match text.to_ascii_uppercase().as_str() {
        "AM" if (1..=12).contains(&h) => Some((h % 12, m, s, ns)),
        "PM" if (1..=12).contains(&h) => Some((h % 12 + 12, m, s, ns)),
        _ => None,
    }
}

/// A zone token: `Z`, `UTC`, `GMT`, `±hh:mm`, `±hhmm` or `±hh`. Returns the offset in seconds.
pub(super) fn zone(text: &str) -> Option<i64> {
    let text = text.trim_end_matches(',');
    if matches!(text, "Z" | "z" | "UTC" | "GMT") {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = text[1..].chars().filter(|c| *c != ':').collect();
    let (h, m) = match digits.len() {
        2 => (number(&digits, 2, 2)?, 0),
        4 => (number(&digits[..2], 2, 2)?, number(&digits[2..], 2, 2)?),
        _ => return None,
    };
    (h <= 14 && m <= 59).then_some(sign * i64::from(h * 3600 + m * 60))
}

pub(super) fn offset_text(seconds: i64) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.abs();
    format!("{sign}{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

pub(super) fn build(
    year: i32,
    month: u32,
    day: u32,
    (h, m, s, ns): (u32, u32, u32, i64),
    offset: i64,
) -> Option<i64> {
    let time =
        NaiveDate::from_ymd_opt(year, month, day)?.and_time(NaiveTime::from_hms_opt(h, m, s)?);
    time.and_utc()
        .timestamp_nanos_opt()?
        .checked_add(ns)?
        .checked_sub(offset * 1_000_000_000)
}

/// A date without a year (syslog, klog): this year, or the previous one when that would be more than a day ahead.
pub(super) fn yearless(
    month: u32,
    day: u32,
    clock: (u32, u32, u32, i64),
    offset: i64,
    now: i64,
) -> Option<i64> {
    let year = chrono::DateTime::from_timestamp_nanos(now).year();
    let this = build(year, month, day, clock, offset);
    match this {
        Some(time) if time <= now + DAY_NANOS => Some(time),
        _ => build(year - 1, month, day, clock, offset),
    }
}

/// Unix time as the first token, between 2000 and 2100.
pub(super) fn epoch(text: &str, level_follows: bool) -> Option<i64> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    if !whole.bytes().all(|b| b.is_ascii_digit()) || whole.is_empty() {
        return None;
    }
    let nanos: i64 = match (whole.len(), fraction) {
        (10, Some(f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => {
            whole.parse::<i64>().ok()? * 1_000_000_000 + format!("{f:0<9}").parse::<i64>().ok()?
        }
        (10, None) if level_follows => whole.parse::<i64>().ok()? * 1_000_000_000,
        (13, None) => whole.parse::<i64>().ok()? * 1_000_000,
        (16, None) => whole.parse::<i64>().ok()? * 1_000,
        (19, None) => whole.parse().ok()?,
        _ => return None,
    };
    (946_684_800_000_000_000..4_102_444_800_000_000_000)
        .contains(&nanos)
        .then_some(nanos)
}

/// Text without ANSI escape sequences (CSI, OSC, nF and two-character `ESC x` forms).
pub fn strip_ansi(text: &str) -> String {
    if !text.contains('\u{1b}') {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '\u{1b}' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() {
            break;
        }
        let kind = chars[i];
        i += 1;
        if kind == '[' {
            while i < chars.len() && (' '..='?').contains(&chars[i]) {
                i += 1;
            }
            if i < chars.len() && ('@'..='~').contains(&chars[i]) {
                i += 1;
            }
        } else if kind == ']' {
            while i < chars.len()
                && chars[i] != '\u{7}'
                && !(chars[i] == '\u{1b}' && chars.get(i + 1) == Some(&'\\'))
            {
                i += 1;
            }
            if i < chars.len() {
                i += if chars[i] == '\u{7}' { 1 } else { 2 };
            }
        } else if (' '..='/').contains(&kind) {
            while i < chars.len() && (' '..='/').contains(&chars[i]) {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
        }
    }
    out
}

/// Severity number from a level name (`WARN`, `Information`, `ERROR3`) or a number from 0 to 24.
pub fn parse_severity(text: &str) -> Option<u8> {
    if let Ok(n) = text.trim().parse::<i32>()
        && (0..=24).contains(&n)
    {
        return Some(n as u8);
    }
    let upper = text.trim().to_uppercase();
    let (name, sub) = match upper.chars().last() {
        Some(c) if upper.chars().count() > 1 && c.is_ascii_digit() => {
            (&upper[..upper.len() - 1], c as u8 - b'0')
        }
        _ => (upper.as_str(), 1),
    };
    if !(1..=4).contains(&sub) {
        return None;
    }
    let base = match name {
        "TRACE" | "TRC" | "VERBOSE" => 1,
        "DEBUG" | "DBG" => 5,
        "INFO" | "INF" | "INFORMATION" => 9,
        "WARN" | "WRN" | "WARNING" => 13,
        "ERROR" | "ERR" => 17,
        "FATAL" | "FTL" | "CRITICAL" | "CRIT" => 21,
        _ => return None,
    };
    Some(base + sub - 1)
}

/// RFC 3339 and the common ISO 8601 variants found in logs: `T`, `t` or a space between date and time,
/// `/` in the date, `.` or `,` before up to nine fraction digits, an optional time, and `Z`, `±hh`,
/// `±hhmm` or `±hh:mm` (UTC when absent).
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let mut at = 0;
    let digits = |at: &mut usize, min: usize, max: usize| -> Option<u32> {
        let start = *at;
        while *at < b.len() && *at - start < max && b[*at].is_ascii_digit() {
            *at += 1;
        }
        if *at - start < min {
            return None;
        }
        text[start..*at].parse().ok()
    };
    let year = digits(&mut at, 4, 4)?;
    let separator = *b.get(at)?;
    if separator != b'-' && separator != b'/' {
        return None;
    }
    at += 1;
    let month = digits(&mut at, 1, 2)?;
    if b.get(at) != Some(&separator) {
        return None;
    }
    at += 1;
    let day = digits(&mut at, 1, 2)?;
    let date = NaiveDate::from_ymd_opt(year as i32, month, day)?;
    let mut time = NaiveTime::MIN;
    let mut fraction = 0i64;
    if matches!(b.get(at), Some(b'T' | b't' | b' '))
        && b.get(at + 1).is_some_and(u8::is_ascii_digit)
    {
        at += 1;
        let hour = digits(&mut at, 1, 2)?;
        if b.get(at) != Some(&b':') {
            return None;
        }
        at += 1;
        let minute = digits(&mut at, 2, 2)?;
        let mut second = 0;
        if b.get(at) == Some(&b':') {
            at += 1;
            second = digits(&mut at, 2, 2)?;
            if matches!(b.get(at), Some(b'.' | b',')) {
                at += 1;
                let start = at;
                while at < b.len() && b[at].is_ascii_digit() {
                    at += 1;
                }
                let frac = &text[start..at];
                if frac.is_empty() || frac.len() > 9 {
                    return None;
                }
                fraction = format!("{frac:0<9}").parse().ok()?;
            }
        }
        time = NaiveTime::from_hms_opt(hour, minute, second)?;
    }
    let offset_seconds = match b.get(at) {
        None => 0,
        Some(b'Z' | b'z') if at + 1 == b.len() => 0,
        Some(&sign @ (b'+' | b'-')) => {
            at += 1;
            let hours = digits(&mut at, 2, 2)?;
            let mut minutes = 0;
            if b.get(at) == Some(&b':') {
                at += 1;
                minutes = digits(&mut at, 2, 2)?;
            } else if at < b.len() {
                minutes = digits(&mut at, 2, 2)?;
            }
            if at != b.len() || hours > 23 || minutes > 59 {
                return None;
            }
            let seconds = (hours * 3600 + minutes * 60) as i64;
            if sign == b'+' { seconds } else { -seconds }
        }
        _ => return None,
    };
    let local = date.and_time(time).and_utc().timestamp_nanos_opt()?;
    local
        .checked_add(fraction)?
        .checked_sub(offset_seconds * 1_000_000_000)
}
