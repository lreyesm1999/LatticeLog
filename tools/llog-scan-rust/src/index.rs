use crate::{Filter, MAX_PAYLOAD, Result, invalid, records::Bytes};

pub(crate) struct Entry {
    pub offset: u64,
    pub length: u64,
    pub kind: u8,
    pub records: u32,
    pub min: i64,
    pub max: i64,
    #[cfg(feature = "server-pilot")]
    pub first: u64,
    #[cfg(feature = "server-pilot")]
    pub last: u64,
    pub mask: Option<u32>,
}

impl Entry {
    pub(crate) fn may_match(&self, filter: Filter) -> bool {
        self.kind == 3
            && overlaps(filter, self.min, self.max)
            && self.mask.is_none_or(|mask| has_level(filter, mask))
    }
}

pub(crate) struct Index {
    pub entries: Vec<Entry>,
    records: u64,
    min: i64,
    max: i64,
    mask: u32,
}

impl Index {
    pub(crate) fn may_match(&self, filter: Filter) -> bool {
        self.records != 0 && overlaps(filter, self.min, self.max) && has_level(filter, self.mask)
    }

    pub(crate) fn read(payload: &[u8], footer_offset: u64) -> Result<Self> {
        let mut bytes = Bytes(payload);
        let records = bytes.var()?;
        let min = bytes.signed()?;
        let max = bytes.signed()?;
        bytes.var()?; // first sequence
        bytes.var()?; // last sequence
        if records > i64::MAX as u64 || (records > 0 && min > max) {
            return Err(invalid("invalid segment bounds"));
        }
        let events = bytes.count(3, usize::MAX)?;
        for _ in 0..events {
            if bytes.var()? > u32::MAX as u64 {
                return Err(invalid("invalid index event id"));
            }
            bytes.utf8()?;
            bytes.var()?;
        }
        let mut mask = 0;
        let mut severity_total = 0u64;
        for _ in 0..bytes.count(2, 25)? {
            let severity = bytes.byte()?;
            let count = bytes.var()?;
            if severity > 24 || count == 0 || mask & (1 << severity) != 0 {
                return Err(invalid("invalid segment severity counts"));
            }
            severity_total = severity_total
                .checked_add(count)
                .ok_or_else(|| invalid("severity count overflow"))?;
            mask |= 1 << severity;
        }
        let services = bytes.count(1, usize::MAX)?;
        for _ in 0..services {
            bytes.utf8()?;
        }

        let block_count = bytes.count(8, usize::MAX)?;
        let mut entries = Vec::with_capacity(block_count);
        let mut position = 40u64;
        let mut directory_total = 0;
        for _ in 0..block_count {
            let offset = bytes.var()?;
            let length = bytes.var()?;
            let kind = bytes.byte()?;
            let count = bytes.var()?;
            let block_min = bytes.signed()?;
            let block_max = bytes.signed()?;
            let first = bytes.var()?;
            let last = bytes.var()?;
            if offset != position
                || !(24..=24 + MAX_PAYLOAD as u64).contains(&length)
                || length > footer_offset - position
                || !matches!(kind, 1..=3)
                || count > 1_000_000
                || (kind == 3
                    && (count == 0
                        || block_min > block_max
                        || block_min < min
                        || block_max > max
                        || first > last))
            {
                return Err(invalid("invalid footer block directory"));
            }
            position += length;
            if kind == 3 {
                directory_total += count;
            }
            entries.push(Entry {
                offset,
                length,
                kind,
                records: count as u32,
                min: block_min,
                max: block_max,
                #[cfg(feature = "server-pilot")]
                first,
                #[cfg(feature = "server-pilot")]
                last,
                mask: None,
            });
        }
        if position != footer_offset || records != directory_total || records != severity_total {
            return Err(invalid("footer records or frame coverage do not match"));
        }

        let bloom_bits = bytes.var()?;
        if bloom_bits != 0 {
            if bloom_bits > 64 * 1024 * 1024
                || !bloom_bits.is_multiple_of(8)
                || !(1..=16).contains(&bytes.byte()?)
            {
                return Err(invalid("invalid footer bloom parameters"));
            }
            bytes.take(bloom_bits as usize / 8)?;
        }
        if !bytes.0.is_empty() {
            // Decode the original catalog frames only if the query needs data. The footer copy is optional.
            let length = bytes.count(1, MAX_PAYLOAD)?;
            bytes.take(length)?;
        }
        let mut last_tag = None;
        while !bytes.0.is_empty() {
            let tag = bytes.var()?;
            if last_tag.is_some_and(|last| tag <= last) {
                return Err(invalid("footer extension tags are out of order"));
            }
            last_tag = Some(tag);
            let len = bytes.count(1, MAX_PAYLOAD)?;
            let extension = bytes.take(len)?;
            if tag == 1 {
                read_summaries(&mut entries, extension, events, services, mask)?;
            }
        }
        Ok(Self {
            entries,
            records,
            min,
            max,
            mask,
        })
    }
}

fn overlaps(filter: Filter, min: i64, max: i64) -> bool {
    filter.since.is_none_or(|since| max >= since) && filter.until.is_none_or(|until| min <= until)
}

fn has_level(filter: Filter, mask: u32) -> bool {
    mask.checked_shr(u32::from(filter.min_severity))
        .unwrap_or(0)
        != 0
}

fn read_summaries(
    entries: &mut [Entry],
    data: &[u8],
    events: usize,
    services: usize,
    segment_mask: u32,
) -> Result<()> {
    let mut bytes = Bytes(data);
    if bytes.count(3, usize::MAX)? != entries.iter().filter(|entry| entry.kind == 3).count() {
        return Err(invalid(
            "block summary coverage does not match the directory",
        ));
    }
    let mut combined = 0;
    for entry in entries.iter_mut().filter(|entry| entry.kind == 3) {
        let mask =
            u32::try_from(bytes.var()?).map_err(|_| invalid("invalid block severity mask"))?;
        if mask == 0 || mask & !segment_mask != 0 {
            return Err(invalid("invalid block severity mask"));
        }
        combined |= mask;
        entry.mask = Some(mask);
        skip_index_set(&mut bytes, events)?;
        skip_index_set(&mut bytes, services)?;
    }
    if combined != segment_mask {
        return Err(invalid(
            "block severities do not match segment severity counts",
        ));
    }
    bytes.end()
}

fn skip_index_set(bytes: &mut Bytes<'_>, universe: usize) -> Result<()> {
    let header = bytes.var()?;
    if header == 1 {
        let bits = bytes.take(universe.div_ceil(8))?;
        if !universe.is_multiple_of(8)
            && bits.last().is_some_and(|last| last >> (universe % 8) != 0)
        {
            return Err(invalid("index set bitmap has padding bits"));
        }
        return Ok(());
    }
    let count = header >> 1;
    if header & 1 != 0 || count > universe.min(bytes.0.len()) as u64 {
        return Err(invalid("invalid index set list length"));
    }
    let mut next = 0u64;
    for _ in 0..count {
        let delta = bytes.var()?;
        if delta >= universe as u64 - next {
            return Err(invalid("index set entry out of range"));
        }
        next += delta + 1;
    }
    Ok(())
}
