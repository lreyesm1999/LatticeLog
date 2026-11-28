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

// ------------------------------------------------------------------ structured JSON lines

fn import_jsonl(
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

fn parse_structured(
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
fn hex_id(text: &str, len: usize) -> Option<Option<String>> {
    let lower = text.to_ascii_lowercase();
    if lower.len() != len || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(lower.bytes().any(|b| b != b'0').then_some(lower))
}

fn json_time(value: &Json) -> Option<i64> {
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

fn json_level(value: &Json) -> Option<u8> {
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

fn integer(text: &str) -> Option<i64> {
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

fn is_dotted_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
}

// ------------------------------------------------------------------ raw text

fn import_text(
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

const DAY_NANOS: i64 = 86_400_000_000_000;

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
fn line_timestamp(parts: &[&str], now: i64) -> Option<(LineTime, usize, Option<u8>)> {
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
fn access_log_time(parts: &[&str]) -> Option<(i64, usize)> {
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
fn named_month(parts: &[&str], now: i64) -> Option<(LineTime, usize, Option<u8>)> {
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

fn number(text: &str, min: usize, max: usize) -> Option<u32> {
    (text.len() >= min && text.len() <= max && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn month_name(text: &str) -> Option<u32> {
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

fn weekday(text: &str) -> bool {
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
fn clock(text: &str) -> Option<(u32, u32, u32, i64)> {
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
fn meridiem((h, m, s, ns): (u32, u32, u32, i64), text: &str) -> Option<(u32, u32, u32, i64)> {
    match text.to_ascii_uppercase().as_str() {
        "AM" if (1..=12).contains(&h) => Some((h % 12, m, s, ns)),
        "PM" if (1..=12).contains(&h) => Some((h % 12 + 12, m, s, ns)),
        _ => None,
    }
}

/// A zone token: `Z`, `UTC`, `GMT`, `±hh:mm`, `±hhmm` or `±hh`. Returns the offset in seconds.
fn zone(text: &str) -> Option<i64> {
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

fn offset_text(seconds: i64) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.abs();
    format!("{sign}{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn build(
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
fn yearless(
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
fn epoch(text: &str, level_follows: bool) -> Option<i64> {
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

// ------------------------------------------------------------------ OTLP/JSON import

struct OtlpRecord {
    record: Record,
    resource: usize,
    scope: Option<usize>,
}

struct OtlpRequest {
    resources: Vec<Vec<Value>>,
    scopes: Vec<(String, Vec<Value>, usize)>,
    records: Vec<OtlpRecord>,
}

fn import_otlp(input: &mut impl BufRead, writer: &mut Writer<'_>, loss: &mut Loss) -> Result<()> {
    let mut data = Vec::new();
    input.take(OTLP_MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > OTLP_MAX_BYTES {
        return Err(otlp_error(format!(
            "OTLP payload exceeds {OTLP_MAX_BYTES} bytes."
        )));
    }
    let request = parse_otlp(&data, loss)?;
    write_otlp(request, writer)
}

/// One OTLP/JSON ExportLogsServiceRequest. Its losses are added to `loss` only when the whole request parses.
fn parse_otlp(data: &[u8], loss: &mut Loss) -> Result<OtlpRequest> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let (root, end) = Json::parse(data, OTLP_MAX_DEPTH * 4 + 16).map_err(otlp_error)?;
    if !data[end..].iter().all(u8::is_ascii_whitespace) {
        return Err(otlp_error("unexpected data after the OTLP document"));
    }
    let resource_logs = root
        .get("resourceLogs")
        .ok_or_else(|| otlp_error("Missing resourceLogs."))?;
    let mut local = Loss::default();
    let mut request = OtlpRequest {
        resources: Vec::new(),
        scopes: Vec::new(),
        records: Vec::new(),
    };
    for resource_log in resource_logs.array()? {
        let attributes = match resource_log
            .get("resource")
            .and_then(|r| r.get("attributes"))
        {
            Some(attributes) => read_attributes(attributes, 0)?,
            None => Vec::new(),
        };
        request.resources.push(attributes);
        let resource = request.resources.len() - 1;
        let Some(scope_logs) = resource_log.get("scopeLogs") else {
            continue;
        };
        for scope_log in scope_logs.array()? {
            let mut scope = None;
            if let Some(definition) = scope_log.get("scope")
                && let Some(Json::String(name)) = definition.get("name")
                && !name.is_empty()
                && name != "latticelog"
            {
                let mut attributes = Vec::new();
                if let Some(Json::String(version)) = definition.get("version") {
                    attributes.push(pair("otel.scope.version", json!(version)));
                }
                if let Some(extra) = definition.get("attributes") {
                    attributes.extend(read_attributes(extra, 0)?);
                }
                request.scopes.push((name.clone(), attributes, resource));
                scope = Some(request.scopes.len() - 1);
            }
            let Some(log_records) = scope_log.get("logRecords") else {
                continue;
            };
            for log_record in log_records.array()? {
                if request.records.len() >= OTLP_MAX_RECORDS {
                    return Err(otlp_error(format!(
                        "More than {OTLP_MAX_RECORDS} records in one request."
                    )));
                }
                request.records.push(OtlpRecord {
                    record: otlp_record(log_record, &mut local)?,
                    resource,
                    scope,
                });
            }
        }
    }
    for (what, count) in local.0 {
        loss.add(what, count);
    }
    Ok(request)
}

fn write_otlp(request: OtlpRequest, writer: &mut Writer<'_>) -> Result<()> {
    let OtlpRequest {
        mut resources,
        mut scopes,
        records,
    } = request;
    let mut resource_ids = vec![0; resources.len()];
    let mut scope_ids = vec![0; scopes.len()];
    for OtlpRecord {
        mut record,
        resource,
        scope,
    } in records
    {
        if resource_ids[resource] == 0 {
            let attributes = std::mem::take(&mut resources[resource]);
            resource_ids[resource] = writer.context("Resource", None, attributes, 0)?;
        }
        record.context = resource_ids[resource];
        if let Some(scope) = scope {
            if scope_ids[scope] == 0 {
                let (name, attributes, _) = std::mem::take(&mut scopes[scope]);
                scope_ids[scope] =
                    writer.context("Scope", Some(&name), attributes, resource_ids[resource])?;
            }
            record.context = scope_ids[scope];
        }
        writer.record(record)?;
    }
    Ok(())
}

/// A line that could not be parsed, kept as a text record (flag LossyImport) so nothing is dropped.
fn lossy_line(line: &[u8], error: &str, number: i64, context: i32, now: i64) -> Record {
    Record {
        time: now,
        observed: now,
        flags: FLAG_LOSSY,
        context,
        body: Some(json!(String::from_utf8_lossy(line))),
        attributes: vec![
            pair(ATTR_IMPORT_ERROR, json!(error)),
            pair("latticelog.import.line", json!(number)),
        ],
        ..Record::default()
    }
}

/// OTLP/JSON with one ExportLogsServiceRequest per line (the collector's file exporter).
fn import_otlp_lines(
    input: &mut impl BufRead,
    service: Option<&str>,
    now: i64,
    writer: &mut Writer<'_>,
    loss: &mut Loss,
) -> Result<()> {
    let mut service_context = 0;
    let mut number = 0i64;
    let mut line = Vec::new();
    while next_line_up_to(input, &mut line, 64 << 20)?.is_some() {
        number += 1;
        if line.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r')) {
            continue;
        }
        match parse_otlp(&line, loss) {
            Ok(request) => write_otlp(request, writer)?,
            Err(error) => {
                loss.add("unparseable_otlp_line_kept_as_text", 1);
                if service_context == 0 {
                    service_context = writer.resource(service)?;
                }
                let record = lossy_line(&line, &error.to_string(), number, service_context, now);
                writer.record(record)?;
            }
        }
    }
    Ok(())
}

/// latticelog.jsonl read incrementally: `defs` are the header, context and schema lines of earlier ranges, new
/// definition lines are appended to `new_defs`, and a line that does not parse is kept as text.
fn import_canonical_lines(
    input: &mut impl BufRead,
    defs: &[String],
    new_defs: &mut Vec<String>,
    service: Option<&str>,
    now: i64,
    writer: &mut Writer<'_>,
    loss: &mut Loss,
) -> Result<()> {
    // The file's own context references stay apart from the ones this writer creates for text records.
    writer.contexts = 1 << 30;
    let mut saw_header = false;
    for definition in defs {
        let Ok(document) = serde_json::from_str::<Value>(definition) else {
            continue;
        };
        if document["type"] == "header" {
            saw_header = true;
        } else if writer.import.push(&document, false, writer.store).is_err() {
            continue;
        }
    }
    let mut service_context = 0;
    let mut number = 0i64;
    let mut line = Vec::new();
    while next_line_up_to(input, &mut line, 16 << 20)?.is_some() {
        number += 1;
        let mut end = line.len();
        while end > 0 && line[end - 1] == b'\r' {
            end -= 1;
        }
        let text = &line[..end];
        if text.is_empty() {
            continue;
        }
        let outcome = (|| -> std::result::Result<(), String> {
            let document: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
            let kind = document["type"].as_str().unwrap_or_default().to_owned();
            if kind == "header" {
                if document["format"] != "latticelog.jsonl" {
                    return Err("Unknown exchange format.".into());
                }
                if document["version"] != 1 {
                    return Err("Unsupported exchange version.".into());
                }
                saw_header = true;
                new_defs.push(String::from_utf8_lossy(text).into_owned());
                return Ok(());
            }
            if !saw_header {
                return Err("latticelog.jsonl must start with a header line.".into());
            }
            match kind.as_str() {
                "schema" | "context" => {
                    writer
                        .import
                        .push(&document, false, writer.store)
                        .map_err(|e| e.to_string())?;
                    new_defs.push(String::from_utf8_lossy(text).into_owned());
                    Ok(())
                }
                "record" => writer.canonical(document).map_err(|e| e.to_string()),
                other => Err(format!("Unknown line type '{other}'.")),
            }
        })();
        if let Err(error) = outcome {
            loss.add("unparseable_jsonl_exchange_line_kept_as_text", 1);
            if service_context == 0 {
                service_context = writer.resource(service)?;
            }
            writer.record(lossy_line(text, &error, number, service_context, now))?;
        }
    }
    Ok(())
}

fn otlp_error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn otlp_record(value: &Json, loss: &mut Loss) -> Result<Record> {
    let mut record = Record::default();
    if let Some(time) = value.get("timeUnixNano") {
        record.time = otlp_int(time)?;
    }
    if let Some(time) = value.get("observedTimeUnixNano") {
        record.observed = otlp_int(time)?;
    }
    if record.time == 0 && record.observed != 0 {
        record.time = record.observed;
        loss.add("time_missing_used_observed", 1);
    }
    match value.get("severityNumber") {
        Some(Json::Number(n)) if integer(n).is_some_and(|n| (0..=24).contains(&n)) => {
            record.severity = integer(n).unwrap() as u8;
        }
        _ => {
            if let Some(Json::String(text)) = value.get("severityText")
                && let Some(level) = parse_severity(text)
            {
                record.severity = level;
            }
        }
    }
    if let Some(Json::String(name)) = value.get("eventName")
        && !name.is_empty()
    {
        record.event = Some(name.clone());
    }
    if let Some(body) = value.get("body") {
        record.body = Some(any_value(body, 0)?);
    }
    let attributes = match value.get("attributes") {
        Some(attributes) => read_attributes(attributes, 0)?,
        None => Vec::new(),
    };
    let (mut exception_type, mut exception_message, mut exception_stack) = (None, None, None);
    for attribute in attributes {
        let key = attribute[0].as_str().unwrap_or_default();
        let value = &attribute[1];
        let text = value.as_str().map(str::to_owned);
        match key {
            "latticelog.event.id"
                if value
                    .as_i64()
                    .is_some_and(|n| n > 0 && n <= i64::from(u32::MAX)) =>
            {
                record.event_id = value.as_i64().unwrap() as u32;
            }
            "latticelog.event.version" | "latticelog.seq" => {}
            "latticelog.operation_id" if text.is_some() => record.operation_id = text,
            "latticelog.parent_operation_id" if text.is_some() => {
                record.parent_operation_id = text;
            }
            "latticelog.correlation_id" if text.is_some() => record.correlation_id = text,
            "exception.type" if text.is_some() => exception_type = text,
            "exception.message" if text.is_some() => exception_message = text,
            "exception.stacktrace" if text.is_some() => exception_stack = text,
            _ => record.attributes.push(attribute),
        }
    }
    if exception_type.is_some() || exception_message.is_some() || exception_stack.is_some() {
        let mut exception = json!({"type": exception_type.unwrap_or_else(|| "(unknown)".into())});
        if let Some(message) = exception_message {
            exception["message"] = json!(message);
        }
        if let Some(stack) = exception_stack {
            exception["stack"] = json!(stack);
        }
        record.exception = Some(exception);
    }
    if let Some(Json::Number(flags)) = value.get("flags")
        && let Some(flags) = integer(flags).filter(|n| (0..=i64::from(u32::MAX)).contains(n))
    {
        record.trace_flags = (flags & 0xFF) as u8;
    }
    for (key, len, slot, lost) in [
        ("traceId", 32, &mut record.trace, "invalid_trace_id_dropped"),
        ("spanId", 16, &mut record.span, "invalid_span_id_dropped"),
    ] {
        if let Some(Json::String(text)) = value.get(key)
            && !text.is_empty()
        {
            match hex_id(text, len) {
                Some(Some(id)) => *slot = Some(id),
                _ => loss.add(lost, 1),
            }
        }
    }
    if let Some(Json::Number(dropped)) = value.get("droppedAttributesCount")
        && let Some(dropped) = integer(dropped).filter(|&n| n > 0)
    {
        loss.add("dropped_attributes_reported_by_source", dropped as u64);
    }
    Ok(record)
}

/// A fixed64 field: a decimal string (the proto3 JSON mapping) or a JSON integer.
fn otlp_int(value: &Json) -> Result<i64> {
    match value {
        Json::String(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => text
            .parse::<u64>()
            .map(|n| n as i64)
            .map_err(|_| invalid("Invalid fixed64 timestamp.")),
        Json::Number(text) => integer(text).ok_or_else(|| invalid("Invalid OTLP integer.")),
        _ => Err(invalid("Invalid fixed64 timestamp.")),
    }
}

fn read_attributes(value: &Json, depth: usize) -> Result<Vec<Value>> {
    let mut list = Vec::new();
    for entry in value.array()? {
        if list.len() >= OTLP_MAX_ATTRIBUTES {
            return Err(otlp_error(format!(
                "More than {OTLP_MAX_ATTRIBUTES} attributes."
            )));
        }
        let key = match entry.get("key") {
            Some(Json::String(key)) => key.clone(),
            Some(Json::Null) => String::new(),
            _ => return Err(invalid("OTLP attribute without a string key")),
        };
        let value = match entry.get("value") {
            Some(value) => any_value(value, depth + 1)?,
            None => Value::Null,
        };
        list.push(pair(&key, value));
    }
    Ok(list)
}

fn any_value(value: &Json, depth: usize) -> Result<Value> {
    if depth > OTLP_MAX_DEPTH {
        return Err(invalid("AnyValue nesting too deep."));
    }
    let Json::Object(fields) = value else {
        return Ok(Value::Null);
    };
    for (key, field) in fields {
        return Ok(match (key.as_str(), field) {
            ("stringValue", Json::String(text)) => json!(text),
            ("stringValue", Json::Null) => Value::Null,
            ("boolValue", Json::Bool(b)) => json!(b),
            ("intValue", value) => json!(otlp_int(value)?),
            ("doubleValue", Json::Number(text)) => {
                float_value(text.parse().map_err(|_| invalid("invalid OTLP double"))?)
            }
            ("doubleValue", Json::String(text)) => float_value(match text.trim() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                other => other.parse().map_err(|_| invalid("invalid OTLP double"))?,
            }),
            ("bytesValue", Json::String(text)) => bytes_value(
                &STANDARD
                    .decode(text)
                    .map_err(|_| invalid("invalid OTLP bytesValue"))?,
            ),
            ("arrayValue", array) => Value::Array(match array.get("values") {
                Some(values) => values
                    .array()?
                    .iter()
                    .map(|v| any_value(v, depth + 1))
                    .collect::<Result<_>>()?,
                None => Vec::new(),
            }),
            ("kvlistValue", list) => json!({"$map": match list.get("values") {
                Some(values) => read_attributes(values, depth + 1)?,
                None => Vec::new(),
            }}),
            ("stringValue" | "boolValue" | "doubleValue" | "bytesValue", _) => {
                return Err(invalid("OTLP AnyValue of the wrong JSON type"));
            }
            _ => continue,
        });
    }
    Ok(Value::Null)
}

// ------------------------------------------------------------------ exports

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportFormat {
    Otlp,
    Raw,
}

/// Receives the canonical lines of a store export and writes another format.
pub struct Exporter<W: Write> {
    format: ExportFormat,
    output: W,
    pending: Vec<u8>,
    pub records: u64,
    pub loss: Loss,
    contexts: HashMap<i64, (i64, Vec<Value>)>,
    schemas: HashMap<i64, Value>,
    groups: Vec<(i64, Vec<u8>)>,
    group_index: HashMap<i64, usize>,
}

impl<W: Write> Exporter<W> {
    pub fn new(format: ExportFormat, output: W) -> Self {
        Self {
            format,
            output,
            pending: Vec::new(),
            records: 0,
            loss: Loss::default(),
            contexts: HashMap::new(),
            schemas: HashMap::new(),
            groups: Vec::new(),
            group_index: HashMap::new(),
        }
    }

    /// Writes what remains: the last line, and the whole document for OTLP.
    pub fn finish(&mut self) -> Result<()> {
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            self.line(&line)?;
        }
        if self.format == ExportFormat::Otlp {
            let mut out = Vec::new();
            out.extend_from_slice(b"{\"resourceLogs\":[");
            for (i, (root, records)) in self.groups.iter().enumerate() {
                if i != 0 {
                    out.push(b',');
                }
                out.extend_from_slice(b"{\"resource\":{");
                let attributes = self
                    .contexts
                    .get(root)
                    .map(|c| c.1.as_slice())
                    .unwrap_or_default();
                write_attributes(&mut out, attributes.iter(), &mut self.loss)?;
                out.extend_from_slice(
                    b"},\"scopeLogs\":[{\"scope\":{\"name\":\"latticelog\"},\"logRecords\":[",
                );
                out.extend_from_slice(records);
                out.extend_from_slice(b"]}]}");
                self.output.write_all(&out)?;
                out.clear();
            }
            self.output.write_all(b"]}")?;
        }
        self.output.flush()
    }

    fn line(&mut self, line: &[u8]) -> Result<()> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let doc: Value = serde_json::from_slice(line)?;
        match doc["type"].as_str() {
            Some("context") => {
                let id = doc["ref"].as_i64().unwrap_or_default();
                let parent = doc["parent"].as_i64().unwrap_or_default();
                let attributes = doc["attributes"].as_array().cloned().unwrap_or_default();
                self.contexts.insert(id, (parent, attributes));
            }
            Some("schema") => {
                self.schemas
                    .insert(doc["ref"].as_i64().unwrap_or_default(), doc);
            }
            Some("record") => {
                self.records += 1;
                match self.format {
                    ExportFormat::Raw => self.raw(&doc)?,
                    ExportFormat::Otlp => self.otlp(&doc)?,
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn raw(&mut self, doc: &Value) -> Result<()> {
        let bytes = doc["body"]["$bytes"]
            .as_str()
            .filter(|_| doc["flags"].as_u64().unwrap_or_default() & u64::from(FLAG_RAW) != 0);
        let Some(bytes) = bytes else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Record {} is not a raw import; use JSONL export instead.",
                    doc["seq"].as_str().unwrap_or("?")
                ),
            ));
        };
        self.output.write_all(
            &STANDARD
                .decode(bytes)
                .map_err(|_| invalid("invalid base64 body"))?,
        )?;
        let unterminated = doc["attributes"]
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p[0] == ATTR_NO_FINAL_NEWLINE));
        if !unterminated {
            self.output.write_all(b"\n")?;
        }
        Ok(())
    }

    fn root(&self, mut context: i64) -> i64 {
        while let Some(&(parent, _)) = self.contexts.get(&context) {
            if parent == 0 {
                break;
            }
            context = parent;
        }
        context
    }

    fn otlp(&mut self, doc: &Value) -> Result<()> {
        let mut taken = std::mem::take(&mut self.loss);
        let loss = &mut taken;
        let time = super_timestamp(&doc["time"])?;
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(b"{\"timeUnixNano\":");
        write_string(&mut out, &time.to_string())?;
        if time < 0 {
            loss.add("negative_timestamp_unrepresentable_as_fixed64", 1);
        }
        if !doc["observed_time"].is_null() {
            out.extend_from_slice(b",\"observedTimeUnixNano\":");
            write_string(
                &mut out,
                &super_timestamp(&doc["observed_time"])?.to_string(),
            )?;
        }
        if !doc["monotonic_ns"].is_null() {
            loss.add("monotonic_time_dropped", 1);
        }
        let severity = doc["severity_number"].as_u64().unwrap_or_default() as u8;
        if severity != 0 {
            write!(out, ",\"severityNumber\":{severity},\"severityText\":")?;
            write_string(&mut out, &severity_text(severity))?;
        }
        let schema = doc["schema"].as_i64().and_then(|s| self.schemas.get(&s));
        let event_name = schema
            .and_then(|s| s["name"].as_str())
            .or_else(|| doc["event"].as_str());
        if let Some(name) = event_name {
            out.extend_from_slice(b",\"eventName\":");
            write_string(&mut out, name)?;
        }
        if let Some(body) = doc.get("body") {
            out.extend_from_slice(b",\"body\":");
            write_any(&mut out, body, loss)?;
        }
        let mut attributes: Vec<Value> = Vec::new();
        let context = doc["context"].as_i64().unwrap_or_default();
        if let Some(&(parent, _)) = self.contexts.get(&context)
            && parent != 0
        {
            let root = self.root(context);
            let root_attributes = &self.contexts[&root].1;
            let mut chain = Vec::new();
            let mut at = context;
            while let Some((parent, attributes)) = self.contexts.get(&at) {
                chain.push(attributes);
                if *parent == 0 {
                    break;
                }
                at = *parent;
            }
            let mut order: Vec<String> = Vec::new();
            let mut flat: HashMap<String, Value> = HashMap::new();
            for attributes in chain.into_iter().rev() {
                for entry in attributes {
                    let key = entry[0].as_str().unwrap_or_default().to_owned();
                    if !flat.contains_key(&key) {
                        order.push(key.clone());
                    }
                    flat.insert(key, entry[1].clone());
                }
            }
            for key in order {
                let value = &flat[&key];
                let inherited = root_attributes
                    .iter()
                    .find(|entry| entry[0] == key.as_str())
                    .is_some_and(|entry| &entry[1] == value);
                if !inherited {
                    attributes.push(pair(&key, value.clone()));
                }
            }
            if !attributes.is_empty() {
                loss.add("context_flattened_into_attributes", 1);
            }
        }
        if let Some(own) = doc["attributes"].as_array() {
            attributes.extend(own.iter().cloned());
        }
        let event_id = schema
            .and_then(|s| s["id"].as_u64())
            .or_else(|| doc["event_id"].as_u64())
            .unwrap_or_default();
        if event_id != 0 {
            attributes.push(pair("latticelog.event.id", json!(event_id)));
        }
        if let Some(schema) = schema {
            attributes.push(pair("latticelog.event.version", schema["version"].clone()));
            loss.add("event_schema_descriptor_not_exported", 1);
        }
        for (field, key) in [
            ("operation_id", "latticelog.operation_id"),
            ("parent_operation_id", "latticelog.parent_operation_id"),
            ("correlation_id", "latticelog.correlation_id"),
        ] {
            if let Some(text) = doc[field].as_str() {
                attributes.push(pair(key, json!(text)));
            }
        }
        if let Some(sequence) = doc["seq"].as_str().filter(|s| *s != "0") {
            attributes.push(pair("latticelog.seq", json!({"$u64": sequence})));
        }
        if let Some(exception) = doc.get("exception").filter(|e| !e.is_null()) {
            attributes.push(pair("exception.type", exception["type"].clone()));
            for (field, key) in [
                ("message", "exception.message"),
                ("stack", "exception.stacktrace"),
            ] {
                if let Some(value) = exception.get(field).filter(|v| !v.is_null()) {
                    attributes.push(pair(key, value.clone()));
                }
            }
            if exception["inner"].as_array().is_some_and(|i| !i.is_empty()) {
                loss.add("inner_exceptions_dropped", 1);
            }
        }
        let mut keys = std::collections::HashSet::new();
        if !attributes
            .iter()
            .all(|a| keys.insert(a[0].as_str().unwrap_or_default()))
        {
            loss.add("duplicate_attribute_keys", 1);
        }
        out.push(b',');
        write_attributes(&mut out, attributes.iter(), loss)?;
        if let Some(flags) = doc["trace_flags"].as_u64().filter(|&f| f != 0) {
            write!(out, ",\"flags\":{flags}")?;
        }
        if let Some(trace) = doc["trace_id"].as_str() {
            out.extend_from_slice(b",\"traceId\":");
            write_string(&mut out, trace)?;
        }
        if let Some(span) = doc["span_id"].as_str() {
            out.extend_from_slice(b",\"spanId\":");
            write_string(&mut out, span)?;
        }
        if doc["flags"].as_u64().unwrap_or_default() != 0 {
            loss.add("latticelog_record_flags_dropped", 1);
        }
        out.push(b'}');
        self.loss = taken;
        let root = if context == 0 { 0 } else { self.root(context) };
        let index = *self.group_index.entry(root).or_insert_with(|| {
            self.groups.push((root, Vec::new()));
            self.groups.len() - 1
        });
        let group = &mut self.groups[index].1;
        if !group.is_empty() {
            group.push(b',');
        }
        group.extend_from_slice(&out);
        Ok(())
    }
}

impl<W: Write> Write for Exporter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut rest = data;
        while let Some(newline) = rest.iter().position(|&b| b == b'\n') {
            if self.pending.is_empty() {
                self.line(&rest[..newline])?;
            } else {
                self.pending.extend_from_slice(&rest[..newline]);
                let line = std::mem::take(&mut self.pending);
                self.line(&line)?;
            }
            rest = &rest[newline + 1..];
        }
        self.pending.extend_from_slice(rest);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn super_timestamp(value: &Value) -> Result<i64> {
    value
        .as_str()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .and_then(|time| time.timestamp_nanos_opt())
        .ok_or_else(|| invalid("invalid canonical timestamp"))
}

fn write_string(out: &mut Vec<u8>, text: &str) -> Result<()> {
    serde_json::to_writer(out, text)?;
    Ok(())
}

fn write_attributes<'a>(
    out: &mut Vec<u8>,
    attributes: impl Iterator<Item = &'a Value>,
    loss: &mut Loss,
) -> Result<()> {
    out.extend_from_slice(b"\"attributes\":");
    write_pairs(out, attributes, loss)
}

fn write_pairs<'a>(
    out: &mut Vec<u8>,
    pairs: impl Iterator<Item = &'a Value>,
    loss: &mut Loss,
) -> Result<()> {
    out.push(b'[');
    for (i, entry) in pairs.enumerate() {
        if i != 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"key\":");
        write_string(out, entry[0].as_str().unwrap_or_default())?;
        out.extend_from_slice(b",\"value\":");
        write_any(out, &entry[1], loss)?;
        out.push(b'}');
    }
    out.push(b']');
    Ok(())
}

/// Writes a canonical lossless value as an OTLP AnyValue.
fn write_any(out: &mut Vec<u8>, value: &Value, loss: &mut Loss) -> Result<()> {
    let tagged = |out: &mut Vec<u8>, tag: &str, text: &str| -> Result<()> {
        write!(out, "{{\"{tag}\":")?;
        write_string(out, text)?;
        out.push(b'}');
        Ok(())
    };
    match value {
        Value::Null => out.extend_from_slice(b"{}"),
        Value::Bool(b) => write!(out, "{{\"boolValue\":{b}}}")?,
        Value::Number(n) => match n.as_i64() {
            Some(n) => tagged(out, "intValue", &n.to_string())?,
            None => write!(out, "{{\"doubleValue\":{n}}}")?,
        },
        Value::String(text) => tagged(out, "stringValue", text)?,
        Value::Array(values) => {
            out.extend_from_slice(b"{\"arrayValue\":{\"values\":[");
            for (i, value) in values.iter().enumerate() {
                if i != 0 {
                    out.push(b',');
                }
                write_any(out, value, loss)?;
            }
            out.extend_from_slice(b"]}}");
        }
        Value::Object(map) => {
            let single = (map.len() == 1).then(|| map.iter().next().unwrap());
            let text = single.and_then(|(_, v)| v.as_str()).unwrap_or_default();
            match single.map(|(k, _)| k.as_str()) {
                Some("$u64") => {
                    loss.add("uint64_type_as_int", 1);
                    if text.parse::<i64>().is_ok() {
                        tagged(out, "intValue", text)?;
                    } else {
                        loss.add("uint64_above_int64_as_string", 1);
                        tagged(out, "stringValue", text)?;
                    }
                }
                Some("$f64bits") => {
                    let bits = u64::from_str_radix(text, 16)
                        .map_err(|_| invalid("invalid canonical float bits"))?;
                    let number = f64::from_bits(bits);
                    if number.is_nan() {
                        loss.add("nan_payload", 1);
                        tagged(out, "doubleValue", "NaN")?;
                    } else {
                        write_any(out, &float_value(number), loss)?;
                    }
                }
                Some("$f64") => tagged(out, "doubleValue", text)?,
                Some("$bytes") => tagged(out, "bytesValue", text)?,
                Some("$utf16le") => {
                    let data = STANDARD
                        .decode(text)
                        .map_err(|_| invalid("invalid canonical UTF-16"))?;
                    let units: Vec<u16> = data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    loss.add("lone_surrogate_replaced", 1);
                    tagged(out, "stringValue", &String::from_utf16_lossy(&units))?;
                }
                Some("$ts") => {
                    loss.add("timestamp_as_string", 1);
                    tagged(out, "stringValue", text)?;
                }
                Some("$dur_ns") => {
                    loss.add("duration_as_int_nanos", 1);
                    tagged(out, "intValue", text)?;
                }
                Some("$uuid") => {
                    loss.add("uuid_as_string", 1);
                    tagged(out, "stringValue", text)?;
                }
                Some("$dec") => {
                    loss.add("decimal_as_string", 1);
                    tagged(out, "stringValue", text)?;
                }
                Some("$map") => {
                    let entries = single.unwrap().1.as_array().cloned().unwrap_or_default();
                    out.extend_from_slice(b"{\"kvlistValue\":{\"values\":");
                    write_pairs(out, entries.iter(), loss)?;
                    out.extend_from_slice(b"}}");
                }
                _ => {
                    let entries: Vec<Value> = map.iter().map(|(k, v)| pair(k, v.clone())).collect();
                    out.extend_from_slice(b"{\"kvlistValue\":{\"values\":");
                    write_pairs(out, entries.iter(), loss)?;
                    out.extend_from_slice(b"}}");
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ ordered JSON

/// JSON with object members in document order (duplicates kept) and numbers as their source text.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// A whole JSON text (only whitespace after the value).
    pub fn parse_document(text: &[u8]) -> std::result::Result<Self, String> {
        let text = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
        let (value, end) = Self::parse(text, 128)?;
        if text[end..].iter().all(u8::is_ascii_whitespace) {
            Ok(value)
        } else {
            Err(format!(
                "unexpected text after the JSON value at byte {end}"
            ))
        }
    }

    pub fn string(text: &str) -> Self {
        Self::String(text.to_owned())
    }

    /// The first member named `key` of an object.
    pub fn field(&self, key: &str) -> Option<&Json> {
        self.get(key)
    }

    /// Replaces the first member named `key`, or appends it. False when this is not an object.
    pub fn set(&mut self, key: &str, value: Json) -> bool {
        let Json::Object(fields) = self else {
            return false;
        };
        match fields.iter_mut().find(|(k, _)| k == key) {
            Some((_, slot)) => *slot = value,
            None => fields.push((key.to_owned(), value)),
        }
        true
    }

    pub fn field_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self {
            Json::Object(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Removes every member named `key`; returns the first one removed.
    pub fn remove_field(&mut self, key: &str) -> Option<Json> {
        let Json::Object(fields) = self else {
            return None;
        };
        let position = fields.iter().position(|(k, _)| k == key)?;
        let removed = fields.remove(position).1;
        fields.retain(|(k, _)| k != key);
        Some(removed)
    }

    /// Indented with two spaces, members in their order, numbers as written.
    pub fn to_pretty(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    fn write_pretty(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, depth: usize| out.push_str(&"  ".repeat(depth));
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(text) => out.push_str(text),
            Json::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
            Json::Array(items) if items.is_empty() => out.push_str("[]"),
            Json::Object(fields) if fields.is_empty() => out.push_str("{}"),
            Json::Array(items) => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    pad(out, depth + 1);
                    item.write_pretty(out, depth + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push(']');
            }
            Json::Object(fields) => {
                out.push_str("{\n");
                for (i, (key, value)) in fields.iter().enumerate() {
                    pad(out, depth + 1);
                    out.push_str(&serde_json::to_string(key).unwrap_or_default());
                    out.push_str(": ");
                    value.write_pretty(out, depth + 1);
                    out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push('}');
            }
        }
    }

    /// Parses one value at the start of `bytes`; returns it with the offset after it.
    fn parse(bytes: &[u8], max_depth: usize) -> std::result::Result<(Self, usize), String> {
        let mut parser = Parser {
            bytes,
            at: 0,
            depth: 0,
            max_depth,
        };
        let value = parser.value()?;
        parser.whitespace();
        Ok((value, parser.at))
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn array(&self) -> Result<&[Json]> {
        match self {
            Json::Array(values) => Ok(values),
            _ => Err(invalid("expected a JSON array")),
        }
    }

    /// The typed attribute value of the structured importer.
    fn attribute(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Bool(b) => json!(b),
            Json::Number(text) => match integer(text) {
                Some(n) => json!(n),
                None => float_value(text.parse().unwrap_or(f64::NAN)),
            },
            Json::String(text) => json!(text),
            Json::Array(values) => {
                Value::Array(values.iter().take(4096).map(Json::attribute).collect())
            }
            Json::Object(fields) => json!({"$map": fields.iter().take(4096)
                .map(|(k, v)| pair(k, v.attribute())).collect::<Vec<_>>()}),
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
    max_depth: usize,
}

impl Parser<'_> {
    fn whitespace(&mut self) {
        while self.at < self.bytes.len()
            && matches!(self.bytes[self.at], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.at += 1;
        }
    }

    fn error<T>(&self, what: &str) -> std::result::Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }

    fn value(&mut self) -> std::result::Result<Json, String> {
        self.whitespace();
        match self.bytes.get(self.at) {
            Some(b'{') => self.container(true),
            Some(b'[') => self.container(false),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => self.error("unexpected character"),
            None => self.error("unexpected end of JSON"),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> std::result::Result<Json, String> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            self.error("invalid literal")
        }
    }

    fn container(&mut self, object: bool) -> std::result::Result<Json, String> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return self.error("JSON nesting too deep");
        }
        self.at += 1;
        let close = if object { b'}' } else { b']' };
        let mut fields = Vec::new();
        let mut values = Vec::new();
        self.whitespace();
        if self.bytes.get(self.at) == Some(&close) {
            self.at += 1;
        } else {
            loop {
                if object {
                    self.whitespace();
                    if self.bytes.get(self.at) != Some(&b'"') {
                        return self.error("expected a property name");
                    }
                    let key = self.string()?;
                    self.whitespace();
                    if self.bytes.get(self.at) != Some(&b':') {
                        return self.error("expected ':'");
                    }
                    self.at += 1;
                    fields.push((key, self.value()?));
                } else {
                    values.push(self.value()?);
                }
                self.whitespace();
                match self.bytes.get(self.at) {
                    Some(b',') => self.at += 1,
                    Some(&c) if c == close => {
                        self.at += 1;
                        break;
                    }
                    _ => return self.error("expected ',' or the end of the container"),
                }
            }
        }
        self.depth -= 1;
        Ok(if object {
            Json::Object(fields)
        } else {
            Json::Array(values)
        })
    }

    fn hex4(&mut self) -> std::result::Result<u32, String> {
        let digits = self
            .bytes
            .get(self.at..self.at + 4)
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u32::from_str_radix(d, 16).ok());
        match digits {
            Some(n) => {
                self.at += 4;
                Ok(n)
            }
            None => self.error("invalid \\u escape"),
        }
    }

    fn string(&mut self) -> std::result::Result<String, String> {
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let Some(&b) = self.bytes.get(self.at) else {
                return self.error("unterminated string");
            };
            self.at += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(&escape) = self.bytes.get(self.at) else {
                        return self.error("unterminated escape");
                    };
                    self.at += 1;
                    let c = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let unit = self.hex4()?;
                            if (0xD800..0xDC00).contains(&unit)
                                && self.bytes.get(self.at..self.at + 2) == Some(b"\\u")
                            {
                                let save = self.at;
                                self.at += 2;
                                let low = self.hex4()?;
                                if (0xDC00..0xE000).contains(&low) {
                                    char::from_u32(
                                        0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00),
                                    )
                                    .unwrap_or('\u{FFFD}')
                                } else {
                                    self.at = save;
                                    '\u{FFFD}'
                                }
                            } else {
                                char::from_u32(unit).unwrap_or('\u{FFFD}')
                            }
                        }
                        _ => return self.error("invalid escape"),
                    };
                    let mut buffer = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
                }
                0..0x20 => return self.error("control character in string"),
                _ => out.push(b),
            }
        }
        String::from_utf8(out).or_else(|_| self.error("invalid UTF-8 in string"))
    }

    fn number(&mut self) -> std::result::Result<Json, String> {
        let start = self.at;
        let bytes = self.bytes;
        let digits = |at: &mut usize| {
            let begin = *at;
            while *at < bytes.len() && bytes[*at].is_ascii_digit() {
                *at += 1;
            }
            *at - begin
        };
        let mut at = self.at;
        if bytes.get(at) == Some(&b'-') {
            at += 1;
        }
        let whole = digits(&mut at);
        if whole == 0 || (whole > 1 && bytes[at - whole] == b'0') {
            return self.error("invalid number");
        }
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            if digits(&mut at) == 0 {
                return self.error("invalid number");
            }
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            at += 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            if digits(&mut at) == 0 {
                return self.error("invalid number");
            }
        }
        self.at = at;
        Ok(Json::Number(
            String::from_utf8_lossy(&bytes[start..at]).into_owned(),
        ))
    }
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
