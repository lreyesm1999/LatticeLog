//! Exports of the canonical documents of a store: OTLP/JSON, canonical JSONL and raw text.
use super::*;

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

    pub(super) fn line(&mut self, line: &[u8]) -> Result<()> {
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

    pub(super) fn raw(&mut self, doc: &Value) -> Result<()> {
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

    pub(super) fn root(&self, mut context: i64) -> i64 {
        while let Some(&(parent, _)) = self.contexts.get(&context) {
            if parent == 0 {
                break;
            }
            context = parent;
        }
        context
    }

    pub(super) fn otlp(&mut self, doc: &Value) -> Result<()> {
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

pub(super) fn super_timestamp(value: &Value) -> Result<i64> {
    value
        .as_str()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .and_then(|time| time.timestamp_nanos_opt())
        .ok_or_else(|| invalid("invalid canonical timestamp"))
}

pub(super) fn write_string(out: &mut Vec<u8>, text: &str) -> Result<()> {
    serde_json::to_writer(out, text)?;
    Ok(())
}

pub(super) fn write_attributes<'a>(
    out: &mut Vec<u8>,
    attributes: impl Iterator<Item = &'a Value>,
    loss: &mut Loss,
) -> Result<()> {
    out.extend_from_slice(b"\"attributes\":");
    write_pairs(out, attributes, loss)
}

pub(super) fn write_pairs<'a>(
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
pub(super) fn write_any(out: &mut Vec<u8>, value: &Value, loss: &mut Loss) -> Result<()> {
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
