use crate::{Event, Result, invalid};
use std::collections::HashSet;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Location {
    pub prev_sequence: u64,
    pub prev_timestamp: i64,
    pub sequence: u64,
    pub timestamp: i64,
    pub offset: u32,
    pub context_offset: u32,
    pub context_presence: u32,
    pub trace_offset: u32,
    pub context_ref: u32,
}

#[derive(Default)]
struct ContextLocation {
    offset: u32,
    presence: u32,
    trace: u32,
    reference: u32,
}

const MAX_ATTRIBUTES: usize = 4096;
const OBSERVED: u64 = 1 << 0;
const MONOTONIC: u64 = 1 << 1;
const SCHEMA: u64 = 1 << 2;
const EVENT_ID: u64 = 1 << 3;
const EVENT_NAME: u64 = 1 << 4;
const BODY: u64 = 1 << 5;
const TRACE: u64 = 1 << 6;
const SPAN: u64 = 1 << 7;
const TRACE_FLAGS: u64 = 1 << 8;
const OPERATION: u64 = 1 << 9;
const PARENT_OPERATION: u64 = 1 << 10;
const CORRELATION: u64 = 1 << 11;
const EXCEPTION: u64 = 1 << 12;
const CONTEXT: u64 = 1 << 13;
const FLAGS: u64 = 1 << 14;
const SHAPED: u64 = 1 << 15;
const INHERIT: u64 = 1 << 16;
const CONTEXT_FIELDS: u64 =
    TRACE | SPAN | TRACE_FLAGS | OPERATION | PARENT_OPERATION | CORRELATION | CONTEXT;

pub(crate) struct Bytes<'a>(pub(crate) &'a [u8]);

impl<'a> Bytes<'a> {
    pub(crate) fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .0
            .split_at_checked(length)
            .ok_or_else(|| invalid("truncated payload"))?;
        self.0 = tail;
        Ok(head)
    }

    pub(crate) fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn var(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..=63).step_by(7) {
            let byte = self.byte()?;
            if shift == 63 && byte > 1 {
                return Err(invalid("varint overflows 64 bits"));
            }
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(invalid("invalid varint"))
    }

    pub(crate) fn signed(&mut self) -> Result<i64> {
        let value = self.var()?;
        Ok((value >> 1) as i64 ^ -((value & 1) as i64))
    }

    pub(crate) fn count(&mut self, minimum: usize, max: usize) -> Result<usize> {
        let count = self.var()?;
        if count > max.min(self.0.len() / minimum) as u64 {
            return Err(invalid("count exceeds payload or format limit"));
        }
        Ok(count as usize)
    }

    pub(crate) fn utf8(&mut self) -> Result<&'a [u8]> {
        self.str().map(str::as_bytes)
    }

    pub(crate) fn str(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.unchecked_text()?).map_err(|_| invalid("invalid UTF-8"))
    }

    /// The bytes of a text that was read before as UTF-8.
    pub(crate) fn unchecked_text(&mut self) -> Result<&'a [u8]> {
        let len = self.count(1, usize::MAX)?;
        self.take(len)
    }

    fn text(&mut self, dictionary: Option<usize>) -> Result<()> {
        if let Some(len) = dictionary {
            let reference = self.var()?;
            if reference != 0 {
                return check_ref(reference, len);
            }
        }
        self.utf8()?;
        Ok(())
    }

    pub(crate) fn attrs(&mut self, dictionary: Option<usize>) -> Result<()> {
        for _ in 0..self.count(2, MAX_ATTRIBUTES)? {
            self.text(dictionary)?;
            self.value(dictionary, 0)?;
        }
        Ok(())
    }

    pub(crate) fn value(&mut self, dictionary: Option<usize>, depth: u8) -> Result<u8> {
        let tag = self.byte()?;
        self.value_payload(tag, dictionary, depth)
    }

    pub(crate) fn value_payload(
        &mut self,
        tag: u8,
        dictionary: Option<usize>,
        depth: u8,
    ) -> Result<u8> {
        if depth > 32 {
            return Err(invalid("value nesting too deep"));
        }
        match tag {
            0..=2 => {}
            3 | 4 | 10 | 11 => {
                self.var()?;
            }
            5 => {
                self.take(8)?;
            }
            6 => {
                self.utf8()?;
            }
            7 => {
                let count = self.count(1, usize::MAX)?;
                self.take(count)?;
            }
            8 | 9 => {
                let is_map = tag == 9;
                for _ in 0..self.count(if is_map { 2 } else { 1 }, usize::MAX)? {
                    if is_map {
                        self.text(dictionary)?;
                    }
                    self.value(dictionary, depth + 1)?;
                }
            }
            12 => {
                self.take(16)?;
            }
            13 => {
                let bytes = self.take(16)?;
                let flags = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
                if flags & 0x7f00_ffff != 0 || (flags >> 16) & 255 > 28 {
                    return Err(invalid("invalid decimal"));
                }
            }
            14 => {
                let units = self.count(2, usize::MAX)?;
                self.take(units * 2)?;
            }
            15 => {
                let index = self.var()?;
                if index >= dictionary.unwrap_or(0) as u64 {
                    return Err(invalid("string reference out of range"));
                }
            }
            _ => return Err(invalid("unknown value tag")),
        }
        Ok(match tag {
            2 => 1,
            14 | 15 => 6,
            _ => tag,
        })
    }

    pub(crate) fn exception(&mut self, dictionary: Option<usize>, depth: u8) -> Result<()> {
        if depth > 8 {
            return Err(invalid("exception nesting too deep"));
        }
        self.text(dictionary)?;
        let presence = self.byte()?;
        if presence > 3 {
            return Err(invalid("unknown exception presence bits"));
        }
        for _ in 0..presence.count_ones() {
            if self.value(dictionary, 0)? != 6 {
                return Err(invalid("exception message or stack is not a string"));
            }
        }
        for _ in 0..self.count(2, 64)? {
            self.exception(dictionary, depth + 1)?;
        }
        Ok(())
    }

    pub(crate) fn end(&self) -> Result<()> {
        if !self.0.is_empty() {
            return Err(invalid("trailing bytes in block payload"));
        }
        Ok(())
    }

    pub(crate) fn shaped(
        &mut self,
        kinds: impl ExactSizeIterator<Item = u8>,
        dictionary: Option<usize>,
        mut visit: impl FnMut(u8, &'a [u8]) -> Result<()>,
    ) -> Result<()> {
        let count = kinds.len();
        if !(1..=63).contains(&count) {
            return Err(invalid("shaped attributes without a valid schema"));
        }
        let mismatch = self.var()?;
        if mismatch >> count != 0 {
            return Err(invalid("invalid schema mismatch bitmap"));
        }
        for (i, kind) in kinds.enumerate() {
            let differs = mismatch & (1 << i) != 0;
            let tag = if differs || matches!(kind, 1 | 6) {
                self.byte()?
            } else if kind == 0 {
                return Err(invalid("null cannot be an untagged field"));
            } else {
                kind
            };
            let start = self.0;
            let actual = self.value_payload(tag, dictionary, 0)?;
            if (actual != kind) != differs {
                return Err(invalid("schema field kind mismatch"));
            }
            visit(tag, &start[..start.len() - self.0.len()])?;
        }
        Ok(())
    }
}

fn check_ref(reference: u64, count: usize) -> Result<()> {
    if reference == 0 || reference > count as u64 {
        return Err(invalid("catalog or dictionary reference out of range"));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Catalog {
    schemas: Vec<Vec<u8>>,
    context_depths: Vec<u8>,
}

/// A schema's id, name and optional template, borrowed from the block.
pub(crate) type SchemaHeader<'a> = (u32, &'a [u8], Option<&'a [u8]>);

pub(crate) fn read_schema<'a>(
    bytes: &mut Bytes<'a>,
    mut field: impl FnMut(&'a [u8], u8, u8),
) -> Result<SchemaHeader<'a>> {
    let id = u32::try_from(bytes.var()?).map_err(|_| invalid("invalid schema id"))?;
    let name = bytes.utf8()?;
    u16::try_from(bytes.var()?).map_err(|_| invalid("invalid schema version"))?;
    if bytes.byte()? > 24 {
        return Err(invalid("invalid schema severity"));
    }
    let presence = bytes.byte()?;
    if presence > 3 {
        return Err(invalid("invalid schema presence"));
    }
    let template = if presence & 1 != 0 {
        Some(bytes.utf8()?)
    } else {
        None
    };
    if presence & 2 != 0 {
        bytes.utf8()?;
    }
    for _ in 0..bytes.count(4, MAX_ATTRIBUTES)? {
        let key = bytes.utf8()?;
        let metadata = bytes.take(3)?;
        if !matches!(metadata[0], 0 | 1 | 3..=13) || metadata[1] > 2 || metadata[2] > 1 {
            return Err(invalid("invalid schema field"));
        }
        if metadata[2] == 1 {
            bytes.utf8()?;
        }
        field(key, metadata[0], metadata[1]);
    }
    Ok((id, name, template))
}

impl Catalog {
    pub(crate) fn schemas(&mut self, data: &[u8]) -> Result<()> {
        let mut bytes = Bytes(data);
        for _ in 0..bytes.count(5, usize::MAX)? {
            let mut kinds = Vec::new();
            read_schema(&mut bytes, |_, kind, _| kinds.push(kind))?;
            self.schemas.push(kinds);
        }
        bytes.end()
    }

    pub(crate) fn contexts(&mut self, data: &[u8]) -> Result<()> {
        let mut bytes = Bytes(data);
        for _ in 0..bytes.count(4, usize::MAX)? {
            let parent = bytes.var()?;
            let depth = if parent == 0 {
                1
            } else {
                check_ref(parent, self.context_depths.len())?;
                self.context_depths[parent as usize - 1] + 1
            };
            if depth > 64 {
                return Err(invalid("context nesting too deep"));
            }
            if bytes.0.first() == Some(&5) {
                // A compact context `ingest` (format 0.4): only its depth matters here.
                bytes.byte()?;
                if bytes.var()? == 0 {
                    bytes.take(16)?;
                    bytes.var()?;
                } else {
                    bytes.signed()?;
                }
                self.context_depths.push(depth);
                continue;
            }
            let fields = bytes.take(2)?;
            if fields[0] > 4 || fields[1] > 1 {
                return Err(invalid("invalid context fields"));
            }
            if fields[1] == 1 {
                bytes.utf8()?;
            }
            bytes.attrs(None)?;
            self.context_depths.push(depth);
        }
        bytes.end()
    }

    pub(crate) fn records(
        &self,
        data: &[u8],
        codec: u8,
        count: u32,
        filter: crate::Filter,
        mut emit: impl FnMut(Event),
    ) -> Result<()> {
        locate(
            data,
            codec,
            count,
            (&self.schemas, self.context_depths.len()),
            filter,
            |event, _| emit(event),
        )
    }
}

pub(crate) fn locate(
    data: &[u8],
    codec: u8,
    count: u32,
    catalog: (&[impl AsRef<[u8]>], usize),
    filter: crate::Filter,
    mut emit: impl FnMut(Event, Location),
) -> Result<()> {
    let mut bytes = Bytes(data);
    let dictionary = if codec == 0 {
        None
    } else {
        let len = bytes.count(1, 65535)?;
        let mut names = HashSet::with_capacity(len);
        for _ in 0..len {
            if !names.insert(bytes.utf8()?) {
                return Err(invalid("duplicate dictionary entry"));
            }
        }
        Some(len)
    };

    let mut sequence = 0u64;
    let mut timestamp = 0i64;
    let mut traces = Vec::new();
    let mut context = ContextLocation::default();
    for index in 0..count {
        let offset = (data.len() - bytes.0.len()) as u32;
        let prev_sequence = sequence;
        let prev_timestamp = timestamp;
        let presence = bytes.var()?;
        if presence >= 1 << 17
            || (codec == 0 && presence & SHAPED != 0)
            || (presence & INHERIT != 0
                && (codec != 2 || index == 0 || presence & CONTEXT_FIELDS != 0))
        {
            return Err(invalid("invalid record presence bits"));
        }
        if codec == 0 {
            sequence = bytes.var()?;
            timestamp = bytes.signed()?;
        } else {
            sequence = sequence.wrapping_add_signed(bytes.signed()?);
            timestamp = timestamp.wrapping_add(bytes.signed()?);
        }
        let severity = bytes.byte()?;
        if severity > 24 {
            return Err(invalid("invalid record severity"));
        }
        let new_context = skip_fields(
            &mut bytes,
            codec,
            dictionary,
            presence,
            &mut traces,
            catalog,
            data.len(),
        )?;
        if presence & INHERIT == 0 {
            context = new_context;
        }
        if filter.contains(timestamp, severity) {
            emit(
                Event {
                    sequence,
                    timestamp,
                    severity,
                },
                Location {
                    prev_sequence,
                    prev_timestamp,
                    sequence,
                    timestamp,
                    offset,
                    context_offset: context.offset,
                    context_presence: context.presence,
                    trace_offset: context.trace,
                    context_ref: context.reference,
                },
            );
        }
    }
    bytes.end()
}

fn skip_fields(
    bytes: &mut Bytes<'_>,
    codec: u8,
    dictionary: Option<usize>,
    presence: u64,
    traces: &mut Vec<u32>,
    (schemas, context_count): (&[impl AsRef<[u8]>], usize),
    size: usize,
) -> Result<ContextLocation> {
    for _ in 0..(presence & (OBSERVED | MONOTONIC)).count_ones() {
        bytes.var()?;
    }
    let schema = if presence & SCHEMA != 0 {
        let reference = bytes.var()?;
        check_ref(reference, schemas.len())?;
        schemas[reference as usize - 1].as_ref()
    } else {
        &[]
    };
    if presence & EVENT_ID != 0 && !matches!(bytes.var()?, 1..=0xffff_ffff) {
        return Err(invalid("invalid event id"));
    }
    if presence & EVENT_NAME != 0 {
        bytes.text(dictionary)?;
    }
    if presence & BODY != 0 {
        bytes.value(dictionary, 0)?;
    }
    let mut context = ContextLocation {
        offset: (size - bytes.0.len()) as u32,
        presence: (presence & CONTEXT_FIELDS) as u32,
        ..ContextLocation::default()
    };
    if presence & TRACE != 0 {
        let reference = if codec == 2 { bytes.var()? } else { 0 };
        if reference == 0 {
            context.trace = (size - bytes.0.len()) as u32;
            if bytes.take(16)? == [0; 16] {
                return Err(invalid("zero trace id"));
            }
            if codec == 2 {
                traces.push(context.trace);
            }
        } else {
            check_ref(reference, traces.len())?;
            context.trace = traces[reference as usize - 1];
        }
    }
    if presence & SPAN != 0 && bytes.take(8)? == [0; 8] {
        return Err(invalid("zero span id"));
    }
    if presence & TRACE_FLAGS != 0 {
        bytes.byte()?;
    }
    for _ in 0..(presence & (OPERATION | PARENT_OPERATION | CORRELATION)).count_ones() {
        bytes.text(dictionary)?;
    }
    if presence & EXCEPTION != 0 {
        bytes.exception(dictionary, 0)?;
    }
    if presence & CONTEXT != 0 {
        let reference = bytes.var()?;
        check_ref(reference, context_count)?;
        context.reference = reference as u32;
    }
    if presence & FLAGS != 0 && bytes.byte()? > 7 {
        return Err(invalid("unknown record flags"));
    }
    if presence & SHAPED == 0 {
        bytes.attrs(dictionary)?;
        return Ok(context);
    }
    bytes.shaped(schema.iter().copied(), dictionary, |_, _| Ok(()))?;
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::Bytes;

    #[test]
    fn shaped_attributes_validate_and_expose_the_original_wire_values() {
        let mut bytes = Bytes(&[0b10, 3, 6, 1, b'x']);
        let mut values = Vec::new();
        bytes
            .shaped([3, 4].into_iter(), Some(0), |tag, payload| {
                values.push((tag, payload));
                Ok(())
            })
            .unwrap();
        bytes.end().unwrap();
        assert_eq!(values, [(3, [3].as_slice()), (6, [1, b'x'].as_slice())]);
        assert!(
            Bytes(&[0b10, 3])
                .shaped([3].into_iter(), Some(0), |_, _| Ok(()))
                .is_err()
        );
        assert!(
            Bytes(&[1, 3, 3])
                .shaped([3].into_iter(), Some(0), |_, _| Ok(()))
                .is_err()
        );
    }
}
