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
    /// Footer events and services present in the block (format 0.3 summaries).
    #[cfg(feature = "server-pilot")]
    pub sets: Option<(Members, Members)>,
}

/// The names a footer's index sets refer to.
#[cfg(feature = "server-pilot")]
#[derive(Default)]
pub(crate) struct Names {
    pub events: Vec<(u32, String)>,
    pub services: Vec<String>,
}

/// The indexes a block summary lists, kept in the shape the footer stores them.
#[cfg_attr(not(feature = "server-pilot"), allow(dead_code))]
#[derive(Clone)]
pub(crate) enum Members {
    List(Box<[u32]>),
    Bitmap(Box<[u8]>),
}

#[cfg(feature = "server-pilot")]
impl Members {
    pub(crate) fn contains(&self, index: usize) -> bool {
        match self {
            Self::List(list) => list.binary_search(&(index as u32)).is_ok(),
            Self::Bitmap(bits) => bits[index >> 3] & (1 << (index & 7)) != 0,
        }
    }
}

/// The segment's filter over trace, operation and correlation ids (specs/llog-format-v0.md, 7.2).
#[cfg(feature = "server-pilot")]
pub(crate) struct Bloom {
    bits: Box<[u8]>,
    hashes: u8,
}

#[cfg(feature = "server-pilot")]
impl Bloom {
    pub(crate) fn may_contain(&self, hash: u64) -> bool {
        let size = self.bits.len() as u32 * 8;
        let (first, step) = (hash as u32, (hash >> 32) as u32 | 1);
        (0..u32::from(self.hashes)).all(|i| {
            let bit = first.wrapping_add(i.wrapping_mul(step)) % size;
            self.bits[(bit >> 3) as usize] & (1 << (bit & 7)) != 0
        })
    }
}

/// What the footer states about the whole segment, beyond the block directory.
#[cfg(feature = "server-pilot")]
#[derive(Default)]
pub(crate) struct Totals {
    pub names: std::sync::Arc<Names>,
    /// Records per entry of `names.events`.
    pub events: Vec<u64>,
    pub levels: [u64; 25],
    pub bloom: Option<Bloom>,
    /// The catalog copy: compression, decoded length and stored bytes.
    pub catalog: Option<(u8, usize, Vec<u8>)>,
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
    #[cfg(feature = "server-pilot")]
    pub totals: Totals,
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
        #[cfg(feature = "server-pilot")]
        let (mut names, mut totals) = (Names::default(), Totals::default());
        let events = bytes.count(3, usize::MAX)?;
        for _ in 0..events {
            let id = u32::try_from(bytes.var()?).map_err(|_| invalid("invalid index event id"))?;
            let name = bytes.utf8()?;
            let count = bytes.var()?;
            #[cfg(feature = "server-pilot")]
            {
                names.events.push((id, checked(name)));
                totals.events.push(count);
            }
            let _ = (id, name, count);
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
            #[cfg(feature = "server-pilot")]
            {
                totals.levels[usize::from(severity)] = count;
            }
        }
        let services = bytes.count(1, usize::MAX)?;
        for _ in 0..services {
            let name = bytes.utf8()?;
            #[cfg(feature = "server-pilot")]
            names.services.push(checked(name));
            let _ = name;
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
                #[cfg(feature = "server-pilot")]
                sets: None,
            });
        }
        if position != footer_offset || records != directory_total || records != severity_total {
            return Err(invalid("footer records or frame coverage do not match"));
        }

        let bloom_bits = bytes.var()?;
        if bloom_bits != 0 {
            let hashes = bytes.byte()?;
            if bloom_bits > 64 * 1024 * 1024
                || !bloom_bits.is_multiple_of(8)
                || !(1..=16).contains(&hashes)
            {
                return Err(invalid("invalid footer bloom parameters"));
            }
            let bits = bytes.take(bloom_bits as usize / 8)?;
            #[cfg(feature = "server-pilot")]
            {
                totals.bloom = Some(Bloom {
                    bits: bits.into(),
                    hashes,
                });
            }
            let _ = bits;
        }
        if !bytes.0.is_empty() {
            let length = bytes.count(1, MAX_PAYLOAD)?;
            let section = bytes.take(length)?;
            #[cfg(feature = "server-pilot")]
            if !section.is_empty() {
                let mut section = Bytes(section);
                let compression = section.byte()?;
                let decoded = section.var()?;
                if compression > 1
                    || decoded > MAX_PAYLOAD as u64
                    || (compression == 0 && decoded != section.0.len() as u64)
                    || decoded > section.0.len() as u64 * 1100 + 64
                {
                    return Err(invalid("invalid footer catalog section"));
                }
                totals.catalog = Some((compression, decoded as usize, section.0.to_vec()));
            }
            let _ = section;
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
            #[cfg(feature = "server-pilot")]
            totals: Totals {
                names: std::sync::Arc::new(names),
                ..totals
            },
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
        let sets = (
            read_index_set(&mut bytes, events)?,
            read_index_set(&mut bytes, services)?,
        );
        #[cfg(feature = "server-pilot")]
        {
            entry.sets = Some(sets);
        }
        #[cfg(not(feature = "server-pilot"))]
        let _ = sets;
    }
    if combined != segment_mask {
        return Err(invalid(
            "block severities do not match segment severity counts",
        ));
    }
    bytes.end()
}

#[cfg(feature = "server-pilot")]
fn checked(text: &[u8]) -> String {
    std::str::from_utf8(text).expect("checked UTF-8").into()
}

fn read_index_set(bytes: &mut Bytes<'_>, universe: usize) -> Result<Members> {
    let header = bytes.var()?;
    if header == 1 {
        let bits = bytes.take(universe.div_ceil(8))?;
        if !universe.is_multiple_of(8)
            && bits.last().is_some_and(|last| last >> (universe % 8) != 0)
        {
            return Err(invalid("index set bitmap has padding bits"));
        }
        return Ok(Members::Bitmap(bits.into()));
    }
    let count = header >> 1;
    if header & 1 != 0 || count > universe.min(bytes.0.len()) as u64 {
        return Err(invalid("invalid index set list length"));
    }
    let mut next = 0u64;
    let mut list = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let delta = bytes.var()?;
        if delta >= universe as u64 - next {
            return Err(invalid("index set entry out of range"));
        }
        list.push((next + delta) as u32);
        next += delta + 1;
    }
    Ok(Members::List(list.into()))
}
