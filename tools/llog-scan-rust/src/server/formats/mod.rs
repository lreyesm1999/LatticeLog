//! Import and export formats besides canonical JSONL: OTLP/JSON, structured JSON lines and raw text.
//!
//! Every imported record becomes a canonical `latticelog.jsonl` document that goes through
//! [`CanonicalImport`], so the store receives the same encoding as a canonical import. Exports read the
//! canonical documents of a store. The mappings follow the managed importers in `LatticeLog.OpenTelemetry`
//! (specs/otel-mapping.md), including the names of the fidelity losses they report.
use super::{exchange::CanonicalImport, now_nanos, store::Store, time_text, wire::severity_text};
use crate::{Result, invalid};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{Datelike, NaiveDate, NaiveTime};
use serde_json::{Number, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    io::{self, BufRead, Read, Write},
};

mod export;
mod json;
mod jsonl;
mod otlp;
mod text;

pub use export::*;
pub use json::*;
pub use jsonl::*;
use otlp::*;
pub use text::*;

pub const ATTR_IMPORT_ERROR: &str = "latticelog.import.error";
pub const ATTR_FILE: &str = "log.file.name";
pub const ATTR_NO_FINAL_NEWLINE: &str = "latticelog.raw.no_final_newline";
pub const ATTR_PARSE: &str = "latticelog.parse";
const PARSE_INHERITED_PREVIOUS: &str = "timestamp_not_found_inherited_previous";
const PARSE_INHERITED_NEXT: &str = "timestamp_not_found_inherited_next";
const PARSE_IMPORT_TIME: &str = "timestamp_not_found_import_time";
const MAX_LEADING_LINES: usize = 10_000;
const PREFIX_BYTES: usize = 256;
const MAX_LINE_BYTES: usize = 1 << 20;
const OTLP_MAX_BYTES: u64 = 256 * 1024 * 1024;
const OTLP_MAX_RECORDS: usize = 1_000_000;
const OTLP_MAX_ATTRIBUTES: usize = 1024;
const OTLP_MAX_DEPTH: usize = 16;
const FLAG_RAW: u8 = 2;
const FLAG_LOSSY: u8 = 4;

const TIME_KEYS: &[&str] = &["@t", "timestamp", "time", "ts", "@timestamp", "Timestamp"];
const LEVEL_KEYS: &[&str] = &["@l", "level", "severity", "lvl", "log.level", "Level"];
const MESSAGE_KEYS: &[&str] = &["@m", "msg", "message", "Message"];
const TEMPLATE_KEYS: &[&str] = &["@mt", "MessageTemplate"];
const EXCEPTION_KEYS: &[&str] = &["@x", "exception", "Exception", "error.stack"];
const TRACE_KEYS: &[&str] = &["trace_id", "traceId", "@tr", "TraceId"];
const SPAN_KEYS: &[&str] = &["span_id", "spanId", "@sp", "SpanId"];
const EVENT_KEYS: &[&str] = &["event", "event_name", "event.name", "EventName"];
const SERVICE_KEYS: &[&str] = &["service", "service.name", "Application"];

/// Places where a mapping could not keep full fidelity, counted by kind and printed in ordinal order.
#[derive(Default, Debug)]
pub struct Loss(BTreeMap<&'static str, u64>);

impl Loss {
    pub fn add(&mut self, what: &'static str, count: u64) {
        *self.0.entry(what).or_default() += count;
    }

    pub fn is_lossless(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for Loss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("lossless");
        }
        for (i, (key, count)) in self.0.iter().enumerate() {
            write!(f, "{}{key}={count}", if i == 0 { "" } else { ", " })?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportFormat {
    Otlp,
    Jsonl { preserve_raw: bool },
    Text,
}

impl ImportFormat {
    pub fn parse(name: &str, preserve_raw: bool) -> Option<Self> {
        Some(match name {
            "otlp-json" => Self::Otlp,
            "jsonl" => Self::Jsonl { preserve_raw },
            "text" => Self::Text,
            _ => return None,
        })
    }
}

/// Imports a non-canonical file. Returns the number of records written.
pub fn import(
    format: ImportFormat,
    input: impl Read,
    file_name: &str,
    service: Option<&str>,
    now: i64,
    store: &mut Store,
    loss: &mut Loss,
) -> Result<u64> {
    let mut input = io::BufReader::with_capacity(1 << 16, input);
    let mut writer = Writer::new(store)?;
    match format {
        ImportFormat::Otlp => import_otlp(&mut input, &mut writer, loss)?,
        ImportFormat::Jsonl { preserve_raw } => {
            import_jsonl(&mut input, preserve_raw, service, now, &mut writer, loss)?;
        }
        ImportFormat::Text => {
            import_text(&mut input, file_name, service, now, None, &mut writer)?;
        }
    }
    writer.finish()
}

/// How a log file is read, by format (the names of the managed `LogFormat`, as checkpoints record them).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogFormat {
    LatticeJsonl,
    OtlpJsonLines,
    OtlpJsonDocument,
    Structlog,
    SerilogClef,
    Pino,
    GenericJson,
    Text,
}

impl LogFormat {
    pub const ALL: [LogFormat; 8] = [
        Self::LatticeJsonl,
        Self::OtlpJsonLines,
        Self::OtlpJsonDocument,
        Self::Structlog,
        Self::SerilogClef,
        Self::Pino,
        Self::GenericJson,
        Self::Text,
    ];

    /// The checkpoint name (`LatticeJsonl`, `Text`, ...).
    pub fn id(self) -> &'static str {
        match self {
            Self::LatticeJsonl => "LatticeJsonl",
            Self::OtlpJsonLines => "OtlpJsonLines",
            Self::OtlpJsonDocument => "OtlpJsonDocument",
            Self::Structlog => "Structlog",
            Self::SerilogClef => "SerilogClef",
            Self::Pino => "Pino",
            Self::GenericJson => "GenericJson",
            Self::Text => "Text",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.id() == id)
    }

    /// The name shown in previews.
    pub fn name(self) -> &'static str {
        match self {
            Self::LatticeJsonl => "latticelog.jsonl",
            Self::OtlpJsonLines => "otlp-json (one request per line)",
            Self::OtlpJsonDocument => "otlp-json (single document)",
            Self::Structlog => "structlog json",
            Self::SerilogClef => "serilog clef",
            Self::Pino => "pino",
            Self::GenericJson => "generic json lines",
            Self::Text => "plain text",
        }
    }

    /// The managed importer that converts this format (specs/local-sources.md, "Migration").
    pub fn importer(self) -> &'static str {
        match self {
            Self::LatticeJsonl => "JsonlExchangeReader",
            Self::OtlpJsonLines | Self::OtlpJsonDocument => "OtlpJson",
            Self::Text => "RawTextImporter",
            _ => "StructuredJsonlImporter",
        }
    }
}

/// What one range of a file produced.
pub struct RangeOutcome {
    /// Records produced from the range, including the ones skipped because an interrupted run stored them.
    pub produced: u64,
    pub written: u64,
    /// Lines that could not be parsed, kept as text records.
    pub unparsed: u64,
    /// The last explicit raw-text timestamp after this range (the previous one when it had none).
    pub last_text_time: Option<i64>,
}

pub struct RangeOptions<'a> {
    pub file_name: &'a str,
    /// `service.name` for records that carry none (structured JSON and text).
    pub service: Option<&'a str>,
    pub now: i64,
    pub previous_text_time: Option<i64>,
    /// latticelog.jsonl definition lines (header, contexts, schemas) before the range.
    pub defs: &'a [String],
    /// Records of the range an interrupted run already stored.
    pub skip: u64,
}

/// Imports one range of complete lines of a file (or a whole OTLP document) into `store`.
pub fn import_range(
    format: LogFormat,
    input: impl Read,
    options: &RangeOptions<'_>,
    new_defs: &mut Vec<String>,
    store: &mut Store,
    loss: &mut Loss,
) -> Result<RangeOutcome> {
    let mut input = io::BufReader::with_capacity(1 << 16, input);
    let mut writer = Writer::new(store)?;
    writer.skip = options.skip;
    writer.last_text_time = options.previous_text_time;
    let (service, now) = (options.service, options.now);
    match format {
        LogFormat::Text => import_text(
            &mut input,
            options.file_name,
            service,
            now,
            options.previous_text_time,
            &mut writer,
        )?,
        LogFormat::LatticeJsonl => import_canonical_lines(
            &mut input,
            options.defs,
            new_defs,
            service,
            now,
            &mut writer,
            loss,
        )?,
        LogFormat::OtlpJsonLines => import_otlp_lines(&mut input, service, now, &mut writer, loss)?,
        LogFormat::OtlpJsonDocument => import_otlp(&mut input, &mut writer, loss)?,
        _ => import_jsonl(&mut input, false, service, now, &mut writer, loss)?,
    }
    let outcome = RangeOutcome {
        produced: writer.produced,
        written: writer.written,
        unparsed: writer.unparsed,
        last_text_time: writer.last_text_time,
    };
    writer.finish()?;
    Ok(outcome)
}

/// Detects a log file's format from its first lines (read-only, bounded), as the managed `FormatSniffer` does.
/// Returns the format, the sampled and JSON-object line counts, and the reason.
pub fn detect(
    head: &[u8],
    whole_file: bool,
    max_lines: usize,
) -> (LogFormat, usize, usize, String) {
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut rest = head;
    while !rest.is_empty() && lines.len() < max_lines {
        match rest.iter().position(|&b| b == b'\n') {
            Some(newline) => {
                let mut line = &rest[..newline];
                while let Some(stripped) = line.strip_suffix(b"\r") {
                    line = stripped;
                }
                lines.push(line);
                rest = &rest[newline + 1..];
            }
            None => {
                if whole_file {
                    lines.push(rest);
                }
                break;
            }
        }
    }
    let lines: Vec<&[u8]> = lines
        .into_iter()
        .filter(|l| l.iter().any(|&b| b != b' ' && b != b'\t'))
        .collect();
    let start = String::from_utf8_lossy(&head[..head.len().min(4096)]).into_owned();
    if lines.is_empty() {
        if start.trim_start().starts_with('{') && start.contains("\"resourceLogs\"") {
            return (
                LogFormat::OtlpJsonDocument,
                0,
                0,
                "single JSON document with resourceLogs".into(),
            );
        }
        return (LogFormat::Text, 0, 0, "no complete line to sample".into());
    }
    let count = lines.len();
    let parse = |line: &[u8]| match Json::parse(line, 64) {
        Ok((value @ Json::Object(_), end))
            if line[end..]
                .iter()
                .all(|b| matches!(b, b' ' | b'\t' | b'\r')) =>
        {
            Some(value)
        }
        _ => None,
    };
    match parse(lines[0]) {
        Some(first) => {
            if first.get("type") == Some(&Json::String("header".into()))
                && first.get("format") == Some(&Json::String("latticelog.jsonl".into()))
            {
                return (
                    LogFormat::LatticeJsonl,
                    count,
                    count,
                    "latticelog.jsonl header line".into(),
                );
            }
            if first.get("resourceLogs").is_some() {
                return (
                    LogFormat::OtlpJsonLines,
                    count,
                    count,
                    "each line is an OTLP ExportLogsServiceRequest".into(),
                );
            }
        }
        None => {
            let trimmed = lines[0]
                .iter()
                .skip_while(|&&b| b == b' ')
                .copied()
                .collect::<Vec<_>>();
            if trimmed.starts_with(b"{") && start.contains("\"resourceLogs\"") {
                return (
                    LogFormat::OtlpJsonDocument,
                    count,
                    0,
                    "multi-line JSON document with resourceLogs".into(),
                );
            }
        }
    }
    let (mut json, mut clef, mut pino, mut structlog) = (0, 0, 0, 0);
    for line in &lines {
        let Some(value) = parse(line) else { continue };
        json += 1;
        let has = |key: &str| value.get(key).is_some();
        if has("@t") || has("@mt") || has("@m") {
            clef += 1;
        } else if matches!(value.get("level"), Some(Json::Number(_)))
            && (has("time") || has("pid") || has("hostname"))
        {
            pino += 1;
        } else if has("event") && (has("level") || has("log_level") || has("timestamp")) {
            structlog += 1;
        }
    }
    // Tracebacks or banners between JSON lines are kept as text records; the file is still JSON lines.
    if json * 2 < count {
        let reason = if json == 0 {
            "no line is a JSON object".into()
        } else {
            format!("only {json} of {count} sampled lines are JSON objects")
        };
        return (LogFormat::Text, count, json, reason);
    }
    let reason = format!("{json} of {count} sampled lines are JSON objects");
    if clef * 2 >= json {
        (
            LogFormat::SerilogClef,
            count,
            json,
            reason + "; @t/@mt/@m keys",
        )
    } else if pino * 2 >= json {
        (
            LogFormat::Pino,
            count,
            json,
            reason + "; numeric level with time/pid/hostname",
        )
    } else if structlog * 2 >= json {
        (
            LogFormat::Structlog,
            count,
            json,
            reason + "; event + level/timestamp keys",
        )
    } else {
        (LogFormat::GenericJson, count, json, reason)
    }
}

/// The top-level keys of a JSON-object line, in order; `None` when the line is not one.
pub fn json_keys(line: &[u8]) -> Option<Vec<String>> {
    match Json::parse(line, 64).ok()?.0 {
        Json::Object(fields) => Some(fields.into_iter().map(|(key, _)| key).collect()),
        _ => None,
    }
}

/// Where a top-level JSON key lands in the record (for migration previews). The first matching key of each kind wins.
pub fn describe_key(key: &str) -> &'static str {
    if TIME_KEYS.contains(&key) {
        "time"
    } else if LEVEL_KEYS.contains(&key) {
        "severity"
    } else if MESSAGE_KEYS.contains(&key) {
        "body (message)"
    } else if TEMPLATE_KEYS.contains(&key) {
        "attribute message_template"
    } else if EXCEPTION_KEYS.contains(&key) {
        "exception (type parsed from the text, Python tracebacks included)"
    } else if TRACE_KEYS.contains(&key) {
        "trace_id"
    } else if SPAN_KEYS.contains(&key) {
        "span_id"
    } else if EVENT_KEYS.contains(&key) {
        "event name when identifier-like, else body (message)"
    } else if SERVICE_KEYS.contains(&key) {
        "service.name"
    } else {
        "attribute (typed)"
    }
}

/// The last explicit raw-text timestamp in `[0, end)` of a file, searching backwards.
pub fn find_last_timestamp(file: &mut (impl Read + io::Seek), end: u64) -> io::Result<Option<i64>> {
    const BLOCK: u64 = 64 * 1024;
    let at_start = |bytes: &[u8]| {
        let prefix = &bytes[..bytes.len().min(PREFIX_BYTES)];
        let line = prefix.split(|&b| b == b'\n').next().unwrap_or_default();
        parse_prefix(line).0
    };
    let mut position = end;
    let mut chunk = Vec::new();
    while position > 0 {
        let start = position.saturating_sub(BLOCK);
        // Overlap the next block so a line starting across the boundary still has its full parse window.
        let len = (BLOCK + PREFIX_BYTES as u64).min(end - start) as usize;
        chunk.resize(len, 0);
        file.seek(io::SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        let limit = (position - start) as usize;
        let mut search = &chunk[..limit];
        while let Some(newline) = search.iter().rposition(|&b| b == b'\n') {
            if let Some(time) = at_start(&chunk[newline + 1..]) {
                return Ok(Some(time));
            }
            search = &search[..newline];
        }
        if start == 0 {
            return Ok(at_start(&chunk));
        }
        position = start;
    }
    Ok(None)
}

// ------------------------------------------------------------------ canonical documents

/// One record before it gets a canonical sequence number.
#[derive(Default)]
struct Record {
    time: i64,
    observed: i64,
    severity: u8,
    event: Option<String>,
    event_id: u32,
    body: Option<Value>,
    attributes: Vec<Value>,
    trace: Option<String>,
    span: Option<String>,
    trace_flags: u8,
    operation_id: Option<String>,
    parent_operation_id: Option<String>,
    correlation_id: Option<String>,
    exception: Option<Value>,
    context: i32,
    flags: u8,
}

impl Record {
    fn document(self, sequence: u64) -> Value {
        let mut doc = json!({"type": "record", "seq": sequence.to_string(), "time": time_text(self.time),
            "severity_number": self.severity});
        if self.observed != 0 {
            doc["observed_time"] = json!(time_text(self.observed));
        }
        if self.event_id != 0 {
            doc["event_id"] = json!(self.event_id);
        }
        if let Some(event) = self.event {
            doc["event"] = json!(event);
        }
        if let Some(body) = self.body {
            doc["body"] = body;
        }
        if !self.attributes.is_empty() {
            doc["attributes"] = Value::Array(self.attributes);
        }
        if let Some(trace) = self.trace {
            doc["trace_id"] = json!(trace);
        }
        if let Some(span) = self.span {
            doc["span_id"] = json!(span);
        }
        if self.trace_flags != 0 {
            doc["trace_flags"] = json!(self.trace_flags);
        }
        for (key, value) in [
            ("operation_id", self.operation_id),
            ("parent_operation_id", self.parent_operation_id),
            ("correlation_id", self.correlation_id),
        ] {
            if let Some(value) = value {
                doc[key] = json!(value);
            }
        }
        if let Some(exception) = self.exception {
            doc["exception"] = exception;
        }
        if self.context != 0 {
            doc["context"] = json!(self.context);
        }
        if self.flags != 0 {
            doc["flags"] = json!(self.flags);
        }
        doc
    }
}

struct Writer<'s> {
    import: CanonicalImport,
    store: &'s mut Store,
    contexts: i32,
    /// Records produced from the input, written or skipped.
    produced: u64,
    /// Records already stored by an interrupted run: produced but not written again.
    skip: u64,
    written: u64,
    unparsed: u64,
    /// Time of the last raw-text line that carried its own timestamp.
    last_text_time: Option<i64>,
}

impl<'s> Writer<'s> {
    fn new(store: &'s mut Store) -> Result<Self> {
        let mut writer = Self {
            import: CanonicalImport::default(),
            store,
            contexts: 0,
            produced: 0,
            skip: 0,
            written: 0,
            unparsed: 0,
            last_text_time: None,
        };
        writer.push(&json!({"type": "header", "format": "latticelog.jsonl", "version": 1}))?;
        Ok(writer)
    }

    fn push(&mut self, document: &Value) -> Result<()> {
        self.import.push(document, true, self.store)
    }

    fn context(
        &mut self,
        kind: &str,
        name: Option<&str>,
        attributes: Vec<Value>,
        parent: i32,
    ) -> Result<i32> {
        self.contexts += 1;
        let mut doc = json!({"type": "context", "ref": self.contexts, "kind": kind, "attributes": attributes});
        if parent != 0 {
            doc["parent"] = json!(parent);
        }
        if let Some(name) = name {
            doc["name"] = json!(name);
        }
        self.push(&doc)?;
        Ok(self.contexts)
    }

    fn resource(&mut self, service: Option<&str>) -> Result<i32> {
        let attributes = service
            .filter(|s| !s.is_empty())
            .map(|s| vec![json!(["service.name", s])])
            .unwrap_or_default();
        self.context("Resource", None, attributes, 0)
    }

    fn record(&mut self, record: Record) -> Result<()> {
        self.produced += 1;
        let has = |key: &str| record.attributes.iter().any(|pair| pair[0] == key);
        if record.flags & FLAG_RAW != 0 && !has(ATTR_PARSE) {
            self.last_text_time = Some(record.time);
        }
        if self.produced <= self.skip {
            return Ok(());
        }
        if record.flags & FLAG_LOSSY != 0 && has(ATTR_IMPORT_ERROR) {
            self.unparsed += 1;
        }
        self.written += 1;
        let doc = record.document(self.written);
        self.push(&doc)
    }

    /// A canonical record line of the input. Fails without counting it when the record is invalid, so the caller
    /// can keep the line as text instead.
    fn canonical(&mut self, mut document: Value) -> Result<()> {
        if self.produced < self.skip {
            self.produced += 1;
            return Ok(());
        }
        document["seq"] = json!((self.written + 1).to_string());
        self.push(&document)?;
        self.produced += 1;
        self.written += 1;
        let lossy = document["flags"].as_u64().unwrap_or_default() & u64::from(FLAG_LOSSY) != 0;
        if lossy
            && document["attributes"]
                .as_array()
                .is_some_and(|pairs| pairs.iter().any(|p| p[0] == ATTR_IMPORT_ERROR))
        {
            self.unparsed += 1;
        }
        Ok(())
    }

    fn finish(self) -> Result<u64> {
        self.import.finish(self.store)
    }
}

fn pair(key: &str, value: Value) -> Value {
    json!([key, value])
}

fn bytes_value(bytes: &[u8]) -> Value {
    json!({"$bytes": STANDARD.encode(bytes)})
}

fn float_value(number: f64) -> Value {
    if number.is_nan() {
        // double.Parse("NaN") in .NET yields the negative quiet NaN.
        let bits = if number.to_bits() == f64::NAN.to_bits() {
            0xFFF8_0000_0000_0000u64
        } else {
            number.to_bits()
        };
        json!({"$f64bits": format!("{bits:016x}")})
    } else if number.is_infinite() {
        json!({"$f64": if number > 0.0 { "Infinity" } else { "-Infinity" }})
    } else {
        Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

// ------------------------------------------------------------------ lines

/// Reads one line of at most [`MAX_LINE_BYTES`] without its `\n`. Returns whether it ended with a newline.
fn next_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> Result<Option<bool>> {
    next_line_up_to(input, line, MAX_LINE_BYTES)
}

fn next_line_up_to(
    input: &mut impl BufRead,
    line: &mut Vec<u8>,
    max: usize,
) -> Result<Option<bool>> {
    line.clear();
    let size = input.take(max as u64 + 1).read_until(b'\n', line)?;
    if size == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        return Ok(Some(true));
    }
    if line.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Line longer than {max} bytes."),
        ));
    }
    Ok(Some(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_cover_common_log_forms() {
        let base = 1_704_110_400_000_000_000; // 2024-01-01T12:00:00Z
        assert_eq!(parse_timestamp("2024-01-01T12:00:00Z"), Some(base));
        assert_eq!(parse_timestamp("2024-01-01 12:00:00"), Some(base));
        assert_eq!(
            parse_timestamp("2024-01-01T12:00:00,5"),
            Some(base + 500_000_000)
        );
        assert_eq!(
            parse_timestamp("2024-01-01T12:00:00.123456789Z"),
            Some(base + 123_456_789)
        );
        assert_eq!(parse_timestamp("2024-01-01T13:00:00+0100"), Some(base));
        assert_eq!(parse_timestamp("2024-01-01T07:00:00-05:00"), Some(base));
        assert_eq!(parse_timestamp("2024/01/01 12:00"), Some(base));
        assert_eq!(
            parse_timestamp("2024-01-01"),
            Some(base - 12 * 3_600_000_000_000)
        );
        assert_eq!(parse_timestamp("2024-13-01"), None);
        assert_eq!(parse_timestamp("2024-01-01T12:00:00.1234567890Z"), None);
        assert_eq!(parse_timestamp("INFO"), None);
    }

    #[test]
    fn raw_lines_read_the_common_log_timestamp_formats() {
        // 2024-03-10T15:00:00Z: year-less formats resolve against it.
        let now = 1_710_082_800_000_000_000;
        let at = |line: &str| match parse_line_start(line.as_bytes(), now) {
            (Some(LineTime::At(time)), level) => (time, level),
            other => panic!("{line:?}: {other:?}"),
        };
        let t = |text: &str| parse_timestamp(text).unwrap();
        let noon = t("2024-01-05T12:00:00Z");
        assert_eq!(at("2024-01-05 13:00:00 +01:00 INFO x"), (noon, 9));
        assert_eq!(at("Jan  5 12:00:00 host app: ERROR boom"), (noon, 17));
        assert_eq!(at("Wed Jan  5 12:00:00 2024 WARN"), (noon, 13));
        assert_eq!(at("Fri, 05 Jan 2024 12:00:00 GMT ERROR boom"), (noon, 17));
        assert_eq!(at("Jan 5, 2024 12:00:00 PM INFO started").0, noon);
        assert_eq!(at("5 January 2024 12:00:00 INFO").0, noon);
        assert_eq!(
            at("127.0.0.1 - - [05/Jan/2024:12:00:00 +0000] \"GET /\"").0,
            noon
        );
        assert_eq!(at("[05/Jan/2024:07:00:00 -0500] \"GET /\"").0, noon);
        assert_eq!(at("05.01.2024 12:00:00 INFO").0, noon);
        assert_eq!(at("01/05/2024 12:00:00 PM INFO").0, noon);
        assert_eq!(at("25/12/2023 08:30:00").0, t("2023-12-25T08:30:00Z"));
        assert_eq!(
            at("I0105 12:00:00.250000    1 main.go:10] ready"),
            (t("2024-01-05T12:00:00.25Z"), 9)
        );
        assert_eq!(
            at("E1231 23:59:59 bad").0,
            t("2023-12-31T23:59:59Z"),
            "December is last year"
        );
        assert_eq!(at("1704456000.5 INFO tick").0, t("2024-01-05T12:00:00.5Z"));
        assert_eq!(at("1704456000000 tick").0, noon);
        assert_eq!(at("1704456000 ERROR tick"), (noon, 17));
        // Not timestamps.
        for line in [
            "1704456000 rows copied",
            "May 5 people came",
            "Mon is a day",
            "42 items",
            "  at Foo.Bar()",
        ] {
            assert_eq!(parse_line_start(line.as_bytes(), now).0, None, "{line}");
        }
    }

    #[test]
    fn a_time_of_day_takes_the_date_of_the_previous_line() {
        let (time, level) = parse_line_start(b"23:59:58.5 INFO late", 0);
        assert_eq!(level, 9);
        let LineTime::TimeOfDay {
            nanos,
            offset_seconds: 0,
        } = time.unwrap()
        else {
            panic!()
        };
        assert_eq!(
            nanos,
            (23 * 3600 + 59 * 60 + 58) * 1_000_000_000 + 500_000_000
        );
        let previous = parse_timestamp("2024-01-05T23:00:00Z").unwrap();
        let resolve = |line: &str| {
            parse_line_start(line.as_bytes(), 0)
                .0
                .unwrap()
                .resolve(Some(previous), 0)
        };
        assert_eq!(
            resolve("23:30:00 x"),
            parse_timestamp("2024-01-05T23:30:00Z").unwrap()
        );
        assert_eq!(
            resolve("00:05:00 x"),
            parse_timestamp("2024-01-06T00:05:00Z").unwrap(),
            "past midnight"
        );
        assert_eq!(
            resolve("11:00:00 PM x"),
            parse_timestamp("2024-01-05T23:00:00Z").unwrap()
        );
    }

    #[test]
    fn raw_prefix_reads_date_and_time_separated_by_a_space() {
        let (time, level) = parse_prefix(b"2024-01-01 12:00:00 INFO hello");
        assert_eq!(time, Some(1_704_110_400_000_000_000));
        assert_eq!(level, 9);
        let (time, level) =
            parse_prefix(b"\x1b[2m2024-01-01T12:00:05Z\x1b[0m [\x1b[31mERROR\x1b[0m] boom");
        assert_eq!(time, Some(1_704_110_405_000_000_000));
        assert_eq!(level, 17);
        assert_eq!(parse_prefix(b"  at Foo.Bar()"), (None, 0));
        assert_eq!(parse_prefix(b"Warning: disk"), (None, 13));
    }

    #[test]
    fn severity_names_and_numbers() {
        assert_eq!(parse_severity("Information"), Some(9));
        assert_eq!(parse_severity("warn3"), Some(15));
        assert_eq!(parse_severity("17"), Some(17));
        assert_eq!(parse_severity("30"), None);
        assert_eq!(parse_severity("INFO5"), None);
        assert_eq!(parse_severity("nope"), None);
    }

    #[test]
    fn exception_text_finds_the_python_exception_line() {
        let text = "Traceback (most recent call last):\n  File \"a.py\", line 1, in <module>\n    boom()\nhttpx.HTTPStatusError: 500 error\nmore";
        assert_eq!(
            parse_exception_text(text),
            (
                "httpx.HTTPStatusError".into(),
                Some("500 error\nmore".into())
            )
        );
        assert_eq!(
            parse_exception_text("System.InvalidOperationException: bad\n   at X"),
            (
                "System.InvalidOperationException".into(),
                Some("bad".into())
            )
        );
        assert_eq!(
            parse_exception_text("no colon"),
            ("(unparsed)".into(), None)
        );
    }

    #[test]
    fn json_keeps_member_order_duplicates_and_number_text() {
        // A surrogate pair escape: backslash, "ud83d", backslash, "ude00".
        let input = format!(
            "{{\"b\":1,\"a\":2.50,\"b\":\"{0}ud83d{0}ude00\"}} tail",
            '\\'
        );
        let (value, end) = Json::parse(input.as_bytes(), 64).unwrap();
        assert_eq!(end, 36);
        assert_eq!(
            value,
            Json::Object(vec![
                ("b".into(), Json::Number("1".into())),
                ("a".into(), Json::Number("2.50".into())),
                ("b".into(), Json::String("😀".into())),
            ])
        );
        assert!(Json::parse(b"[[[1]]]", 2).is_err());
        assert!(Json::parse(b"{\"a\":01}", 64).is_err());
    }

    #[test]
    fn structured_lines_map_known_keys() {
        let mut loss = Loss::default();
        let line = br#"{"@t":"2024-01-01T12:00:00Z","@l":"Warning","@mt":"Hi {Name}","@m":"Hi Bo","Name":"Bo","n":3,"x":1.0,"trace_id":"0AF7651916CD43DD8448EB211C80319C"}"#;
        let (record, service) = parse_structured(line, 7, &mut loss).unwrap();
        assert_eq!(record.time, 1_704_110_400_000_000_000);
        assert_eq!(record.severity, 13);
        assert_eq!(record.body, Some(json!("Hi Bo")));
        assert_eq!(
            record.trace.as_deref(),
            Some("0af7651916cd43dd8448eb211c80319c")
        );
        assert_eq!(
            record.attributes,
            vec![
                json!(["Name", "Bo"]),
                json!(["n", 3]),
                json!(["x", 1.0]),
                json!(["message_template", "Hi {Name}"])
            ]
        );
        assert!(service.is_none());
        assert!(loss.is_lossless());
        let (record, _) = parse_structured(
            br#"{"event":"user_login","level":30,"time":1704110400000}"#,
            7,
            &mut loss,
        )
        .unwrap();
        assert_eq!(record.event.as_deref(), Some("user_login"));
        assert_eq!(record.severity, 9);
        assert_eq!(record.time, 1_704_110_400_000_000_000);
    }
}
