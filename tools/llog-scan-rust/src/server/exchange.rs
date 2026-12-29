//! Canonical JSONL ingestion, normalized to a Raw block for the common writer.
use super::{
    lines,
    store::{Segment, Store},
    wire::{Block, Row, Schema, signed, string, var},
};
use crate::{Result, invalid, records::Bytes};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::DateTime;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, Read},
};

const KINDS: &[&str] = &[
    "Null",
    "Bool",
    "",
    "Int64",
    "UInt64",
    "Double",
    "String",
    "Bytes",
    "Array",
    "Map",
    "Timestamp",
    "Duration",
    "Uuid",
    "Decimal",
];
const CONTEXTS: &[&str] = &["Resource", "Scope", "Operation", "Request", "Custom"];
const SENSITIVITY: &[&str] = &["None", "Personal", "Secret"];

pub fn import_canonical(input: &mut impl BufRead, store: &mut Store) -> Result<u64> {
    let mut import = CanonicalImport::default();
    let mut line = Vec::new();
    while read_line(input, &mut line)? {
        if let Some(json) = read_document(&line)? {
            import.push(&json, true, store)?;
        }
    }
    import.finish(store)
}

#[derive(Default)]
pub struct CanonicalImport {
    /// Leaves appended blocks written to the OS without an fsync (the caller syncs the store when it needs to).
    pub unsynced: bool,
    schema_refs: HashMap<i32, u64>,
    context_refs: HashMap<i32, u64>,
    schemas: Vec<u8>,
    contexts: Vec<u8>,
    records: Vec<u8>,
    header: bool,
    count: u32,
    total: u64,
}

impl CanonicalImport {
    pub fn push(
        &mut self,
        document: &Value,
        include_record: bool,
        store: &mut Store,
    ) -> Result<()> {
        match required_string(&document["type"])? {
            "header"
                if !self.header
                    && document["format"] == "latticelog.jsonl"
                    && document["version"] == 1 =>
            {
                self.header = true
            }
            // Each line is encoded on its own first: a line that fails leaves the block and the reference tables
            // as they were, so a caller can keep it as text and continue.
            "schema" if self.header => {
                let mut encoded = Vec::new();
                schema(document, &mut encoded)?;
                save_reference(&mut self.schema_refs, &document["ref"])?;
                self.schemas.extend(encoded);
            }
            "context" if self.header => {
                let parent = reference(&document["parent"], &self.context_refs)?;
                let mut encoded = Vec::new();
                context(document, parent, &mut encoded)?;
                save_reference(&mut self.context_refs, &document["ref"])?;
                self.contexts.extend(encoded);
            }
            "record" if self.header => {
                if include_record {
                    let mut encoded = Vec::new();
                    record(
                        document,
                        &self.schema_refs,
                        &self.context_refs,
                        None,
                        &mut encoded,
                    )?;
                    self.records.extend(encoded);
                    self.count += 1;
                }
            }
            _ => return Err(invalid("invalid canonical JSONL header or line kind")),
        }
        if self.count == 4096 || self.records.len() >= 4 * 1024 * 1024 {
            self.flush(store)?;
        }
        if self.schemas.len() + self.contexts.len() > crate::MAX_PAYLOAD {
            return Err(invalid("import catalog exceeds the supported size"));
        }
        Ok(())
    }

    pub fn finish(mut self, store: &mut Store) -> Result<u64> {
        if !self.header {
            return Err(invalid("JSONL must start with a header"));
        }
        if self.count != 0 {
            self.flush(store)?;
        }
        Ok(self.total)
    }

    fn flush(&mut self, store: &mut Store) -> Result<()> {
        let mut catalog = Vec::new();
        var(&mut catalog, self.schema_refs.len() as u64);
        catalog.extend_from_slice(&self.schemas);
        var(&mut catalog, self.context_refs.len() as u64);
        catalog.extend_from_slice(&self.contexts);
        let mut payload = Vec::new();
        var(&mut payload, catalog.len() as u64);
        payload.extend(catalog);
        payload.push(0);
        payload.extend_from_slice(&self.records);
        if payload.len() > crate::MAX_PAYLOAD {
            return Err(invalid("import block exceeds the supported size"));
        }
        store.append_local_with(
            super::wire::decode_block(&payload, self.count)?,
            !self.unsynced,
        )?;
        self.total += u64::from(self.count);
        self.count = 0;
        self.records.clear();
        Ok(())
    }
}

pub fn read_document(line: &[u8]) -> Result<Option<Value>> {
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(line)?))
}

pub fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> Result<bool> {
    line.clear();
    let size = input
        .take((crate::MAX_PAYLOAD + 1) as u64)
        .read_until(b'\n', line)?;
    if size > crate::MAX_PAYLOAD {
        return Err(invalid("import line exceeds the supported size"));
    }
    Ok(size != 0)
}

pub fn normalize(data: &[u8], producer: &str, first: u64, count: u32) -> Result<Vec<u8>> {
    normalize_with(data, producer, first, count, true)
}

/// `direct` lets records take the shortcut of [`lines`]; without it every line goes through `Value`. Both ways give the
/// same bytes and the same errors.
pub(super) fn normalize_with(
    data: &[u8],
    producer: &str,
    first: u64,
    count: u32,
    direct: bool,
) -> Result<Vec<u8>> {
    let document = std::str::from_utf8(data).map_err(|_| invalid("JSONL is not UTF-8"))?;
    let document = document.strip_prefix('\u{feff}').unwrap_or(document);
    let mut schema_refs = HashMap::new();
    let mut context_refs = HashMap::new();
    let mut schemas = Vec::new();
    let mut contexts = Vec::new();
    let mut records = Vec::with_capacity(data.len() / 2);
    let mut header = false;
    let mut rows = 0u32;
    let mut scratch = lines::Scratch::default();
    for line in document.lines().filter(|line| !line.is_empty()) {
        if line.len() > 1024 * 1024 {
            return Err(invalid("JSONL line exceeds 1 MiB"));
        }
        if header
            && rows < count
            && direct
            && lines::record(
                line,
                &schema_refs,
                &context_refs,
                first + u64::from(rows),
                &mut scratch,
                &mut records,
            )
            .is_some()
        {
            rows += 1;
            continue;
        }
        let value: Value = serde_json::from_str(line)?;
        let kind = required_string(&value["type"])?;
        if !header && kind != "header" {
            return Err(invalid("JSONL must start with a header"));
        }
        match kind {
            "header"
                if !header && value["format"] == "latticelog.jsonl" && value["version"] == 1 =>
            {
                if !value["store_id"].is_null()
                    && !required_string(&value["store_id"])?.eq_ignore_ascii_case(producer)
                {
                    return Err(invalid("JSONL producer does not match the envelope"));
                }
                header = true;
            }
            "schema" => {
                save_reference(&mut schema_refs, &value["ref"])?;
                schema(&value, &mut schemas)?;
            }
            "context" => {
                let parent = reference(&value["parent"], &context_refs)?;
                save_reference(&mut context_refs, &value["ref"])?;
                context(&value, parent, &mut contexts)?;
            }
            "record" if rows < count => {
                record(
                    &value,
                    &schema_refs,
                    &context_refs,
                    Some(first + u64::from(rows)),
                    &mut records,
                )?;
                rows += 1;
            }
            _ => return Err(invalid("invalid JSONL line kind, header or record count")),
        }
    }
    if rows != count || !header {
        return Err(invalid("JSONL record count disagrees with the envelope"));
    }
    let mut catalog = Vec::new();
    var(&mut catalog, schema_refs.len() as u64);
    catalog.extend(schemas);
    var(&mut catalog, context_refs.len() as u64);
    catalog.extend(contexts);
    let mut payload = Vec::new();
    var(&mut payload, catalog.len() as u64);
    payload.extend(catalog);
    payload.push(0); // Raw codec.
    payload.extend(records);
    if payload.len() > crate::MAX_PAYLOAD {
        return Err(invalid("normalized JSONL exceeds the decoded limit"));
    }
    Ok(payload)
}

fn required_string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| invalid("expected a JSONL string"))
}

fn number(value: &Value, max: u64) -> Result<u64> {
    value
        .as_u64()
        .filter(|&n| n <= max)
        .ok_or_else(|| invalid("invalid JSONL integer"))
}

fn parse<T: std::str::FromStr>(value: &Value) -> Result<T> {
    required_string(value)?
        .parse()
        .map_err(|_| invalid("invalid JSONL numeric string"))
}

fn timestamp(value: &Value) -> Result<i64> {
    timestamp_text(required_string(value)?)
}

pub(super) fn timestamp_text(text: &str) -> Result<i64> {
    if let Some(time) = utc_nanos(text) {
        return Ok(time);
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|time| time.timestamp_nanos_opt())
        .ok_or_else(|| invalid("invalid JSONL timestamp"))
}

/// Nanoseconds since 1970 of `YYYY-MM-DDThh:mm:ss[.fraction]Z`, the form LatticeLog and its SDKs write. Anything else,
/// leap seconds and years that nanoseconds cannot reach included, is left to the full parser.
fn utc_nanos(text: &str) -> Option<i64> {
    let (head, fraction) = text
        .as_bytes()
        .strip_suffix(b"Z")?
        .split_first_chunk::<19>()?;
    let separators = [head[4], head[7], head[10], head[13], head[16]];
    if separators != *b"--T::" {
        return None;
    }
    let digits = |bytes: &[u8]| {
        bytes.iter().try_fold(0i64, |value, byte| {
            byte.is_ascii_digit()
                .then(|| value * 10 + i64::from(byte - b'0'))
        })
    };
    let (year, month, day) = (
        digits(&head[..4])?,
        digits(&head[5..7])?,
        digits(&head[8..10])?,
    );
    let (hour, minute, second) = (
        digits(&head[11..13])?,
        digits(&head[14..16])?,
        digits(&head[17..])?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1700..2200).contains(&year)
        || !(1..=days).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let nanos = match fraction {
        [] => 0,
        [b'.', fraction @ ..] if (1..=9).contains(&fraction.len()) => {
            digits(fraction)? * 10i64.pow(9 - fraction.len() as u32)
        }
        _ => return None,
    };
    // Days since 0000-03-01 of the proleptic Gregorian calendar, whose years then end with the leap day.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let day = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1;
    let seconds = (day - 719_468) * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000_000_000 + nanos)
}

fn enum_number(value: &Value, names: &[&str]) -> Result<u8> {
    let value = required_string(value)?;
    names
        .iter()
        .position(|name| !name.is_empty() && *name == value)
        .map(|n| n as u8)
        .ok_or_else(|| invalid("invalid JSONL enum"))
}

fn id(value: &Value) -> Result<i32> {
    value
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| invalid("invalid JSONL reference"))
}

fn save_reference(table: &mut HashMap<i32, u64>, value: &Value) -> Result<()> {
    let next = table.len() as u64 + 1;
    if table.insert(id(value)?, next).is_some() {
        return Err(invalid("repeated JSONL definition"));
    }
    Ok(())
}

fn reference(value: &Value, table: &HashMap<i32, u64>) -> Result<u64> {
    if value.is_null() {
        return Ok(0);
    }
    table
        .get(&id(value)?)
        .copied()
        .ok_or_else(|| invalid("undefined JSONL reference"))
}

fn schema(value: &Value, out: &mut Vec<u8>) -> Result<()> {
    var(out, number(&value["id"], u64::from(u32::MAX))?);
    string(out, required_string(&value["name"])?);
    var(out, number(&value["version"], u64::from(u16::MAX))?);
    out.push(number(&value["severity_number"], 24)? as u8);
    let (template, description) = (value["template"].as_str(), value["description"].as_str());
    out.push(u8::from(template.is_some()) | u8::from(description.is_some()) << 1);
    for value in [template, description].into_iter().flatten() {
        string(out, value);
    }
    let fields = value["fields"]
        .as_array()
        .filter(|a| a.len() <= 4096)
        .ok_or_else(|| invalid("invalid JSONL schema fields"))?;
    var(out, fields.len() as u64);
    for field in fields {
        string(out, required_string(&field["name"])?);
        out.push(enum_number(&field["kind"], KINDS)?);
        out.push(if field["sensitivity"].is_null() {
            0
        } else {
            enum_number(&field["sensitivity"], SENSITIVITY)?
        });
        let description = field["description"].as_str();
        out.push(u8::from(description.is_some()));
        if let Some(text) = description {
            string(out, text);
        }
    }
    Ok(())
}

fn context(value: &Value, parent: u64, out: &mut Vec<u8>) -> Result<()> {
    var(out, parent);
    out.push(enum_number(&value["kind"], CONTEXTS)?);
    let name = value["name"].as_str();
    out.push(u8::from(name.is_some()));
    if let Some(name) = name {
        string(out, name);
    }
    pairs(&value["attributes"], out, 0, 4096)
}

fn record(
    value: &Value,
    schemas: &HashMap<i32, u64>,
    contexts: &HashMap<i32, u64>,
    expected: Option<u64>,
    out: &mut Vec<u8>,
) -> Result<()> {
    let sequence = parse::<u64>(&value["seq"])?;
    if sequence == 0 || expected.is_some_and(|expected| expected != sequence) {
        return Err(invalid("JSONL sequence disagrees with the envelope"));
    }
    let mut fields = Vec::new();
    let mut presence = 0;
    if !value["observed_time"].is_null() {
        presence |= 1;
        signed(&mut fields, timestamp(&value["observed_time"])?);
    }
    if !value["monotonic_ns"].is_null() {
        presence |= 1 << 1;
        signed(&mut fields, parse(&value["monotonic_ns"])?);
    }
    let schema = reference(&value["schema"], schemas)?;
    if schema != 0 {
        presence |= 1 << 2;
        var(&mut fields, schema);
    }
    if !value["event_id"].is_null() {
        let event = number(&value["event_id"], u64::from(u32::MAX))?;
        if event != 0 {
            presence |= 1 << 3;
            var(&mut fields, event);
        }
    }
    if let Some(name) = value["event"].as_str() {
        presence |= 1 << 4;
        string(&mut fields, name);
    }
    if let Some(body) = value.get("body") {
        presence |= 1 << 5;
        encode_value(body, &mut fields, 0)?;
    }
    if !value["trace_id"].is_null() {
        let bytes = hex_bytes::<16>(required_string(&value["trace_id"])?)?;
        if bytes != [0; 16] {
            presence |= 1 << 6;
            fields.extend(bytes);
        }
    }
    if !value["span_id"].is_null() {
        let bytes = hex_bytes::<8>(required_string(&value["span_id"])?)?;
        if bytes != [0; 8] {
            presence |= 1 << 7;
            fields.extend(bytes.into_iter().rev());
        }
    }
    if !value["trace_flags"].is_null() {
        presence |= 1 << 8;
        fields.push(number(&value["trace_flags"], 255)? as u8);
    }
    for (i, key) in ["operation_id", "parent_operation_id", "correlation_id"]
        .into_iter()
        .enumerate()
    {
        if let Some(text) = value[key].as_str() {
            presence |= 1 << (9 + i);
            string(&mut fields, text);
        }
    }
    if !value["exception"].is_null() {
        presence |= 1 << 12;
        exception(&value["exception"], &mut fields, 0)?;
    }
    let context = reference(&value["context"], contexts)?;
    if context != 0 {
        presence |= 1 << 13;
        var(&mut fields, context);
    }
    if !value["flags"].is_null() {
        presence |= 1 << 14;
        fields.push(number(&value["flags"], 7)? as u8);
    }
    var(out, presence);
    var(out, sequence);
    signed(out, timestamp(&value["time"])?);
    out.push(number(&value["severity_number"], 24)? as u8);
    out.extend(fields);
    if value["attributes"].is_null() {
        var(out, 0);
    } else {
        pairs(&value["attributes"], out, 0, 4096)?;
    }
    Ok(())
}

fn pairs(value: &Value, out: &mut Vec<u8>, depth: u8, max: usize) -> Result<()> {
    let fields = value
        .as_array()
        .filter(|fields| fields.len() <= max)
        .ok_or_else(|| invalid("invalid JSONL attribute list"))?;
    var(out, fields.len() as u64);
    for field in fields {
        let field = field
            .as_array()
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| invalid("expected [key, value]"))?;
        string(out, required_string(&field[0])?);
        encode_value(&field[1], out, depth)?;
    }
    Ok(())
}

fn exception(value: &Value, out: &mut Vec<u8>, depth: u8) -> Result<()> {
    if depth > 8 {
        return Err(invalid("JSONL exception nesting too deep"));
    }
    string(out, required_string(&value["type"])?);
    let messages =
        [value.get("message"), value.get("stack")].map(|value| value.filter(|v| !v.is_null()));
    out.push(u8::from(messages[0].is_some()) | u8::from(messages[1].is_some()) << 1);
    for value in messages.into_iter().flatten() {
        encode_value(value, out, 0)?;
    }
    let inner = if value["inner"].is_null() {
        &[][..]
    } else {
        value["inner"]
            .as_array()
            .filter(|a| a.len() <= 64)
            .ok_or_else(|| invalid("invalid JSONL exception list"))?
    };
    var(out, inner.len() as u64);
    for value in inner {
        exception(value, out, depth + 1)?;
    }
    Ok(())
}

pub(super) fn hex_bytes<const N: usize>(text: &str) -> Result<[u8; N]> {
    if text.len() != N * 2 {
        return Err(invalid("incorrect hexadecimal length"));
    }
    let mut bytes = [0u8; N];
    for (i, chars) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let n = |c| {
            (c as char)
                .to_digit(16)
                .ok_or_else(|| invalid("invalid hexadecimal digit"))
        };
        bytes[i] = ((n(chars[0])? << 4) | n(chars[1])?) as u8;
    }
    Ok(bytes)
}

pub(super) fn encode_value(value: &Value, out: &mut Vec<u8>, depth: u8) -> Result<()> {
    if depth > 32 {
        return Err(invalid("JSONL value nesting too deep"));
    }
    match value {
        Value::Null => out.push(0),
        Value::Bool(b) => out.push(if *b { 2 } else { 1 }),
        Value::Number(n) => {
            if let Some(n) = n.as_i64() {
                out.push(3);
                signed(out, n);
            } else if let Some(n) = n.as_u64() {
                out.push(4);
                var(out, n);
            } else {
                let n = n
                    .to_string()
                    .parse::<f64>()
                    .map_err(|_| invalid("invalid JSONL float"))?;
                out.push(5);
                out.extend(n.to_bits().to_le_bytes());
            }
        }
        Value::String(value) => {
            out.push(6);
            string(out, value);
        }
        Value::Array(values) => {
            out.push(8);
            var(out, values.len() as u64);
            for value in values {
                encode_value(value, out, depth + 1)?;
            }
        }
        Value::Object(values) => {
            if values.len() == 1 {
                let (name, value) = values.iter().next().unwrap();
                match name.as_str() {
                    "$u64" => {
                        out.push(4);
                        var(out, parse(value)?);
                        return Ok(());
                    }
                    "$f64bits" => {
                        out.push(5);
                        out.extend(hex_bytes::<8>(required_string(value)?)?.into_iter().rev());
                        return Ok(());
                    }
                    "$f64" => {
                        let n = match required_string(value)? {
                            "Infinity" => f64::INFINITY,
                            "-Infinity" => f64::NEG_INFINITY,
                            _ => return Err(invalid("invalid non-finite float")),
                        };
                        out.push(5);
                        out.extend(n.to_bits().to_le_bytes());
                        return Ok(());
                    }
                    "$bytes" | "$utf16le" => {
                        let data = STANDARD
                            .decode(required_string(value)?)
                            .map_err(|_| invalid("invalid base64 JSONL value"))?;
                        let utf16 = name == "$utf16le";
                        if utf16 && data.len() % 2 != 0 {
                            return Err(invalid("invalid UTF-16 byte length"));
                        }
                        out.push(if utf16 { 14 } else { 7 });
                        var(out, (data.len() / if utf16 { 2 } else { 1 }) as u64);
                        out.extend(data);
                        return Ok(());
                    }
                    "$ts" => {
                        out.push(10);
                        signed(out, timestamp(value)?);
                        return Ok(());
                    }
                    "$dur_ns" => {
                        out.push(11);
                        signed(out, parse(value)?);
                        return Ok(());
                    }
                    "$uuid" => {
                        out.push(12);
                        out.extend(hex_bytes::<16>(&required_string(value)?.replace('-', ""))?);
                        return Ok(());
                    }
                    "$dec" => {
                        out.push(13);
                        out.extend(decimal(required_string(value)?)?.to_le_bytes());
                        return Ok(());
                    }
                    "$map" => {
                        out.push(9);
                        return pairs(value, out, depth + 1, usize::MAX);
                    }
                    _ => {}
                }
            }
            out.push(9);
            var(out, values.len() as u64);
            for (key, value) in values {
                string(out, key);
                encode_value(value, out, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn decimal(value: &str) -> Result<u128> {
    let (value, sign) = value
        .strip_prefix('-')
        .map_or((value, 0u128), |v| (v, 1u128 << 127));
    let (whole, frac) = value.split_once('.').unwrap_or((value, ""));
    let mut scale = frac.len();
    let mut digits = format!("{whole}{frac}");
    while scale > 0
        && (scale > 28 || digits.trim_start_matches('0').len() > 29)
        && digits.ends_with('0')
    {
        digits.pop();
        scale -= 1;
    }
    let mantissa: u128 = digits
        .parse()
        .ok()
        .filter(|n| *n < 1u128 << 96)
        .ok_or_else(|| invalid("invalid decimal mantissa"))?;
    if scale > 28 {
        return Err(invalid("invalid decimal scale"));
    }
    Ok(sign | (scale as u128) << 112 | mantissa)
}

pub struct Export {
    pub content: Vec<u8>,
    schemas: HashMap<(u64, usize), usize>,
    contexts: HashMap<(u64, usize), usize>,
}

impl Export {
    pub fn new(store_id: &str) -> Result<Self> {
        let mut export = Self {
            content: Vec::new(),
            schemas: HashMap::new(),
            contexts: HashMap::new(),
        };
        export.line(&json!({"type": "header", "format": "latticelog.jsonl", "version": 1, "store_id": store_id }))?;
        Ok(export)
    }

    pub fn write<'a>(&mut self, block: &Block<'a>, row: &Row<'a>, segment: &Segment) -> Result<()> {
        let mut schema = 0;
        let reference = row.schema_reference();
        if reference != 0 {
            let key = (segment.id, reference);
            schema = if let Some(&schema) = self.schemas.get(&key) {
                schema
            } else {
                let schema = self.schemas.len() + 1;
                let mut definition = schema_definition(&segment.schemas[reference - 1])?;
                definition["type"] = json!("schema");
                definition["ref"] = json!(schema);
                self.line(&definition)?;
                self.schemas.insert(key, schema);
                schema
            };
        }
        let context = self.context(segment, row.context)?;
        self.line(&block.lossless(row, schema, context, &segment.schemas)?)
    }

    fn context(&mut self, segment: &Segment, reference: usize) -> Result<usize> {
        if reference == 0 {
            return Ok(0);
        }
        let key = (segment.id, reference);
        if let Some(&id) = self.contexts.get(&key) {
            return Ok(id);
        }
        let source = &segment.contexts[reference - 1];
        let parent = self.context(segment, source.parent)?;
        let id = self.contexts.len() + 1;
        self.line(&source.lossless(id, parent)?)?;
        self.contexts.insert(key, id);
        Ok(id)
    }

    fn line(&mut self, value: &Value) -> Result<()> {
        serde_json::to_writer(&mut self.content, value)?;
        self.content.push(b'\n');
        Ok(())
    }
}

pub fn schema_definition(schema: &Schema) -> Result<Value> {
    let mut bytes = Bytes(&schema.encoded);
    let text = |bytes: &mut Bytes<'_>| -> Result<String> {
        Ok(std::str::from_utf8(bytes.utf8()?)
            .expect("validated UTF-8")
            .to_owned())
    };
    let mut value = json!({
        "id": bytes.var()?, "name": text(&mut bytes)?, "version": bytes.var()?, "severity_number": bytes.byte()?,
    });
    let bits = bytes.byte()?;
    for (bit, key) in [(1, "template"), (2, "description")] {
        if bits & bit != 0 {
            value[key] = json!(text(&mut bytes)?);
        }
    }
    let count = bytes.count(4, 4096)?;
    let mut fields = Vec::with_capacity(count);
    for _ in 0..count {
        let name = text(&mut bytes)?;
        let kind = KINDS[usize::from(bytes.byte()?)];
        let sensitivity = bytes.byte()?;
        let mut field = json!({"name": name, "kind": kind});
        if sensitivity != 0 {
            field["sensitivity"] = json!(SENSITIVITY[usize::from(sensitivity)]);
        }
        if bytes.byte()? != 0 {
            field["description"] = json!(text(&mut bytes)?);
        }
        fields.push(field);
    }
    bytes.end()?;
    value["fields"] = json!(fields);
    Ok(value)
}
