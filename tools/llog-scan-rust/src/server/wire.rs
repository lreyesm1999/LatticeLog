use super::{hex, log::Log, time_text};
use crate::{
    Result, invalid,
    records::{Bytes, read_schema},
};
use flate2::read::MultiGzDecoder;
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io::Read,
    sync::Arc,
};

pub type Schemas = Log<Schema>;
pub type Contexts = Log<Context>;

pub const MAX_REQUEST: usize = 8 * 1024 * 1024;
pub const MAX_BATCH: u32 = 50_000;
pub const OBSERVED: u64 = 1;
const MONOTONIC: u64 = 1 << 1;
const SCHEMA: u64 = 1 << 2;
const EVENT_ID: u64 = 1 << 3;
const EVENT_NAME: u64 = 1 << 4;
const BODY: u64 = 1 << 5;
const TRACE: u64 = 1 << 6;
const SPAN: u64 = 1 << 7;
const TRACE_FLAGS: u64 = 1 << 8;
const OPERATION: u64 = 1 << 9;
const PARENT: u64 = 1 << 10;
const CORRELATION: u64 = 1 << 11;
const EXCEPTION: u64 = 1 << 12;
pub const CONTEXT: u64 = 1 << 13;
const FLAGS: u64 = 1 << 14;
pub const SHAPED: u64 = 1 << 15;
pub const INHERIT: u64 = 1 << 16;
pub const LINK_FIELDS: u64 = TRACE | SPAN | TRACE_FLAGS | OPERATION | PARENT | CORRELATION;
pub const CONTEXT_FIELDS: u64 = LINK_FIELDS | CONTEXT;
const SUPPORTED: u64 = (INHERIT << 1) - 1;

pub fn var(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

pub fn signed(out: &mut Vec<u8>, n: i64) {
    var(out, ((n as u64) << 1) ^ ((n >> 63) as u64));
}

pub fn string(out: &mut Vec<u8>, s: &str) {
    var(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn utf8<'a>(bytes: &mut Bytes<'a>) -> Result<&'a str> {
    Ok(std::str::from_utf8(bytes.utf8()?).expect("checked UTF-8"))
}

fn text<'a>(bytes: &mut Bytes<'a>, dict: Option<&[&'a str]>) -> Result<&'a str> {
    if let Some(dict) = dict {
        let key = bytes.var()?;
        if key != 0 {
            return dict
                .get((key - 1) as usize)
                .copied()
                .ok_or_else(|| invalid("invalid text reference"));
        }
    }
    utf8(bytes)
}

pub struct Batch {
    pub producer: String,
    pub first: u64,
    pub last: u64,
    pub count: u32,
    pub allow_gap: bool,
    pub data: Vec<u8>,
}

pub struct BatchBlock<'a> {
    pub schemas: Schemas,
    pub contexts: Contexts,
    pub block: Block<'a>,
}

impl Batch {
    pub fn read(request: &[u8]) -> Result<Self> {
        if request.len() < 48
            || request.len() > MAX_REQUEST
            || &request[..5] != b"LLIB\x01"
            || !matches!(request[5], 1 | 2)
            || request[6] > 1
            || request[7] > 1
            || request[8..24] == [0; 16]
        {
            return Err(invalid("expected an LLIB v1 envelope"));
        }
        let first = u64::from_le_bytes(request[24..32].try_into().unwrap());
        let last = u64::from_le_bytes(request[32..40].try_into().unwrap());
        let count = crate::le32(&request[40..44]);
        let input = &request[48..];
        if first == 0
            || last > i64::MAX as u64
            || count == 0
            || count > MAX_BATCH
            || last.checked_sub(first) != Some(u64::from(count) - 1)
            || crc32fast::hash(input) != crate::le32(&request[44..48])
        {
            return Err(invalid("invalid batch bounds or checksum"));
        }
        let data = if request[6] == 0 {
            input.to_vec()
        } else {
            let max = crate::MAX_PAYLOAD.min(input.len().saturating_mul(1100).saturating_add(64));
            let mut decoded = Vec::new();
            MultiGzDecoder::new(input)
                .take(max as u64 + 1)
                .read_to_end(&mut decoded)?;
            if decoded.len() > max {
                return Err(invalid("decompressed batch exceeds its limit"));
            }
            decoded
        };
        let producer = hex(&request[8..24]);
        let data = if request[5] == 1 {
            super::exchange::normalize(&data, &producer, first, count)?
        } else {
            data
        };
        Ok(Self {
            producer,
            first,
            last,
            count,
            allow_gap: request[7] != 0,
            data,
        })
    }

    pub fn block(&self) -> Result<BatchBlock<'_>> {
        let decoded = decode_block(&self.data, self.count)?;
        if decoded
            .block
            .rows
            .iter()
            .enumerate()
            .any(|(i, row)| row.sequence != self.first + i as u64)
        {
            return Err(invalid("record sequences do not match the envelope"));
        }
        Ok(decoded)
    }
}

pub fn decode_block(data: &[u8], count: u32) -> Result<BatchBlock<'_>> {
    let mut body = Bytes(data);
    let length = body.count(1, crate::MAX_PAYLOAD)?;
    let mut catalog = Bytes(body.take(length)?);
    let mut schemas = Schemas::default();
    read_schemas(&mut schemas, &mut catalog)?;
    let mut contexts = Contexts::default();
    read_contexts(&mut contexts, &mut catalog)?;
    catalog.end()?;
    let codec = body.byte()?;
    if codec > 2 {
        return Err(invalid("unknown LLIB block codec"));
    }
    let block = Block::read(body.0, codec, count, &schemas, contexts.len())?;
    Ok(BatchBlock {
        schemas,
        contexts,
        block,
    })
}

#[derive(Clone)]
pub struct Schema {
    pub encoded: Arc<[u8]>,
    id: u32,
    name: String,
    template: Option<String>,
    fields: Vec<SchemaField>,
    secrets: HashSet<String>,
}

#[derive(Clone)]
pub struct SchemaField {
    name: String,
    kind: u8,
    secret: bool,
}

impl SchemaField {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn kind(&self) -> u8 {
        self.kind
    }
}

pub fn read_schemas(schemas: &mut Schemas, bytes: &mut Bytes<'_>) -> Result<()> {
    let count = bytes.count(5, usize::MAX)?;
    for _ in 0..count {
        let start = bytes.0;
        let mut fields = Vec::new();
        let (id, name, template) = read_schema(bytes, |key, kind, sensitivity| {
            fields.push(SchemaField {
                name: checked_text(key).into(),
                kind,
                secret: sensitivity == 2,
            });
        })?;
        let mut seen = HashSet::new();
        let secrets = if fields.iter().any(|field| field.secret) {
            fields
                .iter()
                .filter(|field| seen.insert(field.name.as_str()) && field.secret)
                .map(|field| field.name.clone())
                .collect()
        } else {
            HashSet::new()
        };
        schemas.push(Schema {
            encoded: Arc::from(&start[..start.len() - bytes.0.len()]),
            id,
            name: checked_text(name).into(),
            template: template.map(checked_text).map(str::to_owned),
            fields,
            secrets,
        });
    }
    Ok(())
}

fn checked_text(value: &[u8]) -> &str {
    std::str::from_utf8(value).expect("checked UTF-8")
}

#[derive(Clone)]
pub struct Context {
    pub parent: usize,
    pub fields: Vec<u8>,
    pub service: Option<String>,
    pub provenance: Option<(String, u64)>,
    depth: u8,
}

pub fn provenance(contexts: &Contexts, mut current: usize) -> Option<&(String, u64)> {
    while current != 0 {
        let context = &contexts[current - 1];
        if let Some(producer) = &context.provenance {
            return Some(producer);
        }
        current = context.parent;
    }
    None
}

impl Context {
    pub fn depth_limit_reached(&self) -> bool {
        self.depth == 64
    }

    pub fn wrapper(parent: usize, contexts: &Contexts, producer: &str, first: u64) -> Result<Self> {
        let fields = ingest_fields(producer, first);
        let previous = parent.checked_sub(1).map(|i| &contexts[i]);
        let depth = previous.map_or(1, |context| context.depth + 1);
        if depth > 64 {
            return Err(invalid("ingest context would exceed the depth limit"));
        }
        Ok(Self {
            parent,
            fields,
            depth,
            service: previous.and_then(|context| context.service.clone()),
            provenance: Some((producer.into(), first)),
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        var(out, self.parent as u64);
        out.extend_from_slice(&self.fields);
    }

    pub fn write_friendly(&self, out: &mut Map<String, Value>, redact: bool) -> Result<()> {
        let mut bytes = Bytes(&self.fields);
        if bytes.take(2)?[1] != 0 {
            utf8(&mut bytes)?;
        }
        for _ in 0..bytes.count(2, 4096)? {
            let key = utf8(&mut bytes)?;
            let value = read_value(&mut bytes, None, redact)?;
            out.insert(key.into(), redact_key(key, value, redact));
        }
        Ok(())
    }

    pub fn lossless(&self, id: usize, parent: usize) -> Result<Value> {
        let mut bytes = Bytes(&self.fields);
        let header = bytes.take(2)?;
        let kind = ["Resource", "Scope", "Operation", "Request", "Custom"][usize::from(header[0])];
        let mut value = json!({"type": "context", "ref": id, "kind": kind});
        if parent != 0 {
            value["parent"] = json!(parent);
        }
        if header[1] != 0 {
            value["name"] = json!(utf8(&mut bytes)?);
        }
        let count = bytes.count(2, 4096)?;
        let mut attrs = Vec::with_capacity(count);
        for _ in 0..count {
            let key = utf8(&mut bytes)?;
            attrs.push(json!([key, WireValue::read(&mut bytes, None)?.lossless()?]));
        }
        value["attributes"] = json!(attrs);
        Ok(value)
    }
}

/// The fields of a context `ingest` (ingest-protocol.md): kind Custom, name `ingest`, the producer and the first local
/// sequence number of the records stored with it.
fn ingest_fields(producer: &str, first: u64) -> Vec<u8> {
    let mut fields = vec![4, 1];
    string(&mut fields, "ingest");
    var(&mut fields, 2);
    string(&mut fields, "ingest.producer");
    fields.push(6);
    string(&mut fields, producer);
    string(&mut fields, "ingest.first_local_seq");
    fields.push(3);
    signed(&mut fields, first as i64);
    fields
}

/// Context kind 5 (format 0.4, required feature bit 0): a context `ingest` in a few bytes instead of about 90. Readers
/// expand it to the Custom context it stands for, so it reads, exports and compares exactly as that one.
const COMPACT_INGEST: u8 = 5;

/// The producer of a context `ingest` as 16 bytes, when it is written in lowercase hex as ingest writes it.
fn producer_bytes(producer: &str) -> Option<[u8; 16]> {
    let text = producer.as_bytes();
    if text.len() != 32 {
        return None;
    }
    let mut out = [0; 16];
    for (i, pair) in text.chunks(2).enumerate() {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        out[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

/// Writes the context entries of a segment, in order. With `compact`, contexts `ingest` take kind 5: a reference to an
/// earlier one of the same producer and the difference of their first local sequence numbers, or the producer's 16
/// bytes and the number when there is no earlier one.
pub struct ContextWriter {
    compact: bool,
    /// The latest context `ingest` written for each producer: its reference and first local sequence number.
    latest: HashMap<String, (usize, u64)>,
}

impl ContextWriter {
    pub fn new(compact: bool) -> Self {
        Self {
            compact,
            latest: HashMap::new(),
        }
    }

    /// Writes `contexts[reference - 1]`. Every context before it is already written, with this writer or another one.
    pub fn write(&mut self, contexts: &Contexts, reference: usize, out: &mut Vec<u8>) {
        let context = &contexts[reference - 1];
        let compact = self
            .compact
            .then_some(context.provenance.as_ref())
            .flatten()
            .filter(|(producer, first)| context.fields == ingest_fields(producer, *first))
            .and_then(|(producer, first)| Some((producer, *first, producer_bytes(producer)?)));
        let Some((producer, first, id)) = compact else {
            context.write(out);
            return;
        };
        var(out, context.parent as u64);
        out.push(COMPACT_INGEST);
        // A reference from before a failed append was undone may point past the catalog or at another context.
        match self.latest.get(producer.as_str()) {
            Some(&(earlier, earlier_first))
                if earlier < reference
                    && contexts[earlier - 1].provenance.as_ref()
                        == Some(&(producer.clone(), earlier_first)) =>
            {
                var(out, earlier as u64);
                signed(out, first as i64 - earlier_first as i64);
            }
            _ => {
                var(out, 0);
                out.extend_from_slice(&id);
                var(out, first);
            }
        }
        self.latest.insert(producer.clone(), (reference, first));
    }
}

pub fn read_contexts(contexts: &mut Contexts, bytes: &mut Bytes<'_>) -> Result<()> {
    // Four bytes at least, in either form.
    for _ in 0..bytes.count(4, usize::MAX)? {
        let parent = bytes.var()? as usize;
        if parent > contexts.len() {
            return Err(invalid("context parent not defined"));
        }
        if bytes.0.first() == Some(&COMPACT_INGEST) {
            bytes.byte()?;
            let (producer, first) = match bytes.var()? as usize {
                0 => {
                    let producer = hex(bytes.take(16)?);
                    (producer, bytes.var()?)
                }
                earlier => {
                    let Some((producer, earlier_first)) = earlier
                        .checked_sub(1)
                        .and_then(|i| contexts.get(i))
                        .and_then(|context| context.provenance.clone())
                        .filter(|(producer, _)| producer_bytes(producer).is_some())
                    else {
                        return Err(invalid(
                            "compact ingest context refers to no ingest context",
                        ));
                    };
                    let first = i128::from(earlier_first) + i128::from(bytes.signed()?);
                    (producer, u64::try_from(first).unwrap_or(0))
                }
            };
            if first == 0 || first > i64::MAX as u64 {
                return Err(invalid("invalid first local sequence in an ingest context"));
            }
            contexts.push(Context::wrapper(parent, contexts, &producer, first)?);
            continue;
        }
        let fields = bytes.0;
        let kind = bytes.byte()?;
        let named = bytes.byte()?;
        if kind > 4 || named > 1 {
            return Err(invalid("invalid context fields"));
        }
        let name = if named == 1 { Some(utf8(bytes)?) } else { None };
        let previous = parent.checked_sub(1).map(|i| &contexts[i]);
        let depth = previous.map_or(1, |context| context.depth + 1);
        if depth > 64 {
            return Err(invalid("context is too deep"));
        }
        let mut service = previous.and_then(|context| context.service.clone());
        let mut producer = None;
        let mut first = None;
        for _ in 0..bytes.count(2, 4096)? {
            let key = utf8(bytes)?;
            let value = bytes.0;
            bytes.value(None, 0)?;
            let mut payload = Bytes(&value[1..]);
            match (key, value[0]) {
                ("service.name", 6) => service = Some(utf8(&mut payload)?.into()),
                ("service.name", _) => service = None,
                ("ingest.producer", 6) => producer = Some(utf8(&mut payload)?.to_owned()),
                ("ingest.first_local_seq", 3) => first = u64::try_from(payload.signed()?).ok(),
                _ => {}
            }
        }
        let provenance = if kind == 4 && name == Some("ingest") {
            producer.zip(first).filter(|(id, first)| {
                *first != 0 && id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
            })
        } else {
            None
        };
        contexts.push(Context {
            parent,
            fields: fields[..fields.len() - bytes.0.len()].to_vec(),
            depth,
            service,
            provenance,
        });
    }
    Ok(())
}

/// The key of the footer's id filter (llog-format-v0.md, 7.2).
pub fn link_hash(kind: u8, text: &str) -> u64 {
    [kind, b':']
        .into_iter()
        .chain(text.bytes())
        .fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}

pub struct Block<'a> {
    codec: u8,
    dictionary_bytes: &'a [u8],
    dictionary: Vec<&'a str>,
    links: Vec<Links<'a>>,
    pub rows: Vec<Row<'a>>,
}

pub struct Row<'a> {
    pub sequence: u64,
    pub timestamp: i64,
    pub severity: u8,
    event: Option<&'a str>,
    pub context: usize,
    presence: u64,
    schema: usize,
    observed: i64,
    monotonic: Option<i64>,
    event_id: Option<u32>,
    body: Option<&'a [u8]>,
    links: Option<usize>,
    exception: Option<&'a [u8]>,
    attrs: &'a [u8],
    name_body: &'a [u8],
    flags: u8,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Links<'a> {
    pub trace: Option<[u8; 16]>,
    pub span: Option<u64>,
    pub flags: Option<u8>,
    pub operations: [Option<&'a str>; 3],
}

impl<'a> Links<'a> {
    fn read(
        bytes: &mut Bytes<'a>,
        dictionary: Option<&[&'a str]>,
        codec: u8,
        bits: u64,
        traces: &mut Vec<[u8; 16]>,
    ) -> Result<Self> {
        let trace = if bits & TRACE != 0 {
            let reference = if codec == 2 { bytes.var()? } else { 0 };
            let trace = if reference == 0 {
                let trace: [u8; 16] = bytes.take(16)?.try_into().unwrap();
                if trace == [0; 16] {
                    return Err(invalid("zero trace ID"));
                }
                if codec == 2 {
                    traces.push(trace);
                }
                trace
            } else {
                *traces
                    .get(usize::try_from(reference - 1).unwrap_or(usize::MAX))
                    .ok_or_else(|| invalid("invalid trace reference"))?
            };
            Some(trace)
        } else {
            None
        };
        let span = if bits & SPAN != 0 {
            let span = u64::from_le_bytes(bytes.take(8)?.try_into().unwrap());
            if span == 0 {
                return Err(invalid("zero span ID"));
            }
            Some(span)
        } else {
            None
        };
        let flags = if bits & TRACE_FLAGS != 0 {
            Some(bytes.byte()?)
        } else {
            None
        };
        let mut operations = [None; 3];
        for (operation, flag) in operations.iter_mut().zip([OPERATION, PARENT, CORRELATION]) {
            if bits & flag != 0 {
                *operation = Some(text(bytes, dictionary)?);
            }
        }
        Ok(Self {
            trace,
            span,
            flags,
            operations,
        })
    }

    pub fn presence(&self) -> u64 {
        let initial = u64::from(self.trace.is_some()) * TRACE
            + u64::from(self.span.is_some()) * SPAN
            + u64::from(self.flags.is_some()) * TRACE_FLAGS;
        self.operations
            .iter()
            .zip([OPERATION, PARENT, CORRELATION])
            .fold(initial, |bits, (value, flag)| {
                bits | if value.is_some() { flag } else { 0 }
            })
    }

    fn encode(&self, output: &mut Vec<u8>, raw: bool) {
        if let Some(trace) = self.trace {
            if !raw {
                var(output, 0);
            }
            output.extend_from_slice(&trace);
        }
        if let Some(span) = self.span {
            output.extend_from_slice(&span.to_le_bytes());
        }
        if let Some(flags) = self.flags {
            output.push(flags);
        }
        for value in self.operations.iter().flatten() {
            if !raw {
                var(output, 0);
            }
            string(output, value);
        }
    }
}

impl<'a> Row<'a> {
    pub fn presence(&self) -> u64 {
        self.presence
    }

    /// The observed time to store: the record's own unless it is zero and the writer assigns one.
    pub fn observed_field(&self, assigned: Option<i64>) -> Option<i64> {
        (self.presence & OBSERVED != 0)
            .then_some(self.observed)
            .filter(|&n| n != 0 || assigned.is_none())
            .or(assigned)
    }

    pub fn monotonic(&self) -> Option<i64> {
        self.monotonic
    }

    pub fn own_event_id(&self) -> Option<u32> {
        self.event_id
    }

    pub fn own_event(&self) -> Option<&'a str> {
        self.event
    }

    pub fn raw_body(&self) -> Option<&'a [u8]> {
        self.body
    }

    pub fn raw_exception(&self) -> Option<&'a [u8]> {
        self.exception
    }

    pub fn raw_attributes(&self) -> &'a [u8] {
        self.attrs
    }

    pub fn flags_field(&self) -> Option<u8> {
        (self.presence & FLAGS != 0).then_some(self.flags)
    }

    pub fn fields<'s>(&self, schemas: &'s Schemas) -> Option<&'s [SchemaField]> {
        self.schema(schemas).map(|schema| schema.fields.as_slice())
    }
}

impl Row<'_> {
    pub fn schema_reference(&self) -> usize {
        self.schema
    }

    /// Equal for two consecutive records with the same trace, span, operation and correlation ids.
    pub fn link_reference(&self) -> Option<usize> {
        self.links
    }

    pub fn template<'a>(&self, schemas: &'a Schemas) -> Option<&'a str> {
        self.schema(schemas)
            .and_then(|schema| schema.template.as_deref())
    }

    fn schema<'a>(&self, schemas: &'a Schemas) -> Option<&'a Schema> {
        self.schema.checked_sub(1).map(|i| &schemas[i])
    }

    pub fn effective_event<'a>(&'a self, schemas: &'a Schemas) -> Option<&'a str> {
        self.schema(schemas).map(|s| s.name.as_str()).or(self.event)
    }

    pub fn effective_id(&self, schemas: &Schemas) -> u32 {
        self.schema(schemas)
            .map_or(self.event_id.unwrap_or_default(), |s| s.id)
    }
}

impl<'a> Block<'a> {
    pub fn read(
        input: &'a [u8],
        codec: u8,
        count: u32,
        schemas: &Schemas,
        context_count: usize,
    ) -> Result<Self> {
        if codec > 2 || count == 0 || count as usize > input.len() / 5 {
            return Err(invalid("invalid record block codec or count"));
        }
        let mut bytes = Bytes(input);
        let size = if codec == 0 {
            0
        } else {
            bytes.count(1, 65535)?
        };
        let mut dictionary = Vec::with_capacity(size);
        let mut seen = HashSet::with_capacity(size);
        for _ in 0..size {
            let entry = utf8(&mut bytes)?;
            if !seen.insert(entry) {
                return Err(invalid("duplicate dictionary entry"));
            }
            dictionary.push(entry);
        }
        let dictionary_bytes = &input[..input.len() - bytes.0.len()];
        let dict = (codec != 0).then_some(dictionary.as_slice());
        let dict_size = dict.map(<[_]>::len);
        let mut rows = Vec::with_capacity(count as usize);
        let mut sequence = 0u64;
        let mut timestamp = 0i64;
        let mut context = 0;
        let mut links = Vec::new();
        let mut traces = Vec::new();
        let mut current_links = None;
        for index in 0..count {
            let presence = bytes.var()?;
            if presence & !SUPPORTED != 0
                || codec == 0 && presence & SHAPED != 0
                || presence & INHERIT != 0
                    && (index == 0 || codec != 2 || presence & CONTEXT_FIELDS != 0)
            {
                return Err(invalid("invalid record presence flags"));
            }
            if codec == 0 {
                sequence = bytes.var()?;
                timestamp = bytes.signed()?;
            } else {
                sequence = sequence.wrapping_add_signed(bytes.signed()?);
                timestamp = timestamp.wrapping_add(bytes.signed()?);
            }
            let severity = bytes.byte()?;
            if sequence == 0 || severity > 24 {
                return Err(invalid("invalid sequence or severity"));
            }
            let observed = if presence & OBSERVED != 0 {
                bytes.signed()?
            } else {
                0
            };
            let monotonic = if presence & MONOTONIC != 0 {
                Some(bytes.signed()?)
            } else {
                None
            };
            let schema = if presence & SCHEMA != 0 {
                let reference = bytes.var()?;
                if reference == 0 || reference > schemas.len() as u64 {
                    return Err(invalid("invalid schema reference"));
                }
                reference as usize
            } else {
                0
            };
            let fields = bytes.0;
            let event_id = if presence & EVENT_ID != 0 {
                Some(
                    u32::try_from(bytes.var()?)
                        .ok()
                        .filter(|&id| id != 0)
                        .ok_or_else(|| invalid("invalid event id"))?,
                )
            } else {
                None
            };
            let event = if presence & EVENT_NAME != 0 {
                Some(text(&mut bytes, dict)?)
            } else {
                None
            };
            let body = if presence & BODY != 0 {
                let from = bytes.0;
                bytes.value(dict_size, 0)?;
                Some(&from[..from.len() - bytes.0.len()])
            } else {
                None
            };
            let name_body = &fields[..fields.len() - bytes.0.len()];
            if presence & INHERIT == 0 {
                current_links = if presence & LINK_FIELDS != 0 {
                    links.push(Links::read(&mut bytes, dict, codec, presence, &mut traces)?);
                    Some(links.len() - 1)
                } else {
                    None
                };
            }
            let exception = if presence & EXCEPTION != 0 {
                let start = bytes.0;
                bytes.exception(dict_size, 0)?;
                Some(&start[..start.len() - bytes.0.len()])
            } else {
                None
            };
            if presence & INHERIT == 0 {
                context = if presence & CONTEXT != 0 {
                    bytes.var()? as usize
                } else {
                    0
                };
                if context > context_count || presence & CONTEXT != 0 && context == 0 {
                    return Err(invalid("invalid context reference"));
                }
            }
            let flags = if presence & FLAGS != 0 {
                bytes.byte()?
            } else {
                0
            };
            if flags > 7 {
                return Err(invalid("invalid record flags"));
            }
            let attrs = bytes.0;
            if presence & SHAPED != 0 {
                let schema = schema
                    .checked_sub(1)
                    .map(|i| &schemas[i])
                    .ok_or_else(|| invalid("shaped attributes without schema"))?;
                bytes.shaped(schema.fields.iter().map(|f| f.kind), dict_size, |_, _| {
                    Ok(())
                })?;
            } else {
                bytes.attrs(dict_size)?;
            }
            rows.push(Row {
                sequence,
                timestamp,
                severity,
                event,
                context,
                presence,
                schema,
                observed,
                monotonic,
                event_id,
                body,
                links: current_links,
                exception,
                attrs: &attrs[..attrs.len() - bytes.0.len()],
                name_body,
                flags,
            });
        }
        bytes.end()?;
        Ok(Self {
            codec,
            dictionary_bytes,
            dictionary,
            links,
            rows,
        })
    }

    fn encode(
        &self,
        rows: &[Row<'a>],
        first: Option<u64>,
        contexts: &[usize],
        schemas: &[usize],
        observed: Option<i64>,
    ) -> Vec<u8> {
        debug_assert!(self.codec != 0 || rows.len() < super::contextual::MIN_RECORDS);
        let mut out = Vec::with_capacity(self.dictionary_bytes.len() + rows.len() * 64);
        out.extend_from_slice(self.dictionary_bytes);
        let raw = self.codec == 0;
        let mut previous = (0u64, 0i64, None);
        for (i, row) in rows.iter().enumerate() {
            let sequence = first.map_or(row.sequence, |first| first + i as u64);
            let context = contexts[row.context];
            let links = row.links.map(|i| &self.links[i]);
            let inherit = !raw && previous.2 == Some((context, links));
            let observed = row.observed_field(observed);
            let presence = (row.presence & !(CONTEXT_FIELDS | INHERIT))
                | if observed.is_some() { OBSERVED } else { 0 }
                | if inherit {
                    INHERIT
                } else {
                    (if context == 0 { 0 } else { CONTEXT }) | links.map_or(0, Links::presence)
                };
            var(&mut out, presence);
            if raw {
                var(&mut out, sequence);
                signed(&mut out, row.timestamp);
            } else {
                signed(&mut out, sequence.wrapping_sub(previous.0) as i64);
                signed(&mut out, row.timestamp.wrapping_sub(previous.1));
            }
            out.push(row.severity);
            if let Some(observed) = observed {
                signed(&mut out, observed);
            }
            if let Some(monotonic) = row.monotonic {
                signed(&mut out, monotonic);
            }
            if row.schema != 0 {
                var(&mut out, schemas[row.schema] as u64);
            }
            out.extend_from_slice(row.name_body);
            if !inherit && let Some(links) = links {
                links.encode(&mut out, raw);
            }
            if let Some(exception) = row.exception {
                out.extend_from_slice(exception);
            }
            if !inherit && context != 0 {
                var(&mut out, context as u64);
            }
            if presence & FLAGS != 0 {
                out.push(row.flags);
            }
            out.extend_from_slice(row.attrs);
            previous = (sequence, row.timestamp, Some((context, links)));
        }
        out
    }

    fn dict(&self) -> Option<&[&'a str]> {
        (self.codec != 0).then_some(&self.dictionary)
    }

    pub fn links_of(&self, row: &Row<'a>) -> Option<&Links<'a>> {
        row.links.map(|index| &self.links[index])
    }

    /// The codec and payload of these records in their new segment.
    pub fn place(
        &self,
        rows: &[Row<'a>],
        schemas: &Schemas,
        place: &super::contextual::Placement<'_>,
    ) -> Result<(u8, Vec<u8>)> {
        if self.codec == 0 && rows.len() >= super::contextual::MIN_RECORDS {
            return Ok((2, super::contextual::encode(self, rows, schemas, place)?));
        }
        let codec = if self.codec == 0 { 0 } else { 2 };
        let data = self.encode(
            rows,
            place.first,
            place.contexts,
            place.schemas,
            place.observed,
        );
        Ok((codec, data))
    }

    /// Appends the record in the Raw codec: the same values without a dictionary, with the given references.
    pub fn append_raw(
        &self,
        row: &Row<'a>,
        schemas: &Schemas,
        schema: usize,
        context: usize,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let dict = self.dict();
        let links = self.links_of(row);
        const KEPT: u64 = OBSERVED | MONOTONIC | EVENT_ID | EVENT_NAME | BODY | EXCEPTION | FLAGS;
        let presence = row.presence & KEPT
            | if schema == 0 { 0 } else { SCHEMA }
            | if context == 0 { 0 } else { CONTEXT }
            | links.map_or(0, Links::presence);
        var(out, presence);
        var(out, row.sequence);
        signed(out, row.timestamp);
        out.push(row.severity);
        if presence & OBSERVED != 0 {
            signed(out, row.observed);
        }
        if let Some(monotonic) = row.monotonic {
            signed(out, monotonic);
        }
        if schema != 0 {
            var(out, schema as u64);
        }
        if let Some(id) = row.event_id {
            var(out, u64::from(id));
        }
        if let Some(name) = row.event {
            string(out, name);
        }
        if let Some(body) = row.body {
            expand(&mut Bytes(body), dict, out)?;
        }
        if let Some(links) = links {
            links.encode(out, true);
        }
        if let Some(exception) = row.exception {
            expand_exception(&mut Bytes(exception), dict, out)?;
        }
        if context != 0 {
            var(out, context as u64);
        }
        if presence & FLAGS != 0 {
            out.push(row.flags);
        }
        let count = if row.presence & SHAPED != 0 {
            row.fields(schemas)
                .ok_or_else(|| invalid("shaped attributes without schema"))?
                .len()
        } else {
            Bytes(row.attrs).count(2, 4096)?
        };
        var(out, count as u64);
        self.attributes(row, schemas, |name, value| {
            string(out, name);
            expand_payload(value.tag, &mut Bytes(value.payload), dict, out)
        })
    }

    pub fn body<'s>(&'s self, row: &Row<'a>) -> Option<WireValue<'s>> {
        row.body.map(|value| WireValue {
            tag: value[0],
            payload: &value[1..],
            dict: self.dict(),
        })
    }

    pub fn attributes<'s>(
        &'s self,
        row: &Row<'a>,
        schemas: &'s Schemas,
        mut visit: impl FnMut(&'s str, WireValue<'s>) -> Result<()>,
    ) -> Result<()> {
        let mut bytes = Bytes(row.attrs);
        let dict = self.dict();
        if row.presence & SHAPED != 0 {
            let schema = row
                .schema(schemas)
                .ok_or_else(|| invalid("shaped attributes without schema"))?;
            let mut names = schema.fields.iter();
            bytes.shaped(
                schema.fields.iter().map(|field| field.kind),
                dict.map(<[_]>::len),
                |tag, payload| {
                    visit(
                        &names.next().unwrap().name,
                        WireValue { tag, payload, dict },
                    )
                },
            )?;
        } else {
            for _ in 0..bytes.count(2, 4096)? {
                let key = text(&mut bytes, dict)?;
                visit(key, WireValue::read(&mut bytes, dict)?)?;
            }
        }
        Ok(())
    }

    pub fn attribute<'s>(
        &'s self,
        row: &Row<'a>,
        schemas: &'s Schemas,
        name: &str,
    ) -> Result<Option<WireValue<'s>>> {
        let mut value = None;
        self.attributes(row, schemas, |key, wire| {
            if key == name && value.is_none() {
                value = Some(wire);
            }
            Ok(())
        })?;
        Ok(value)
    }

    pub fn trace_id(&self, row: &Row<'a>) -> Option<[u8; 16]> {
        row.links.and_then(|i| self.links[i].trace)
    }

    pub fn collect_link_keys(&self, rows: &[Row<'a>], keys: &mut HashSet<u64>) {
        if self.links.is_empty() {
            return;
        }
        let mut previous = None;
        for row in rows {
            if row.links == previous {
                continue;
            }
            previous = row.links;
            let Some(index) = row.links else {
                continue;
            };
            let links = &self.links[index];
            let trace = links.trace.map(|id| hex(&id));
            for (kind, text) in [
                (b't', trace.as_deref()),
                (b'o', links.operations[0]),
                (b'c', links.operations[2]),
            ] {
                if let Some(text) = text {
                    keys.insert(link_hash(kind, text));
                }
            }
        }
    }

    pub fn span_id(&self, row: &Row<'a>) -> Option<u64> {
        row.links.and_then(|i| self.links[i].span)
    }

    pub fn operation(&self, row: &Row<'a>, field: usize) -> Option<&'a str> {
        row.links.and_then(|i| self.links[i].operations[field])
    }

    pub fn exception_type(&self, row: &Row<'a>) -> Result<Option<&'a str>> {
        row.exception
            .map(|data| text(&mut Bytes(data), self.dict()))
            .transpose()
    }

    pub fn exception_message<'s>(&'s self, row: &Row<'a>) -> Result<Option<WireValue<'s>>> {
        let Some(data) = row.exception else {
            return Ok(None);
        };
        let mut data = Bytes(data);
        text(&mut data, self.dict())?;
        if data.byte()? & 1 == 0 {
            return Ok(None);
        }
        Ok(Some(WireValue::read(&mut data, self.dict())?))
    }

    pub fn exception_text(&self, row: &Row<'a>, matches: impl Fn(&str) -> bool) -> Result<bool> {
        let Some(data) = row.exception else {
            return Ok(false);
        };
        let mut data = Bytes(data);
        let dict = self.dict();
        loop {
            if matches(text(&mut data, dict)?) {
                return Ok(true);
            }
            let bits = data.byte()?;
            if bits & 1 != 0 && matches(&WireValue::read(&mut data, dict)?.display()?) {
                return Ok(true);
            }
            if bits & 2 != 0 {
                WireValue::read(&mut data, dict)?;
            }
            if data.var()? == 0 {
                return Ok(false);
            }
        }
    }

    pub fn friendly(
        &self,
        row: &Row<'a>,
        store: &str,
        schemas: &Schemas,
        contexts: &Contexts,
        redact: bool,
    ) -> Result<Value> {
        self.project_event::<true>(row, store, schemas, contexts, redact)
    }

    pub(super) fn report_fields(
        &self,
        row: &Row<'a>,
        store: &str,
        schemas: &Schemas,
        contexts: &Contexts,
    ) -> Result<Value> {
        self.project_event::<false>(row, store, schemas, contexts, true)
    }

    fn project_event<const FULL: bool>(
        &self,
        row: &Row<'a>,
        store: &str,
        schemas: &Schemas,
        contexts: &Contexts,
        redact: bool,
    ) -> Result<Value> {
        let mut event = json!({
            "ref": format!("llog://{store}/e/{}", row.sequence),
            "severity": severity_text(row.severity),
        });
        if FULL {
            event["time"] = json!(time_text(row.timestamp));
            if row.observed != 0 {
                event["observed_time"] = json!(time_text(row.observed));
            }
            let id = row.effective_id(schemas);
            if id != 0 {
                event["event_id"] = json!(id);
            }
        }
        if let Some(name) = row.effective_event(schemas) {
            event["event"] = json!(name);
        }
        if let Some(service) = super::store::service(contexts, row.context) {
            event["service"] = json!(service);
        }
        if let Some(body) = row.body {
            event["body"] = read_value(&mut Bytes(body), self.dict(), redact)?;
        }
        if let Some(trace) = self.trace_id(row) {
            event["trace_id"] = json!(hex(&trace));
        }
        if let Some(span) = self.span_id(row) {
            event["span_id"] = json!(format!("{span:016x}"));
        }
        for (index, name) in ["operation_id", "parent_operation_id", "correlation_id"]
            .into_iter()
            .enumerate()
        {
            if let Some(id) = self.operation(row, index) {
                event[name] = json!(id);
            }
        }
        if let Some(exception) = row.exception {
            event["exception"] = render_exception(&mut Bytes(exception), self.dict(), false)?;
        }
        let attrs = if let Some(schema) = row.schema(schemas) {
            let (attrs, message) = self.schema_attributes(row, schema, redact)?;
            if let Some(message) = message {
                event["message"] = json!(message);
            }
            attrs
        } else {
            pairs(&mut Bytes(row.attrs), self.dict(), redact)?
        };
        if !attrs.as_object().is_some_and(Map::is_empty) {
            event["attributes"] = attrs;
        }
        if FULL && row.context != 0 {
            let mut values = Map::new();
            let mut path = [0; 64];
            let mut depth = 0;
            let mut reference = row.context;
            while reference != 0 {
                path[depth] = reference - 1;
                depth += 1;
                reference = contexts[reference - 1].parent;
            }
            for &index in path[..depth].iter().rev() {
                contexts[index].write_friendly(&mut values, redact)?;
            }
            event["context"] = Value::Object(values);
        }
        if row.flags != 0 {
            event["flags"] = json!(
                [(1, "Redacted"), (2, "RawImport"), (4, "LossyImport")]
                    .into_iter()
                    .filter_map(|(flag, label)| (row.flags & flag != 0).then_some(label))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Ok(event)
    }

    pub fn lossless(
        &self,
        row: &Row<'a>,
        schema: usize,
        context: usize,
        schemas: &Schemas,
    ) -> Result<Value> {
        let mut event = json!({"type": "record", "seq": row.sequence.to_string(), "time": time_text(row.timestamp),
            "severity_number": row.severity });
        if row.observed != 0 {
            event["observed_time"] = json!(time_text(row.observed));
        }
        if let Some(mono) = row.monotonic {
            event["monotonic_ns"] = json!(mono.to_string());
        }
        if schema != 0 {
            event["schema"] = json!(schema);
        }
        if context != 0 {
            event["context"] = json!(context);
        }
        if let Some(id) = row.event_id {
            event["event_id"] = json!(id);
        }
        if let Some(name) = row.event {
            event["event"] = json!(name);
        }
        if let Some(body) = self.body(row) {
            event["body"] = body.lossless()?;
        }
        let mut attrs = Vec::new();
        self.attributes(row, schemas, |key, value| {
            attrs.push(json!([key, value.lossless()?]));
            Ok(())
        })?;
        if !attrs.is_empty() {
            event["attributes"] = json!(attrs);
        }
        if let Some(trace) = self.trace_id(row) {
            event["trace_id"] = json!(hex(&trace));
        }
        if let Some(span) = self.span_id(row) {
            event["span_id"] = json!(format!("{span:016x}"));
        }
        if let Some(flags) = row.links.and_then(|i| self.links[i].flags) {
            event["trace_flags"] = json!(flags);
        }
        for (i, key) in ["operation_id", "parent_operation_id", "correlation_id"]
            .into_iter()
            .enumerate()
        {
            if let Some(value) = self.operation(row, i) {
                event[key] = json!(value);
            }
        }
        if let Some(bytes) = row.exception {
            event["exception"] = render_exception(&mut Bytes(bytes), self.dict(), true)?;
        }
        if row.flags != 0 {
            event["flags"] = json!(row.flags);
        }
        Ok(event)
    }

    fn schema_attributes<'s>(
        &self,
        row: &Row<'a>,
        schema: &'s Schema,
        redact: bool,
    ) -> Result<(Value, Option<String>)>
    where
        'a: 's,
    {
        let mut bytes = Bytes(row.attrs);
        let dict = self.dict();
        let size = dict.map(<[_]>::len);
        let mut raw: Vec<Attribute<'s>> = Vec::new();
        if row.presence & SHAPED != 0 {
            let mut fields = schema.fields.iter();
            bytes.shaped(
                schema.fields.iter().map(|field| field.kind),
                size,
                |tag, payload| {
                    raw.push(Attribute {
                        name: &fields.next().unwrap().name,
                        tag,
                        payload,
                    });
                    Ok(())
                },
            )?;
        } else {
            for _ in 0..bytes.count(2, 4096)? {
                let name = text(&mut bytes, dict)?;
                let tag = bytes.byte()?;
                let start = bytes.0;
                bytes.value_payload(tag, size, 0)?;
                raw.push(Attribute {
                    name,
                    tag,
                    payload: &start[..start.len() - bytes.0.len()],
                });
            }
        }
        let masked = |attr: &Attribute<'_>| {
            redact
                && attr.tag != 0
                && (schema.secrets.contains(attr.name) || sensitive_key(attr.name))
        };
        let mut entries = Vec::with_capacity(raw.len());
        for attr in &raw {
            let value = if masked(attr) {
                json!("[REDACTED]")
            } else {
                read_value_payload(attr.tag, &mut Bytes(attr.payload), dict, redact)?
            };
            entries.push((attr.name, value));
        }
        let message = schema
            .template
            .as_deref()
            .map(|template| render_template(template, &raw, dict, redact, masked))
            .transpose()?;
        Ok((attribute_json(entries), message))
    }
}

/// Copies a value without references to the block dictionary.
fn expand<'a>(bytes: &mut Bytes<'a>, dict: Option<&[&'a str]>, out: &mut Vec<u8>) -> Result<()> {
    let tag = bytes.byte()?;
    expand_payload(tag, bytes, dict, out)
}

fn expand_payload<'a>(
    tag: u8,
    bytes: &mut Bytes<'a>,
    dict: Option<&[&'a str]>,
    out: &mut Vec<u8>,
) -> Result<()> {
    match tag {
        15 => {
            let text = dict
                .and_then(|dict| dict.get(bytes.var().ok()? as usize))
                .ok_or_else(|| invalid("invalid text reference"))?;
            out.push(6);
            string(out, text);
        }
        8 | 9 => {
            let count = bytes.count(if tag == 9 { 2 } else { 1 }, usize::MAX)?;
            out.push(tag);
            var(out, count as u64);
            for _ in 0..count {
                if tag == 9 {
                    string(out, text(bytes, dict)?);
                }
                expand(bytes, dict, out)?;
            }
        }
        _ => {
            let start = bytes.0;
            bytes.value_payload(tag, None, 0)?;
            out.push(tag);
            out.extend_from_slice(&start[..start.len() - bytes.0.len()]);
        }
    }
    Ok(())
}

fn expand_exception<'a>(
    bytes: &mut Bytes<'a>,
    dict: Option<&[&'a str]>,
    out: &mut Vec<u8>,
) -> Result<()> {
    string(out, text(bytes, dict)?);
    let presence = bytes.byte()?;
    out.push(presence);
    for _ in 0..presence.count_ones() {
        expand(bytes, dict, out)?;
    }
    let inner = bytes.count(2, 64)?;
    var(out, inner as u64);
    for _ in 0..inner {
        expand_exception(bytes, dict, out)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct WireValue<'a> {
    pub tag: u8,
    pub payload: &'a [u8],
    dict: Option<&'a [&'a str]>,
}

impl<'a> WireValue<'a> {
    fn read(data: &mut Bytes<'a>, dict: Option<&'a [&'a str]>) -> Result<Self> {
        let tag = data.byte()?;
        let start = data.0;
        data.value_payload(tag, dict.map(<[_]>::len), 0)?;
        Ok(Self {
            tag,
            payload: &start[..start.len() - data.0.len()],
            dict,
        })
    }

    /// The text of a UTF-8 string value.
    pub fn plain_text(&self) -> Result<&'a str> {
        let mut bytes = Bytes(self.payload);
        match (self.tag, self.dict) {
            (6, _) => utf8(&mut bytes),
            (15, Some(dict)) => dict
                .get(bytes.var()? as usize)
                .copied()
                .ok_or_else(|| invalid("invalid text reference")),
            _ => Err(invalid("not a UTF-8 string value")),
        }
    }

    pub fn display(self) -> Result<String> {
        let mut out = String::new();
        display_value(
            self.tag,
            &mut Bytes(self.payload),
            self.dict,
            false,
            false,
            &mut out,
        )?;
        Ok(out)
    }

    pub fn message(self) -> Result<Option<String>> {
        if self.tag == 7 {
            let mut bytes = Bytes(self.payload);
            let length = bytes.count(1, usize::MAX)?;
            return Ok(terminal_text(bytes.take(length)?).map(Cow::into_owned));
        }
        if matches!(self.tag, 6 | 14 | 15) {
            return Ok(Some(self.display()?));
        }
        Ok(None)
    }

    pub fn lossless(self) -> Result<Value> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut bytes = Bytes(self.payload);
        Ok(match self.tag {
            4 => json!({"$u64": bytes.var()?.to_string()}),
            5 => {
                let bits = u64::from_le_bytes(bytes.take(8)?.try_into().unwrap());
                let number = f64::from_bits(bits);
                if number.is_nan() {
                    json!({"$f64bits": format!("{bits:016x}")})
                } else if number.is_infinite() {
                    json!({"$f64": if number.is_sign_negative() { "-Infinity" } else { "Infinity" }})
                } else {
                    json!(number)
                }
            }
            6 => json!(utf8(&mut bytes)?),
            7 => {
                let len = bytes.count(1, usize::MAX)?;
                json!({"$bytes": STANDARD.encode(bytes.take(len)?)})
            }
            8 => {
                let count = bytes.count(1, usize::MAX)?;
                Value::Array(
                    (0..count)
                        .map(|_| Self::read(&mut bytes, self.dict)?.lossless())
                        .collect::<Result<_>>()?,
                )
            }
            9 => {
                let count = bytes.count(2, usize::MAX)?;
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    let key = text(&mut bytes, self.dict)?;
                    fields.push(json!([key, Self::read(&mut bytes, self.dict)?.lossless()?]));
                }
                json!({"$map": fields})
            }
            10 => json!({"$ts": time_text(bytes.signed()?)}),
            11 => json!({"$dur_ns": bytes.signed()?.to_string()}),
            12 => json!({"$uuid": self.display()?}),
            13 => json!({"$dec": self.display()?}),
            15 => json!(self.dict.unwrap()[bytes.var()? as usize]),
            _ => read_value_payload(self.tag, &mut bytes, self.dict, false)?,
        })
    }

    pub fn items(self, mut visit: impl FnMut(Self) -> Result<()>) -> Result<()> {
        let mut data = Bytes(self.payload);
        let map = self.tag == 9;
        for _ in 0..data.count(if map { 2 } else { 1 }, usize::MAX)? {
            if map {
                text(&mut data, self.dict)?;
            }
            visit(Self::read(&mut data, self.dict)?)?;
        }
        Ok(())
    }
}

pub fn context_attribute<'a>(
    contexts: &'a Contexts,
    mut reference: usize,
    name: &str,
) -> Result<Option<WireValue<'a>>> {
    while reference != 0 {
        let context = &contexts[reference - 1];
        let mut bytes = Bytes(&context.fields);
        if bytes.take(2)?[1] != 0 {
            utf8(&mut bytes)?;
        }
        let mut found = None;
        for _ in 0..bytes.count(2, 4096)? {
            let key = utf8(&mut bytes)?;
            let value = WireValue::read(&mut bytes, None)?;
            if key == name {
                found = Some(value);
            }
        }
        if found.is_some() {
            return Ok(found);
        }
        reference = context.parent;
    }
    Ok(None)
}

fn render_exception<'a>(
    data: &mut Bytes<'a>,
    dict: Option<&'a [&'a str]>,
    lossless: bool,
) -> Result<Value> {
    let mut out = json!({"type": text(data, dict)?});
    let presence = data.byte()?;
    for (bit, name) in [(1, "message"), (2, "stack")] {
        if presence & bit != 0 {
            out[name] = if lossless {
                WireValue::read(data, dict)?.lossless()?
            } else {
                read_value(data, dict, false)?
            };
        }
    }
    let count = data.count(2, 64)?;
    if count > 0 {
        out["inner"] = Value::Array(
            (0..count)
                .map(|_| render_exception(data, dict, lossless))
                .collect::<Result<_>>()?,
        );
    }
    Ok(out)
}

pub fn terminal_text(bytes: &[u8]) -> Option<Cow<'_, str>> {
    let raw = std::str::from_utf8(bytes.strip_suffix(b"\r").unwrap_or(bytes)).ok()?;
    if !raw.contains('\u{1b}') {
        return Some(Cow::Borrowed(raw));
    }
    let mut output = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            output.push(ch);
            continue;
        }
        match chars.next() {
            Some('[') => {
                while chars.peek().is_some_and(|ch| (' '..='?').contains(ch)) {
                    chars.next();
                }
                if chars.peek().is_some_and(|ch| ('@'..='~').contains(ch)) {
                    chars.next();
                }
            }
            Some(']') => {
                while let Some(ch) = chars.next() {
                    if ch == '\u{7}' {
                        break;
                    }
                    if ch == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some(' '..='/') => {
                while chars.peek().is_some_and(|ch| (' '..='/').contains(ch)) {
                    chars.next();
                }
                chars.next();
            }
            _ => {}
        }
    }
    Some(Cow::Owned(output))
}

struct Attribute<'a> {
    name: &'a str,
    tag: u8,
    payload: &'a [u8],
}

fn render_template(
    mut template: &str,
    attrs: &[Attribute<'_>],
    dict: Option<&[&str]>,
    redact: bool,
    masked: impl Fn(&Attribute<'_>) -> bool,
) -> Result<String> {
    let mut output = String::new();
    while let Some(index) = template.find(['{', '}']) {
        output.push_str(&template[..index]);
        let brace = template.as_bytes()[index] as char;
        let rest = &template[index + 1..];
        if let Some(suffix) = rest.strip_prefix(brace) {
            output.push(brace);
            template = suffix;
        } else if brace == '}' {
            output.push(brace);
            template = rest;
        } else if let Some((field, suffix)) = rest.split_once('}') {
            let name = field.split_once(':').map_or(field, |(key, _)| key);
            if let Some(attr) = attrs.iter().find(|attr| attr.name == name) {
                display_value(
                    attr.tag,
                    &mut Bytes(attr.payload),
                    dict,
                    redact,
                    masked(attr),
                    &mut output,
                )?;
            } else {
                output.push('{');
                output.push_str(name);
                output.push('}');
            }
            template = suffix;
        } else {
            output.push('{');
            template = rest;
            break;
        }
    }
    output.push_str(template);
    Ok(output)
}

fn display_value<'a>(
    tag: u8,
    bytes: &mut Bytes<'a>,
    dict: Option<&[&'a str]>,
    redact: bool,
    masked: bool,
    output: &mut String,
) -> Result<()> {
    use std::fmt::Write;
    if masked && tag != 0 {
        bytes.value_payload(tag, dict.map(<[_]>::len), 0)?;
        output.push_str("[REDACTED]");
        return Ok(());
    }
    match tag {
        6 => output.push_str(utf8(bytes)?),
        7 => {
            let count = bytes.count(1, usize::MAX)?;
            output.push_str("0x");
            for byte in bytes.take(count)? {
                write!(output, "{byte:02X}").unwrap();
            }
        }
        8 | 9 => {
            let map = tag == 9;
            output.push(if map { '{' } else { '[' });
            let count = bytes.count(if map { 2 } else { 1 }, usize::MAX)?;
            for i in 0..count {
                if i != 0 {
                    output.push_str(", ");
                }
                let mut masked = false;
                if map {
                    let key = text(bytes, dict)?;
                    output.push_str(key);
                    output.push('=');
                    masked = redact && sensitive_key(key);
                }
                let nested = bytes.byte()?;
                display_value(nested, bytes, dict, map && redact, masked, output)?;
            }
            output.push(if map { '}' } else { ']' });
        }
        11 => write!(output, "{}ns", bytes.signed()?).unwrap(),
        14 => {
            let count = bytes.count(2, usize::MAX)?;
            let units = bytes
                .take(count * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            output.extend(
                char::decode_utf16(units).map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER)),
            );
        }
        15 => output.push_str(dict.unwrap()[bytes.var()? as usize]),
        _ => match read_value_payload(tag, bytes, dict, redact)? {
            Value::String(value) => output.push_str(&value),
            Value::Number(value) if tag == 5 => {
                // JSON floats carry a fractional suffix even when their message representation is integral.
                let text = value.to_string();
                output.push_str(text.strip_suffix(".0").unwrap_or(&text));
            }
            value => write!(output, "{value}").unwrap(),
        },
    }
    Ok(())
}

pub fn severity_text(level: u8) -> String {
    let name = match level {
        0 => return "UNSPECIFIED".into(),
        1..=4 => "TRACE",
        5..=8 => "DEBUG",
        9..=12 => "INFO",
        13..=16 => "WARN",
        17..=20 => "ERROR",
        _ => "FATAL",
    };
    let detail = (level - 1) % 4;
    if detail == 0 {
        name.into()
    } else {
        format!("{name}{}", detail + 1)
    }
}

fn redact_key(key: &str, value: Value, redact: bool) -> Value {
    if redact && !value.is_null() && sensitive_key(key) {
        json!("[REDACTED]")
    } else {
        value
    }
}

fn sensitive_key(key: &str) -> bool {
    const FRAGMENTS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "api_key",
        "api-key",
        "authorization",
        "cookie",
        "set-cookie",
        "private_key",
        "credential",
        "session_id",
        "connectionstring",
        "connection_string",
    ];
    FRAGMENTS.iter().any(|fragment| {
        key.as_bytes()
            .windows(fragment.len())
            .any(|window| window.eq_ignore_ascii_case(fragment.as_bytes()))
    })
}

fn pairs<'a>(bytes: &mut Bytes<'a>, dict: Option<&[&'a str]>, redact: bool) -> Result<Value> {
    let count = bytes.count(2, usize::MAX)?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let name = text(bytes, dict)?;
        entries.push((
            name,
            redact_key(name, read_value(bytes, dict, redact)?, redact),
        ));
    }
    Ok(attribute_json(entries))
}

fn attribute_json(entries: Vec<(&str, Value)>) -> Value {
    let mut seen = HashSet::new();
    let duplicate = entries.iter().any(|(name, _)| !seen.insert(*name));
    if duplicate {
        Value::Array(entries.into_iter().map(|(k, v)| json!([k, v])).collect())
    } else {
        Value::Object(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

fn friendly_string(value: &str) -> Value {
    const LIMIT: usize = 4096;
    if value.len() > LIMIT {
        let count = value.encode_utf16().count();
        if count > LIMIT {
            let mut units = 0;
            let cut = value
                .char_indices()
                .find_map(|(offset, ch)| {
                    units += ch.len_utf16();
                    (units > LIMIT).then_some(offset)
                })
                .unwrap();
            return json!(format!(
                "{}…[truncated {} chars]",
                &value[..cut],
                count - LIMIT
            ));
        }
    }
    json!(value)
}

fn read_value<'a>(bytes: &mut Bytes<'a>, dict: Option<&[&'a str]>, redact: bool) -> Result<Value> {
    let tag = bytes.byte()?;
    read_value_payload(tag, bytes, dict, redact)
}

fn read_value_payload<'a>(
    tag: u8,
    bytes: &mut Bytes<'a>,
    dict: Option<&[&'a str]>,
    redact: bool,
) -> Result<Value> {
    // The whole block has already been validated, including value nesting.
    use base64::Engine;
    Ok(match tag {
        0 => Value::Null,
        1 => json!(false),
        2 => json!(true),
        3 => json!(bytes.signed()?),
        4 => json!(bytes.var()?),
        5 => {
            let number = f64::from_le_bytes(bytes.take(8)?.try_into().unwrap());
            if number.is_finite() {
                json!(number)
            } else {
                json!(if number.is_nan() {
                    "NaN"
                } else if number.is_sign_negative() {
                    "-Infinity"
                } else {
                    "Infinity"
                })
            }
        }
        6 => friendly_string(utf8(bytes)?),
        7 => {
            let count = bytes.count(1, usize::MAX)?;
            let bytes = bytes.take(count)?;
            if let Some(text) = terminal_text(bytes) {
                friendly_string(&text)
            } else {
                json!({"$bytes": base64::engine::general_purpose::STANDARD.encode(bytes)})
            }
        }
        8 => {
            let count = bytes.count(1, usize::MAX)?;
            Value::Array(
                (0..count)
                    .map(|_| read_value(bytes, dict, false))
                    .collect::<Result<_>>()?,
            )
        }
        9 => {
            let map = pairs(bytes, dict, redact)?;
            if map.is_array() {
                json!({"$map": map})
            } else {
                map
            }
        }
        10 => json!(time_text(bytes.signed()?)),
        11 => json!({"$dur_ns": bytes.signed()?.to_string()}),
        12 => {
            let value = hex(bytes.take(16)?);
            json!(format!(
                "{}-{}-{}-{}-{}",
                &value[..8],
                &value[8..12],
                &value[12..16],
                &value[16..20],
                &value[20..]
            ))
        }
        13 => {
            let data = u128::from_le_bytes(bytes.take(16)?.try_into().unwrap());
            let mantissa = data & ((1 << 96) - 1);
            let scale = ((data >> 112) & 255) as u32;
            let power = 10u128.pow(scale);
            let sign = if data >> 127 == 1 { "-" } else { "" };
            let decimal = if scale == 0 {
                format!("{sign}{mantissa}")
            } else {
                format!(
                    "{sign}{}.{:0width$}",
                    mantissa / power,
                    mantissa % power,
                    width = scale as usize
                )
            };
            serde_json::from_str(&decimal)?
        }
        14 => {
            let count = bytes.count(2, usize::MAX)?;
            json!({"$utf16le": base64::engine::general_purpose::STANDARD.encode(bytes.take(count * 2)?)})
        }
        15 => friendly_string(dict.unwrap()[bytes.var()? as usize]),
        _ => return Err(invalid("unknown value tag")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn producer(n: u8) -> String {
        hex(&[n; 16])
    }

    fn encode(contexts: &Contexts, compact: bool) -> Vec<u8> {
        let mut out = Vec::new();
        var(&mut out, contexts.len() as u64);
        let mut writer = ContextWriter::new(compact);
        for reference in 1..=contexts.len() {
            writer.write(contexts, reference, &mut out);
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Contexts> {
        let mut contexts = Contexts::default();
        let mut input = Bytes(bytes);
        read_contexts(&mut contexts, &mut input)?;
        input.end()?;
        Ok(contexts)
    }

    fn same(a: &Contexts, b: &Contexts) -> bool {
        a.len() == b.len()
            && a.iter().zip(b.iter()).all(|(a, b)| {
                (a.parent, &a.fields, &a.service, &a.provenance, a.depth)
                    == (b.parent, &b.fields, &b.service, &b.provenance, b.depth)
            })
    }

    /// COMP-06: compact contexts `ingest` decode to exactly the contexts they were written from, whatever the order of
    /// their sequence numbers, and contexts that only look like them stay classic.
    #[test]
    fn compact_ingest_contexts_decode_to_the_classic_ones() {
        let mut contexts = Contexts::default();
        // A resource with a service, then contexts `ingest` of two producers, going back and forth.
        let mut resource = vec![0, 0];
        var(&mut resource, 1);
        string(&mut resource, "service.name");
        resource.push(6);
        string(&mut resource, "shop");
        contexts.push(Context {
            parent: 0,
            fields: resource,
            service: Some("shop".into()),
            provenance: None,
            depth: 1,
        });
        for (parent, producer_number, first) in [
            (1, 1, 1),
            (0, 2, 1 << 40),
            (1, 1, 3),
            (2, 1, 3),
            (1, 2, 5),
            (0, 1, 2),
            (1, 1, i64::MAX as u64),
            (1, 1, 1),
        ] {
            let context =
                Context::wrapper(parent, &contexts, &producer(producer_number), first).unwrap();
            contexts.push(context);
        }
        // An `ingest` context whose producer is not lowercase hex is kept as written.
        let upper = producer(0xab).to_uppercase();
        let context = Context::wrapper(1, &contexts, &upper, 9).unwrap();
        contexts.push(context);

        let classic = encode(&contexts, false);
        let compact = encode(&contexts, true);
        assert!(same(&decode(&classic).unwrap(), &contexts));
        assert!(same(&decode(&compact).unwrap(), &contexts));
        assert!(
            compact.len() * 3 < classic.len(),
            "{} {}",
            compact.len(),
            classic.len()
        );
        let reencoded = encode(&decode(&compact).unwrap(), true);
        assert_eq!(reencoded, compact);

        // An append adds producer 1's context at reference 2 and is undone; producer 2's then takes reference 2. The
        // writer still remembers reference 2 for producer 1, and must not use it.
        let root = Context {
            parent: 0,
            fields: vec![0, 0, 0],
            service: None,
            provenance: None,
            depth: 1,
        };
        let mut undone = Contexts::default();
        undone.push(root.clone());
        undone.push(Context::wrapper(1, &undone, &producer(1), 5).unwrap());
        let mut writer = ContextWriter::new(true);
        let mut scratch = Vec::new();
        writer.write(&undone, 1, &mut scratch);
        writer.write(&undone, 2, &mut scratch);
        let mut after = Contexts::default();
        after.push(root);
        after.push(Context::wrapper(1, &after, &producer(2), 7).unwrap());
        after.push(Context::wrapper(1, &after, &producer(1), 9).unwrap());
        let mut out = Vec::new();
        var(&mut out, 2);
        writer.write(&after, 2, &mut out);
        writer.write(&after, 3, &mut out);
        let mut decoded = Contexts::default();
        decoded.push(after[0].clone());
        read_contexts(&mut decoded, &mut Bytes(&out)).unwrap();
        assert!(same(&decoded, &after));

        // Damaged compact entries are refused, never read as another context.
        let entry = |body: &[u8]| {
            // Two entries: a root context without attributes, then the damaged one.
            let mut out = vec![2, 0, 0, 0, 0];
            out.extend_from_slice(body);
            out
        };
        let id = [1; 16];
        let mut cut = vec![0, 5, 0];
        cut.extend_from_slice(&id[..15]);
        let mut zero = vec![0, 5, 0];
        zero.extend_from_slice(&id);
        zero.push(0);
        let bodies: [&[u8]; 4] = [
            &[0, 5, 1, 2], // refers to a context that is not `ingest`
            &[0, 5, 2, 2], // refers to itself
            &cut,          // producer cut short
            &zero,         // first sequence 0
        ];
        for body in bodies {
            assert!(decode(&entry(body)).is_err(), "{body:?}");
        }
        // Nor may it take its producer from an `ingest` context whose producer is not lowercase hex.
        let mut upper_contexts = Contexts::default();
        upper_contexts.push(after[0].clone());
        upper_contexts.push(Context::wrapper(1, &upper_contexts, &upper, 4).unwrap());
        let mut out = vec![3];
        upper_contexts[0].write(&mut out);
        upper_contexts[1].write(&mut out);
        out.extend_from_slice(&[1, 5, 2, 2]);
        assert!(decode(&out).is_err());
    }
}
