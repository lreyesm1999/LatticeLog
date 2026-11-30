//! Writes the Contextual codec (specs/llog-format-v0.md, 6.4) from a decoded Raw block: a block dictionary, sequence and
//! time deltas, a trace table, inherited ids and schema-shaped attributes. The records read back are the same.
use super::wire::{
    Block, CONTEXT, CONTEXT_FIELDS, INHERIT, LINK_FIELDS, Links, OBSERVED, Row, SHAPED, Schemas,
    signed, string, var,
};
use crate::{Result, records::Bytes};
use std::collections::{HashMap, hash_map::Entry};

/// Below this many records the dictionary and the literal markers cost more than they save.
pub const MIN_RECORDS: usize = 8;
const MAX_ENTRIES: usize = 65_535;
const MIN_TEXT: usize = 3;

/// References of the records' new home, and the fields the writer assigns.
pub struct Placement<'a> {
    pub contexts: &'a [usize],
    pub schemas: &'a [usize],
    pub observed: Option<i64>,
    /// Sequence of the first record; `None` keeps every record's own.
    pub first: Option<u64>,
}

/// Word-at-a-time hash for short strings inside one block (never persisted).
#[derive(Default, Clone, Copy)]
struct TextHasher(u64);

impl std::hash::Hasher for TextHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for word in bytes.chunks(8) {
            let mut value = [0; 8];
            value[..word.len()].copy_from_slice(word);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(value))
                .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    fn write_u8(&mut self, _: u8) {}
}

type TextMap<'a, T> = HashMap<&'a str, T, std::hash::BuildHasherDefault<TextHasher>>;

struct Encoder<'a> {
    /// While counting: occurrences and first position. While writing: the dictionary index.
    counts: TextMap<'a, (u32, u32)>,
    dictionary: TextMap<'a, u32>,
    writing: bool,
    out: Vec<u8>,
}

pub fn encode<'a>(
    block: &Block<'a>,
    rows: &[Row<'a>],
    schemas: &Schemas,
    place: &Placement<'_>,
) -> Result<Vec<u8>> {
    let mut encoder = Encoder {
        counts: TextMap::default(),
        dictionary: TextMap::default(),
        writing: false,
        out: Vec::new(),
    };
    for row in rows {
        encoder.texts(block, row)?;
    }
    let mut entries: Vec<_> = encoder
        .counts
        .iter()
        .filter(|(text, (count, _))| *count > 1 && text.len() >= MIN_TEXT)
        .map(|(text, (count, position))| (*text, *count, *position))
        .collect();
    // The most repeated texts get the shortest references.
    entries.sort_unstable_by_key(|&(_, count, position)| (std::cmp::Reverse(count), position));
    entries.truncate(MAX_ENTRIES);
    encoder.out.reserve(rows.len() * 96);
    var(&mut encoder.out, entries.len() as u64);
    for (i, (text, ..)) in entries.iter().enumerate() {
        string(&mut encoder.out, text);
        encoder.dictionary.insert(text, i as u32);
    }
    encoder.counts = TextMap::default();
    encoder.writing = true;

    let mut traces: HashMap<[u8; 16], u64> = HashMap::new();
    let mut previous: (u64, i64, Option<(usize, Option<&Links<'_>>)>) = (0, 0, None);
    for (i, row) in rows.iter().enumerate() {
        let sequence = place.first.map_or(row.sequence, |first| first + i as u64);
        let context = place.contexts[row.context];
        let links = block.links_of(row);
        let inherit = previous.2 == Some((context, links));
        let observed = row.observed_field(place.observed);
        let shaped = encoder.shape(block, row, schemas)?;
        let presence = row.presence() & !(CONTEXT_FIELDS | INHERIT | SHAPED | OBSERVED)
            | if observed.is_some() { OBSERVED } else { 0 }
            | if shaped { SHAPED } else { 0 }
            | if inherit {
                INHERIT
            } else {
                (if context == 0 { 0 } else { CONTEXT })
                    | links.map_or(0, |links| links.presence() & LINK_FIELDS)
            };
        let out = &mut encoder.out;
        var(out, presence);
        signed(out, sequence.wrapping_sub(previous.0) as i64);
        signed(out, row.timestamp.wrapping_sub(previous.1));
        out.push(row.severity);
        if let Some(observed) = observed {
            signed(out, observed);
        }
        if let Some(monotonic) = row.monotonic() {
            signed(out, monotonic);
        }
        if row.schema_reference() != 0 {
            var(out, place.schemas[row.schema_reference()] as u64);
        }
        if let Some(id) = row.own_event_id() {
            var(out, u64::from(id));
        }
        if let Some(name) = row.own_event() {
            encoder.text(name);
        }
        if let Some(body) = row.raw_body() {
            encoder.value(&mut Bytes(body))?;
        }
        if !inherit && let Some(links) = links {
            if let Some(trace) = links.trace {
                let next = traces.len() as u64 + 1;
                match traces.entry(trace) {
                    Entry::Occupied(known) => var(&mut encoder.out, *known.get()),
                    Entry::Vacant(slot) => {
                        slot.insert(next);
                        encoder.out.push(0);
                        encoder.out.extend_from_slice(&trace);
                    }
                }
            }
            if let Some(span) = links.span {
                encoder.out.extend_from_slice(&span.to_le_bytes());
            }
            if let Some(flags) = links.flags {
                encoder.out.push(flags);
            }
            for operation in links.operations.iter().flatten() {
                encoder.text(operation);
            }
        }
        if let Some(exception) = row.raw_exception() {
            encoder.exception(&mut Bytes(exception))?;
        }
        if !inherit && context != 0 {
            var(&mut encoder.out, context as u64);
        }
        if let Some(flags) = row.flags_field() {
            encoder.out.push(flags);
        }
        encoder.attributes(row, schemas, shaped)?;
        previous = (sequence, row.timestamp, Some((context, links)));
    }
    Ok(encoder.out)
}

impl<'a> Encoder<'a> {
    /// Counts every text of a record.
    fn texts(&mut self, block: &Block<'a>, row: &Row<'a>) -> Result<()> {
        if let Some(name) = row.own_event() {
            self.text(name);
        }
        if let Some(body) = row.raw_body() {
            self.value(&mut Bytes(body))?;
        }
        for operation in block
            .links_of(row)
            .iter()
            .flat_map(|links| links.operations.iter().flatten())
        {
            self.text(operation);
        }
        if let Some(exception) = row.raw_exception() {
            self.exception(&mut Bytes(exception))?;
        }
        let mut bytes = Bytes(row.raw_attributes());
        for _ in 0..bytes.count(2, 4096)? {
            self.read_text(&mut bytes)?;
            self.value(&mut bytes)?;
        }
        Ok(())
    }

    fn text(&mut self, text: &'a str) {
        if !self.writing {
            let next = self.counts.len() as u32;
            self.counts.entry(text).or_insert((0, next)).0 += 1;
        } else if let Some(&index) = self.dictionary.get(text) {
            var(&mut self.out, u64::from(index) + 1);
        } else {
            self.out.push(0);
            string(&mut self.out, text);
        }
    }

    fn read_text(&mut self, bytes: &mut Bytes<'a>) -> Result<()> {
        let text = std::str::from_utf8(bytes.utf8()?).expect("checked UTF-8");
        self.text(text);
        Ok(())
    }

    fn value(&mut self, bytes: &mut Bytes<'a>) -> Result<()> {
        let tag = bytes.byte()?;
        self.payload(tag, bytes, true)
    }

    /// A value whose tag was read; `tagged` writes the tag.
    fn payload(&mut self, tag: u8, bytes: &mut Bytes<'a>, tagged: bool) -> Result<()> {
        match tag {
            6 => {
                let text = std::str::from_utf8(bytes.utf8()?).expect("checked UTF-8");
                if !self.writing {
                    self.text(text);
                } else if let Some(&index) = self.dictionary.get(text) {
                    self.out.push(15);
                    var(&mut self.out, u64::from(index));
                } else {
                    self.out.push(6);
                    string(&mut self.out, text);
                }
            }
            8 | 9 => {
                let count = bytes.count(if tag == 9 { 2 } else { 1 }, usize::MAX)?;
                if self.writing {
                    if tagged {
                        self.out.push(tag);
                    }
                    var(&mut self.out, count as u64);
                }
                for _ in 0..count {
                    if tag == 9 {
                        self.read_text(bytes)?;
                    }
                    self.value(bytes)?;
                }
            }
            _ => {
                let start = bytes.0;
                bytes.value_payload(tag, None, 0)?;
                if self.writing {
                    if tagged {
                        self.out.push(tag);
                    }
                    self.out
                        .extend_from_slice(&start[..start.len() - bytes.0.len()]);
                }
            }
        }
        Ok(())
    }

    fn exception(&mut self, bytes: &mut Bytes<'a>) -> Result<()> {
        self.read_text(bytes)?;
        let presence = bytes.byte()?;
        if self.writing {
            self.out.push(presence);
        }
        for _ in 0..presence.count_ones() {
            self.value(bytes)?;
        }
        let inner = bytes.count(2, 64)?;
        if self.writing {
            var(&mut self.out, inner as u64);
        }
        for _ in 0..inner {
            self.exception(bytes)?;
        }
        Ok(())
    }

    /// Whether the record's attributes are exactly its schema's fields, in order.
    fn shape(&self, block: &Block<'a>, row: &Row<'a>, schemas: &Schemas) -> Result<bool> {
        let Some(fields) = row
            .fields(schemas)
            .filter(|fields| (1..=63).contains(&fields.len()))
        else {
            return Ok(false);
        };
        let mut names = fields.iter();
        let mut equal = true;
        block.attributes(row, schemas, |name, _| {
            equal &= names
                .next()
                .is_some_and(|field| field.name() == name && field.kind() != 0);
            Ok(())
        })?;
        Ok(equal && names.next().is_none())
    }

    fn attributes(&mut self, row: &Row<'a>, schemas: &Schemas, shaped: bool) -> Result<()> {
        let mut bytes = Bytes(row.raw_attributes());
        let count = bytes.count(2, 4096)?;
        if !shaped {
            var(&mut self.out, count as u64);
            for _ in 0..count {
                self.read_text(&mut bytes)?;
                self.value(&mut bytes)?;
            }
            return Ok(());
        }
        let fields = row.fields(schemas).expect("shaped records have a schema");
        let kind_of = |tag: u8| match tag {
            2 => 1,
            14 => 6,
            tag => tag,
        };
        let mut scan = Bytes(bytes.0);
        let mut mismatch = 0u64;
        for (i, field) in fields.iter().enumerate() {
            scan.utf8()?;
            let tag = scan.byte()?;
            scan.value_payload(tag, None, 0)?;
            mismatch |= u64::from(kind_of(tag) != field.kind()) << i;
        }
        var(&mut self.out, mismatch);
        for (i, field) in fields.iter().enumerate() {
            bytes.utf8()?;
            let tag = bytes.byte()?;
            let tagged = mismatch & (1 << i) != 0 || matches!(field.kind(), 1 | 6);
            self.payload(tag, &mut bytes, tagged)?;
        }
        Ok(())
    }
}
