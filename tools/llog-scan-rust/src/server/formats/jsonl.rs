//! Structured JSON lines (CLEF, pino, Serilog-style and similar): one object per line.
use super::*;

pub(super) fn import_jsonl(
    input: &mut impl BufRead,
    preserve_raw: bool,
    default_service: Option<&str>,
    now: i64,
    writer: &mut Writer<'_>,
    loss: &mut Loss,
) -> Result<()> {
    let mut services: HashMap<String, i32> = HashMap::new();
    let mut line = Vec::new();
    let mut line_number = 0i64;
    while next_line(input, &mut line)?.is_some() {
        line_number += 1;
        let mut end = line.len();
        while end > 0 && line[end - 1] == b'\r' {
            end -= 1;
        }
        let text = &line[..end];
        if text.iter().all(|b| matches!(b, b' ' | b'\t')) {
            continue;
        }
        let (mut record, service) = match parse_structured(text, now, loss) {
            Ok(parsed) => parsed,
            Err(message) => {
                loss.add("unparseable_json_line_kept_as_text", 1);
                let record = Record {
                    time: now,
                    observed: now,
                    flags: FLAG_LOSSY,
                    body: Some(json!(String::from_utf8_lossy(text))),
                    attributes: vec![
                        pair(ATTR_IMPORT_ERROR, json!(message)),
                        pair("latticelog.import.line", json!(line_number)),
                    ],
                    ..Record::default()
                };
                (record, None)
            }
        };
        let service = service
            .or_else(|| default_service.map(str::to_owned))
            .unwrap_or_default();
        record.context = match services.get(&service) {
            Some(&id) => id,
            None => {
                let id = writer.resource(Some(&service))?;
                services.insert(service, id);
                id
            }
        };
        if preserve_raw {
            record
                .attributes
                .push(pair("latticelog.raw", bytes_value(&line)));
            record.flags |= FLAG_RAW;
        }
        writer.record(record)?;
    }
    Ok(())
}

pub(super) fn parse_structured(
    line: &[u8],
    now: i64,
    loss: &mut Loss,
) -> std::result::Result<(Record, Option<String>), String> {
    let (json, _) = Json::parse(line, 64)?;
    let Json::Object(fields) = json else {
        return Err("Line is not a JSON object.".into());
    };
    let mut record = Record {
        observed: now,
        ..Record::default()
    };
    let mut has_time = false;
    let mut attributes = Vec::new();
    let (mut service, mut message, mut template, mut event) = (None, None, None, None);
    let mut traced = false;
    let mut spanned = false;
    for (key, value) in fields {
        let key = key.as_str();
        if TIME_KEYS.contains(&key)
            && !has_time
            && let Some(time) = json_time(&value)
        {
            record.time = time;
            has_time = time != 0;
            continue;
        }
        if LEVEL_KEYS.contains(&key)
            && record.severity == 0
            && let Some(level) = json_level(&value)
        {
            record.severity = level;
            continue;
        }
        if let Json::String(text) = &value {
            if MESSAGE_KEYS.contains(&key) && message.is_none() {
                message = Some(text.clone());
                continue;
            }
            if TEMPLATE_KEYS.contains(&key) && template.is_none() {
                template = Some(text.clone());
                continue;
            }
            if EXCEPTION_KEYS.contains(&key) && record.exception.is_none() {
                let (kind, detail) = parse_exception_text(text);
                let mut exception = json!({"type": kind, "stack": text});
                if let Some(detail) = detail {
                    exception["message"] = json!(detail);
                }
                record.exception = Some(exception);
                continue;
            }
            if TRACE_KEYS.contains(&key)
                && !traced
                && let Some(id) = hex_id(text, 32)
            {
                traced = id.is_some();
                record.trace = id;
                continue;
            }
            if SPAN_KEYS.contains(&key)
                && !spanned
                && let Some(id) = hex_id(text, 16)
            {
                spanned = id.is_some();
                record.span = id;
                continue;
            }
            if EVENT_KEYS.contains(&key) && event.is_none() {
                event = Some((key.to_owned(), text.clone()));
                continue;
            }
            if SERVICE_KEYS.contains(&key) && service.is_none() {
                service = Some(text.clone());
                continue;
            }
        }
        attributes.push(pair(key, value.attribute()));
    }
    if record.time == 0 {
        record.time = now;
        attributes.push(pair("latticelog.import.time_missing", json!(true)));
        loss.add("timestamp_missing_used_import_time", 1);
    }
    if let Some((key, text)) = event {
        // structlog puts the message under "event"; identifier-like values are event names.
        if looks_like_event_name(&text) {
            record.event = Some(text);
        } else if message.is_none() {
            message = Some(text);
        } else {
            attributes.push(pair(&key, json!(text)));
        }
    }
    if let Some(template) = template {
        attributes.push(pair("message_template", json!(template)));
    }
    record.body = message.map(Value::String);
    record.attributes = attributes;
    Ok((record, service))
}

/// A trace or span id of `len` hex digits: `Some(None)` for the all-zero id, `None` when it does not parse.
pub(super) fn hex_id(text: &str, len: usize) -> Option<Option<String>> {
    let lower = text.to_ascii_lowercase();
    if lower.len() != len || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(lower.bytes().any(|b| b != b'0').then_some(lower))
}

pub(super) fn json_time(value: &Json) -> Option<i64> {
    match value {
        Json::String(text) => parse_timestamp(text),
        Json::Number(text) => {
            let number: f64 = text.parse().ok()?;
            // Magnitude heuristic of the managed importer: ns > 1e17, µs > 1e14, ms > 1e11, else seconds.
            Some(if number > 1e17 {
                integer(text).unwrap_or(number as i64)
            } else if number > 1e14 {
                (number * 1_000.0) as i64
            } else if number > 1e11 {
                (number * 1_000_000.0) as i64
            } else {
                (number * 1_000_000_000.0) as i64
            })
        }
        _ => None,
    }
}

pub(super) fn json_level(value: &Json) -> Option<u8> {
    match value {
        Json::String(text) => parse_severity(text),
        Json::Number(text) => {
            let n: i32 = integer(text)?.try_into().ok()?;
            let level = match n {
                10 => 1,
                20 => 5,
                30 => 9,
                40 => 13,
                50 => 17,
                60 => 21,
                0..=24 => n as u8,
                _ => 0,
            };
            (level != 0).then_some(level)
        }
        _ => None,
    }
}

pub(super) fn integer(text: &str) -> Option<i64> {
    if text.contains(['.', 'e', 'E']) {
        return None;
    }
    text.parse().ok()
}

/// True for identifier-like event names (letters, digits, `_ . : - /`, no spaces, at most 128 chars).
pub fn looks_like_event_name(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    text.encode_utf16().count() <= 128
        && (first.is_alphabetic() || first == '_')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '-' | '/'))
}

/// Splits a textual exception into (type, message). Python tracebacks name the exception after the last frame.
pub fn parse_exception_text(text: &str) -> (String, Option<String>) {
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    if lines[0]
        .trim_start()
        .starts_with("Traceback (most recent call last)")
    {
        if let Some(last_frame) = lines.iter().rposition(|l| l.starts_with("  File ")) {
            let mut j = last_frame + 1;
            while j < lines.len() && lines[j].chars().next().is_none_or(|c| c.is_whitespace()) {
                j += 1;
            }
            if j < lines.len() {
                let line = lines[j];
                let colon = line.find(':').filter(|&c| c > 0);
                let kind = colon.map_or(line, |c| &line[..c]).trim();
                if is_dotted_identifier(kind) {
                    let mut parts = vec![colon.map_or("", |c| line[c + 1..].trim())];
                    parts.extend(&lines[j + 1..]);
                    let message = parts.join("\n").trim().to_owned();
                    return (kind.into(), (!message.is_empty()).then_some(message));
                }
            }
        }
        return ("(unparsed)".into(), None);
    }
    let first = lines[0];
    match first.find(':').filter(|&c| c > 0) {
        Some(c) => (first[..c].trim().into(), Some(first[c + 1..].trim().into())),
        None => ("(unparsed)".into(), None),
    }
}

pub(super) fn is_dotted_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
}
