//! OTLP/JSON import, as whole requests or one request per line.
use super::*;

pub(super) struct OtlpRecord {
    record: Record,
    resource: usize,
    scope: Option<usize>,
}

pub(super) struct OtlpRequest {
    resources: Vec<Vec<Value>>,
    scopes: Vec<(String, Vec<Value>, usize)>,
    records: Vec<OtlpRecord>,
}

pub(super) fn import_otlp(
    input: &mut impl BufRead,
    writer: &mut Writer<'_>,
    loss: &mut Loss,
) -> Result<()> {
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
pub(super) fn parse_otlp(data: &[u8], loss: &mut Loss) -> Result<OtlpRequest> {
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

pub(super) fn write_otlp(request: OtlpRequest, writer: &mut Writer<'_>) -> Result<()> {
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
pub(super) fn lossy_line(line: &[u8], error: &str, number: i64, context: i32, now: i64) -> Record {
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
pub(super) fn import_otlp_lines(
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
pub(super) fn import_canonical_lines(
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

pub(super) fn otlp_error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub(super) fn otlp_record(value: &Json, loss: &mut Loss) -> Result<Record> {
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
pub(super) fn otlp_int(value: &Json) -> Result<i64> {
    match value {
        Json::String(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => text
            .parse::<u64>()
            .map(|n| n as i64)
            .map_err(|_| invalid("Invalid fixed64 timestamp.")),
        Json::Number(text) => integer(text).ok_or_else(|| invalid("Invalid OTLP integer.")),
        _ => Err(invalid("Invalid fixed64 timestamp.")),
    }
}

pub(super) fn read_attributes(value: &Json, depth: usize) -> Result<Vec<Value>> {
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

pub(super) fn any_value(value: &Json, depth: usize) -> Result<Value> {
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
