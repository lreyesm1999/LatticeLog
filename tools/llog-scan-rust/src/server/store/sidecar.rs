//! The optional block index of a sealed segment (`index/seg-<id>.lidx`, specs/block-index-v1.md): per records block,
//! a filter over exact keys (trace, operation and correlation ids, exception types, attribute values), the attribute
//! names the block holds, and the range of its numeric attributes.
//!
//! It only lets a reader skip blocks. A missing, stale or damaged file means nothing is skipped, never a different
//! result, and it can be rebuilt from the segment at any time.
//!
//! The active segment has no file yet: its writer's [`Builder`] is shared with readers through [`Live`] (INDEX-06).
use super::*;
use crate::server::wire::{Block, Row, WireValue};
use std::ops::Range;

const MAGIC: &[u8; 8] = b"LLIX\r\n\x1a\n";
/// What a sealed index file is sealed for (`frames::Sealer::seal_file`).
const INDEX_PURPOSE: &str = "block-index";
const VERSION: u16 = 1;
const HEADER: usize = 52;
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Attributes one block may list; a block with more has no attribute directory.
const MAX_NAMES: usize = 256;
const BITS_PER_KEY: usize = 10;
const HASHES: u8 = 7;
/// A block's filter may take up to this share of the block's stored bytes (and at least `MIN_BUDGET`).
const BUDGET_SHARE: usize = 16;
const MIN_BUDGET: usize = 64;

const INTEGER: u8 = 1;
const FLOAT: u8 = 1 << 1;
const TEXT: u8 = 1 << 2;
const UUID: u8 = 1 << 3;
/// Null and bool: they compare with nothing but their own literal.
const PLAIN: u8 = 1 << 4;
/// Kinds without keys or ranges (decimal, timestamp, bytes, …).
const OTHER: u8 = 1 << 5;
const KEYED: u8 = 1 << 6;
const RANGED: u8 = 1 << 7;

const LINKS: u8 = 1;
const NAMES: u8 = 1 << 1;

/// What a filter key stands for. The numbers are part of the file format.
#[derive(Clone, Copy)]
pub enum Key<'a> {
    Trace(&'a str),
    Operation(&'a str),
    Correlation(&'a str),
    Exception(&'a str),
    Text(&'a str, &'a str),
    Number(&'a str, f64),
    Uuid(&'a str, &'a [u8]),
}

impl Key<'_> {
    pub fn hash(self) -> u64 {
        let mut buffer = Vec::with_capacity(64);
        self.hash_with(&mut buffer)
    }

    fn hash_with(self, buffer: &mut Vec<u8>) -> u64 {
        buffer.clear();
        let mut put = |tag: u8, name: &str, value: &[u8]| {
            buffer.push(tag);
            buffer.extend_from_slice(name.as_bytes());
            buffer.push(0);
            buffer.extend_from_slice(value);
        };
        match self {
            Self::Trace(id) => put(b't', "", id.as_bytes()),
            Self::Operation(id) => put(b'o', "", id.as_bytes()),
            Self::Correlation(id) => put(b'c', "", id.as_bytes()),
            Self::Exception(name) => put(b'e', "", name.as_bytes()),
            Self::Text(name, value) => put(b's', name, value.as_bytes()),
            // -0 and 0 are equal, so they share a key.
            Self::Number(name, value) => put(b'n', name, &(value + 0.0).to_bits().to_le_bytes()),
            Self::Uuid(name, value) => put(b'u', name, value),
        }
        hash(buffer)
    }
}

/// Multiply-and-fold over 8-byte little-endian words (the last one zero padded), then the splitmix64 finisher.
fn hash(bytes: &[u8]) -> u64 {
    let mut state = 0x9e37_79b9_7f4a_7c15 ^ bytes.len() as u64;
    for word in bytes.chunks(8) {
        let mut value = [0; 8];
        value[..word.len()].copy_from_slice(word);
        state = (state ^ u64::from_le_bytes(value)).wrapping_mul(0xd6e8_feb8_6659_fd93);
        state ^= state >> 32;
    }
    state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    state ^ (state >> 31)
}

fn bit(hash: u64, i: u32, bits: u32) -> u32 {
    let (first, step) = (hash as u32, (hash >> 32) as u32 | 1);
    first.wrapping_add(i.wrapping_mul(step)) % bits
}

/// How many keys the filter of a block of `stored` bytes may hold.
fn key_budget(stored: u64) -> usize {
    (stored as usize / BUDGET_SHARE).max(MIN_BUDGET) * 8 / BITS_PER_KEY
}

struct Attribute<'a> {
    name: &'a str,
    /// The value added last: records in a row often repeat it, and adding it again changes nothing.
    last: Option<(u8, &'a [u8])>,
    kinds: u8,
    /// The first `budget + 1` keys: with that many the attribute is not keyed, however many more it has.
    keys: KeySet,
    /// Bounds as f64. Rounding keeps order, so comparing a rounded bound with a rounded literal, bounds included, never
    /// rules out a value that the exact comparison accepts.
    min: f64,
    max: f64,
}

/// The keys are already uniform hashes.
#[derive(Default)]
struct Identity(u64);

impl std::hash::Hasher for Identity {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 keys")
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

type KeySet = HashSet<u64, std::hash::BuildHasherDefault<Identity>>;

/// Collects the index of a segment while its blocks are written or read.
#[derive(Default)]
pub struct Builder {
    names: Vec<String>,
    references: HashMap<String, usize>,
    blocks: Vec<u8>,
    count: u64,
    last_offset: u64,
    /// Counts the rewinds: an index read from this builder before a rewind may describe blocks that were never
    /// written.
    generation: u64,
}

/// Where a [`Builder`] stood before a write, to go back to if the write fails.
#[derive(Clone, Copy)]
pub struct Mark {
    names: usize,
    blocks: usize,
    count: u64,
    last_offset: u64,
}

impl Builder {
    pub fn mark(&self) -> Mark {
        Mark {
            names: self.names.len(),
            blocks: self.blocks.len(),
            count: self.count,
            last_offset: self.last_offset,
        }
    }

    /// Forgets the blocks added since `mark`.
    pub fn rewind(&mut self, mark: Mark) {
        self.names.truncate(mark.names);
        self.references
            .retain(|_, reference| *reference < mark.names);
        self.blocks.truncate(mark.blocks);
        self.count = mark.count;
        self.last_offset = mark.last_offset;
        self.generation += 1;
    }

    pub fn add(
        &mut self,
        offset: u64,
        stored: u64,
        block: &Block<'_>,
        rows: &[Row<'_>],
        schemas: &Schemas,
    ) -> Result<()> {
        let budget = key_budget(stored);
        let mut links = KeySet::default();
        let mut attributes: Vec<Attribute<'_>> = Vec::new();
        let mut complete = true;
        let mut buffer = Vec::with_capacity(128);
        let mut previous = None;
        for row in rows {
            if previous != Some(row.link_reference()) {
                previous = Some(row.link_reference());
                if let Some(trace) = block.trace_id(row) {
                    links.insert(Key::Trace(&hex(&trace)).hash_with(&mut buffer));
                }
                if let Some(id) = block.operation(row, 0) {
                    links.insert(Key::Operation(id).hash_with(&mut buffer));
                }
                if let Some(id) = block.operation(row, 2) {
                    links.insert(Key::Correlation(id).hash_with(&mut buffer));
                }
            }
            if let Some(name) = block.exception_type(row)? {
                links.insert(Key::Exception(name).hash_with(&mut buffer));
            }
            if !complete {
                continue;
            }
            let mut position = 0;
            block.attributes(row, schemas, |name, value| {
                // Records of one block usually repeat their attributes in the same order.
                let found = if attributes
                    .get(position)
                    .is_some_and(|attribute| attribute.name == name)
                {
                    Some(position)
                } else {
                    attributes
                        .iter()
                        .position(|attribute| attribute.name == name)
                };
                let index = match found {
                    Some(index) => index,
                    None if attributes.len() == MAX_NAMES => {
                        complete = false;
                        return Ok(());
                    }
                    None => {
                        attributes.push(Attribute {
                            name,
                            last: None,
                            kinds: 0,
                            keys: KeySet::default(),
                            min: f64::INFINITY,
                            max: f64::NEG_INFINITY,
                        });
                        attributes.len() - 1
                    }
                };
                position = index + 1;
                attributes[index].add(value, budget, &mut buffer)
            })?;
        }
        self.encode(offset, budget, links, complete.then_some(attributes));
        Ok(())
    }

    fn encode(
        &mut self,
        offset: u64,
        budget: usize,
        mut keys: KeySet,
        attributes: Option<Vec<Attribute<'_>>>,
    ) {
        let mut flags = 0;
        if keys.len() <= budget {
            flags |= LINKS;
        } else {
            keys.clear();
        }
        let mut attributes = attributes.map(|mut attributes| {
            // The filter has a fixed budget: the attributes with the fewest distinct values are cheapest, so the
            // ones that do not fit are the most expensive ones.
            let mut order: Vec<_> = (0..attributes.len()).collect();
            order.sort_by_key(|&i| (attributes[i].keys.len(), i));
            for i in order {
                let attribute = &mut attributes[i];
                if attribute.kinds & (INTEGER | TEXT | UUID) != 0
                    && keys.len() + attribute.keys.len() <= budget
                {
                    attribute.kinds |= KEYED;
                    keys.extend(attribute.keys.drain());
                }
                let numeric = attribute.kinds & (INTEGER | FLOAT) != 0;
                if numeric && attribute.kinds & (TEXT | UUID | OTHER) == 0 {
                    attribute.kinds |= RANGED;
                }
            }
            flags |= NAMES;
            attributes
        });
        if let Some(attributes) = &mut attributes {
            attributes.sort_by(|a, b| a.name.cmp(b.name));
        }
        let out = &mut self.blocks;
        wire::var(out, offset - self.last_offset);
        self.last_offset = offset;
        self.count += 1;
        out.push(flags);
        let size = (keys.len() * BITS_PER_KEY).div_ceil(8);
        wire::var(out, size as u64);
        let start = out.len();
        out.resize(start + size, 0);
        for key in keys {
            for i in 0..u32::from(HASHES) {
                let bit = bit(key, i, size as u32 * 8);
                out[start + (bit >> 3) as usize] |= 1 << (bit & 7);
            }
        }
        if let Some(attributes) = attributes {
            wire::var(out, attributes.len() as u64);
            for attribute in attributes {
                let next = self.names.len();
                let reference = match self.references.get(attribute.name) {
                    Some(&reference) => reference,
                    None => {
                        self.references.insert(attribute.name.to_owned(), next);
                        self.names.push(attribute.name.to_owned());
                        next
                    }
                };
                wire::var(out, reference as u64);
                out.push(attribute.kinds);
                if attribute.kinds & RANGED != 0 {
                    out.extend(attribute.min.to_le_bytes());
                    out.extend(attribute.max.to_le_bytes());
                }
            }
        }
    }

    fn finish(&self, segment: &Segment) -> Vec<u8> {
        let mut body = Vec::with_capacity(self.blocks.len() + 1024);
        wire::var(&mut body, self.names.len() as u64);
        for name in &self.names {
            wire::string(&mut body, name);
        }
        wire::var(&mut body, self.count);
        body.extend_from_slice(&self.blocks);
        wrap(segment, body)
    }

    /// Writes the index of a sealed segment, sealed with the segment's data key when its frames are encrypted (the
    /// index holds attribute names and value filters). It is not synchronized: a torn file fails its checksum and is
    /// ignored.
    pub fn write(&self, segment: &Segment, sealer: Option<&Sealer>) -> Result<()> {
        let file = match sealer {
            Some(sealer) => sealer.seal_file(INDEX_PURPOSE, &self.finish(segment))?,
            None => self.finish(segment),
        };
        if file.len() as u64 > MAX_FILE {
            return Ok(());
        }
        let path = index_path(&segment.path)?;
        fs::create_dir_all(path.parent().unwrap())?;
        let staging = path.with_extension("lidx.tmp");
        fs::write(&staging, file)?;
        fs::rename(staging, path)
    }
}

/// The index of the active segment, shared by its writer and the readers of its snapshots.
///
/// Readers only probe blocks of their own snapshot, which the writer added before publishing it. Blocks added later
/// are simply not asked about; blocks undone by a rewind were never published, and the generation keeps them out of
/// the readers' copy.
pub struct Live {
    builder: Mutex<Builder>,
    cache: Mutex<Option<Cached>>,
}

struct Cached {
    generation: u64,
    /// Bytes of the builder's blocks already parsed into `index`.
    parsed: usize,
    index: Arc<BlockIndex>,
}

impl Live {
    pub fn new(builder: Builder) -> Arc<Self> {
        Arc::new(Self {
            builder: Mutex::new(builder),
            cache: Mutex::new(None),
        })
    }

    pub fn builder(&self) -> std::sync::MutexGuard<'_, Builder> {
        self.builder.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The index of every block added so far. Only the blocks added since the last call are parsed, unless a rewind
    /// happened or a reader still holds the previous copy (then the copy is cloned first).
    pub fn snapshot(&self) -> Option<Arc<BlockIndex>> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let (generation, names, blocks, total) = {
            let builder = self.builder();
            let current = cache
                .as_ref()
                .filter(|cached| cached.generation == builder.generation);
            if let Some(cached) = current
                && cached.parsed == builder.blocks.len()
            {
                return Some(cached.index.clone());
            }
            let (known, parsed) =
                current.map_or((0, 0), |cached| (cached.index.names.len(), cached.parsed));
            (
                builder.generation,
                builder.names[known..].to_vec(),
                builder.blocks[parsed..].to_vec(),
                builder.blocks.len(),
            )
        };
        let mut index = match cache.take() {
            Some(cached) if cached.generation == generation => {
                Arc::try_unwrap(cached.index).unwrap_or_else(|shared| (*shared).clone())
            }
            _ => BlockIndex::empty(),
        };
        if index.extend(&names, &blocks).is_err() {
            // The builder wrote it: this is a bug, and the reader goes without an index rather than without results.
            return None;
        }
        let index = Arc::new(index);
        *cache = Some(Cached {
            generation,
            parsed: total,
            index: index.clone(),
        });
        Some(index)
    }
}

impl<'a> Attribute<'a> {
    fn add(&mut self, value: WireValue<'a>, budget: usize, buffer: &mut Vec<u8>) -> Result<()> {
        if self.last == Some((value.tag, value.payload)) {
            return Ok(());
        }
        self.last = Some((value.tag, value.payload));
        let room = self.keys.len() <= budget;
        let mut number = |number: f64, kinds: &mut u8| {
            if number.is_nan() {
                *kinds |= OTHER;
            } else {
                self.min = self.min.min(number);
                self.max = self.max.max(number);
            }
        };
        match value.tag {
            0..=2 => self.kinds |= PLAIN,
            3 | 4 => {
                self.kinds |= INTEGER;
                let mut bytes = Bytes(value.payload);
                let float = if value.tag == 3 {
                    bytes.signed()? as f64
                } else {
                    bytes.var()? as f64
                };
                number(float, &mut self.kinds);
                if room {
                    self.keys
                        .insert(Key::Number(self.name, float).hash_with(buffer));
                }
            }
            5 => {
                self.kinds |= FLOAT;
                let float = f64::from_le_bytes(
                    value
                        .payload
                        .try_into()
                        .map_err(|_| invalid("invalid float"))?,
                );
                number(float, &mut self.kinds);
            }
            6 | 15 => {
                self.kinds |= TEXT;
                let text = value.plain_text()?;
                if room {
                    self.keys
                        .insert(Key::Text(self.name, text).hash_with(buffer));
                }
            }
            12 => {
                self.kinds |= UUID;
                if room {
                    self.keys
                        .insert(Key::Uuid(self.name, value.payload).hash_with(buffer));
                }
            }
            _ => self.kinds |= OTHER,
        }
        Ok(())
    }
}

pub fn index_path(segment: &Path) -> Result<PathBuf> {
    let store = segment.parent().and_then(Path::parent);
    let name = segment.file_stem();
    store
        .zip(name)
        .map(|(store, name)| store.join("index").join(name).with_extension("lidx"))
        .ok_or_else(|| invalid("segment path has no store"))
}

pub fn remove(segment: &Path) {
    if let Ok(path) = index_path(segment) {
        let _ = fs::remove_file(path);
    }
}

/// Deletes the index files of segments that no longer exist, and unfinished ones.
pub(super) fn remove_orphans(store: &Path, live: &HashSet<u64>) {
    for item in fs::read_dir(store.join("index")).into_iter().flatten() {
        let Ok(path) = item.map(|item| item.path()) else {
            continue;
        };
        let extension = path.extension().and_then(|text| text.to_str());
        let id = path
            .file_stem()
            .and_then(|text| text.to_str())
            .and_then(|text| text.strip_prefix("seg-"))
            .and_then(|text| text.strip_suffix(".lidx").unwrap_or(text).parse().ok());
        if extension == Some("tmp")
            || extension == Some("lidx") && id.is_some_and(|id| !live.contains(&id))
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// A query literal, by how it compares with stored values.
#[derive(Clone, Copy)]
pub enum Literal<'a> {
    /// A number and the text it was written as (which is what it is compared with against strings).
    Number(f64, &'a str),
    Text(&'a str),
    Bool,
    Null,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
}

/// A loaded index file, or the index of the active segment.
#[derive(Clone)]
pub struct BlockIndex {
    body: Vec<u8>,
    hashes: u32,
    names: HashMap<String, u32>,
    blocks: Vec<BlockInfo>,
    /// All blocks' attributes; each block lists a range of them.
    attributes: Vec<AttributeInfo>,
    pub bytes: u64,
}

#[derive(Clone)]
struct BlockInfo {
    offset: u64,
    flags: u8,
    filter: Range<usize>,
    attributes: Range<usize>,
}

#[derive(Clone)]
struct AttributeInfo {
    name: u32,
    kinds: u8,
    min: f64,
    max: f64,
}

impl BlockIndex {
    /// `None` when the file does not exist or does not describe this segment exactly.
    pub fn load(segment: &Segment) -> Option<Self> {
        let file = File::open(index_path(&segment.path).ok()?).ok()?;
        let length = file.metadata().ok()?.len();
        if length > MAX_FILE {
            return None;
        }
        let mut data = Vec::with_capacity(length as usize);
        file.take(MAX_FILE).read_to_end(&mut data).ok()?;
        let data = opened(data).ok()?;
        Self::parse(data, segment).ok()
    }

    fn parse(data: Vec<u8>, segment: &Segment) -> Result<Self> {
        let stale = || invalid("block index does not describe this segment");
        if data.len() < HEADER
            || &data[..8] != MAGIC
            || !valid_crc(&data[..HEADER], HEADER - 4)
            || data[8..10] != VERSION.to_le_bytes()
            || !(1..=16).contains(&data[10])
            || data[12..20] != segment.id.to_le_bytes()
            || data[20..28] != segment.length.to_le_bytes()
            || data[28..36] != segment.created.to_le_bytes()
            || data[36..40] != segment.footer_crc.to_le_bytes()
            || crate::le32(&data[40..44]) as usize != data.len() - HEADER
            || crate::le32(&data[44..48]) != crc32fast::hash(&data[HEADER..])
        {
            return Err(stale());
        }
        let hashes = u32::from(data[10]);
        let bytes = data.len() as u64;
        let mut body = data;
        body.drain(..HEADER);
        let mut input = Bytes(&body);
        let mut names = HashMap::new();
        for i in 0..input.count(1, usize::MAX)? {
            let name = std::str::from_utf8(input.utf8()?).expect("checked UTF-8");
            if names.insert(name.to_owned(), i as u32).is_some() {
                return Err(stale());
            }
        }
        let records: Vec<_> = segment.blocks.iter().filter(|b| b.kind == 3).collect();
        if input.count(3, usize::MAX)? != records.len() {
            return Err(stale());
        }
        let mut blocks = Vec::with_capacity(records.len());
        let mut attributes = Vec::new();
        let mut offset = 0u64;
        for entry in records {
            let block = read_block(&mut input, body.len(), offset, names.len(), &mut attributes)?;
            if block.offset != entry.offset {
                return Err(stale());
            }
            offset = block.offset;
            blocks.push(block);
        }
        input.end()?;
        Ok(Self {
            body,
            hashes,
            names,
            blocks,
            attributes,
            bytes,
        })
    }

    fn empty() -> Self {
        Self {
            body: Vec::new(),
            hashes: u32::from(HASHES),
            names: HashMap::new(),
            blocks: Vec::new(),
            attributes: Vec::new(),
            bytes: 0,
        }
    }

    /// Adds the names and blocks a [`Builder`] wrote after the ones already here.
    fn extend(&mut self, names: &[String], blocks: &[u8]) -> Result<()> {
        for name in names {
            let next = self.names.len() as u32;
            self.names.insert(name.clone(), next);
        }
        let start = self.body.len();
        self.body.extend_from_slice(blocks);
        let mut input = Bytes(&self.body[start..]);
        let mut offset = self.blocks.last().map_or(0, |block| block.offset);
        while !input.0.is_empty() {
            let block = read_block(
                &mut input,
                self.body.len(),
                offset,
                self.names.len(),
                &mut self.attributes,
            )?;
            offset = block.offset;
            self.blocks.push(block);
        }
        Ok(())
    }

    pub fn block(&self, entry: &Entry) -> Option<Probe<'_>> {
        let at = self
            .blocks
            .binary_search_by_key(&entry.offset, |block| block.offset)
            .ok()?;
        Some(Probe {
            index: self,
            block: &self.blocks[at],
        })
    }
}

/// Reads one block's entry; `previous` is the offset of the block before it. `body` is the length of the buffer that
/// `input` ends.
fn read_block(
    input: &mut Bytes<'_>,
    body: usize,
    previous: u64,
    names: usize,
    attributes: &mut Vec<AttributeInfo>,
) -> Result<BlockInfo> {
    let stale = || invalid("block index does not describe this segment");
    let offset = previous.checked_add(input.var()?).ok_or_else(stale)?;
    let flags = input.byte()?;
    let size = input.count(1, MAX_FILE as usize)?;
    if flags & !(LINKS | NAMES) != 0 {
        return Err(stale());
    }
    let start = body - input.0.len();
    input.take(size)?;
    let first = attributes.len();
    if flags & NAMES != 0 {
        for _ in 0..input.count(2, MAX_NAMES)? {
            let name = input.var()?;
            let kinds = input.byte()?;
            if name >= names as u64 {
                return Err(stale());
            }
            let mut bound = || -> Result<f64> {
                let bytes = input.take(8)?;
                Ok(f64::from_le_bytes(bytes.try_into().expect("8 bytes")))
            };
            let (min, max) = if kinds & RANGED != 0 {
                (bound()?, bound()?)
            } else {
                (f64::NEG_INFINITY, f64::INFINITY)
            };
            attributes.push(AttributeInfo {
                name: name as u32,
                kinds,
                min,
                max,
            });
        }
    }
    Ok(BlockInfo {
        offset,
        flags,
        filter: start..start + size,
        attributes: first..attributes.len(),
    })
}

/// One block of the index. Every answer is conservative: `true` when the block cannot be ruled out.
pub struct Probe<'a> {
    index: &'a BlockIndex,
    block: &'a BlockInfo,
}

impl Probe<'_> {
    fn filter(&self, key: Key<'_>) -> bool {
        let bits = &self.index.body[self.block.filter.clone()];
        let key = key.hash();
        // An empty filter holds no keys.
        !bits.is_empty()
            && (0..self.index.hashes).all(|i| {
                let bit = bit(key, i, bits.len() as u32 * 8);
                bits[(bit >> 3) as usize] & (1 << (bit & 7)) != 0
            })
    }

    /// Trace, operation and correlation ids and exception types.
    pub fn link(&self, key: Key<'_>) -> bool {
        self.block.flags & LINKS == 0 || self.filter(key)
    }

    /// `Ok(None)`: the block holds no such attribute. `Err`: the block does not say.
    fn attribute(&self, name: &str) -> std::result::Result<Option<&AttributeInfo>, ()> {
        if self.block.flags & NAMES == 0 {
            return Err(());
        }
        Ok(self.index.names.get(name).and_then(|&name| {
            self.index.attributes[self.block.attributes.clone()]
                .iter()
                .find(|attribute| attribute.name == name)
        }))
    }

    pub fn has_attribute(&self, name: &str) -> bool {
        !matches!(self.attribute(name), Ok(None))
    }

    /// Some record may hold a value of the attribute equal to the literal.
    pub fn equals(&self, name: &str, literal: Literal<'_>) -> bool {
        let attribute = match self.attribute(name) {
            Ok(Some(attribute)) => attribute,
            Ok(None) => return false,
            Err(()) => return true,
        };
        let kinds = attribute.kinds;
        let keyed = kinds & KEYED != 0;
        if kinds & OTHER != 0 {
            return true;
        }
        let text = |value: &str| {
            (kinds & TEXT != 0 && (!keyed || self.filter(Key::Text(name, value))))
                || (kinds & UUID != 0
                    && crate::server::query::uuid(value)
                        .is_some_and(|id| !keyed || self.filter(Key::Uuid(name, &id))))
        };
        match literal {
            Literal::Null | Literal::Bool => kinds & PLAIN != 0,
            Literal::Text(value) => text(value),
            Literal::Number(value, written) => {
                let inside = (attribute.min..=attribute.max).contains(&value);
                let number = inside
                    && (kinds & FLOAT != 0
                        || kinds & INTEGER != 0
                            && (!keyed || self.filter(Key::Number(name, value))));
                number || text(written)
            }
        }
    }

    /// Some record may hold a value below or above the number (bounds included).
    pub fn reaches(&self, name: &str, side: Side, value: f64) -> bool {
        match self.attribute(name) {
            Ok(None) => false,
            Ok(Some(attribute)) if attribute.kinds & RANGED != 0 => match side {
                Side::Below => attribute.min <= value,
                Side::Above => attribute.max >= value,
            },
            _ => true,
        }
    }
}

/// Builds the index of a sealed segment from its records.
pub fn build(segment: &Segment) -> Result<Builder> {
    let mut builder = Builder::default();
    let mut entries = segment.blocks.iter().filter(|entry| entry.kind == 3);
    visit_blocks(segment, |block| {
        let entry = entries.next().expect("one entry per visited block");
        builder.add(
            entry.offset,
            entry.length,
            block,
            &block.rows,
            &segment.schemas,
        )
    })?;
    Ok(builder)
}

/// Builds missing or unusable index files (all of them with `rebuild`). Never touches the segments.
pub fn build_missing(snapshot: &Snapshot, rebuild: bool) -> Result<Value> {
    let (mut built, mut kept, mut skipped, mut bytes) = (0, 0, 0, 0);
    for segment in &snapshot.segments {
        if !segment.sealed {
            skipped += 1;
            continue;
        }
        match BlockIndex::load(segment) {
            Some(index) if !rebuild => {
                kept += 1;
                bytes += index.bytes;
            }
            _ => {
                let sealer = crate::server::frames::sealer_for_segment(&segment.path)?;
                build(segment)?.write(segment, sealer.as_ref())?;
                built += 1;
                bytes += fs::metadata(index_path(&segment.path)?).map_or(0, |data| data.len());
            }
        }
    }
    Ok(
        json!({"format": "latticelog.index.v1", "segments_built": built, "segments_kept": kept,
        "segments_skipped_unsealed": skipped, "index_bytes": bytes}),
    )
}

/// Compares every index file with the one its segment produces now.
pub fn check(snapshot: &Snapshot) -> Result<Value> {
    let (mut valid, mut missing, mut different) = (0, Vec::new(), Vec::new());
    for segment in snapshot.segments.iter().filter(|segment| segment.sealed) {
        match fs::read(index_path(&segment.path)?) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing.push(segment.id),
            Err(error) => return Err(error),
            Ok(stored) => {
                if opened(stored).ok() == Some(build(segment)?.finish(segment)) {
                    valid += 1
                } else {
                    different.push(segment.id)
                }
            }
        }
    }
    Ok(
        json!({"format": "latticelog.index.v1", "valid": valid, "missing": missing, "different": different}),
    )
}

/// The content of an index file, opened when it is sealed.
fn opened(data: Vec<u8>) -> Result<Vec<u8>> {
    if crate::server::frames::is_sealed_file(&data) {
        crate::server::frames::open_file(INDEX_PURPOSE, &data)
    } else {
        Ok(data)
    }
}

/// A block index file: the header that ties `body` to `segment`, then `body`.
pub(super) fn wrap(segment: &Segment, body: Vec<u8>) -> Vec<u8> {
    let mut file = Vec::with_capacity(HEADER + body.len());
    file.extend_from_slice(MAGIC);
    file.extend(VERSION.to_le_bytes());
    file.extend([HASHES, 0]);
    file.extend(segment.id.to_le_bytes());
    file.extend(segment.length.to_le_bytes());
    file.extend(segment.created.to_le_bytes());
    file.extend(segment.footer_crc.to_le_bytes());
    file.extend((body.len() as u32).to_le_bytes());
    file.extend(crc32fast::hash(&body).to_le_bytes());
    let crc = crc32fast::hash(&file);
    file.extend(crc.to_le_bytes());
    file.extend(body);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traces(names: &[&str]) -> KeySet {
        names.iter().map(|name| Key::Trace(name).hash()).collect()
    }

    fn holds(index: &BlockIndex, offset: u64, trace: &str) -> bool {
        index
            .block(&Entry::new(offset, 4096, 3, 1))
            .expect("block in the index")
            .link(Key::Trace(trace))
    }

    /// INDEX-06: readers of the active segment see every block added so far, parsed once, and never a block that a
    /// failed append added and then undid, even when a new block took its offset.
    #[test]
    fn the_live_index_follows_its_builder_through_rewinds() {
        let live = Live::new(Builder::default());
        live.builder()
            .encode(40, key_budget(4096), traces(&["a"]), None);
        let first = live.snapshot().unwrap();
        assert!(holds(&first, 40, "a"));
        assert!(Arc::ptr_eq(&first, &live.snapshot().unwrap()));

        // A reader keeps the first copy: the next one is extended from a clone.
        live.builder()
            .encode(100, key_budget(4096), traces(&["b"]), None);
        let second = live.snapshot().unwrap();
        assert!(first.block(&Entry::new(100, 4096, 3, 1)).is_none());
        assert!(holds(&second, 40, "a") && holds(&second, 100, "b"));
        drop((first, second));

        // An append adds its block, a reader looks, and the write fails: the block is undone and another one takes its
        // offset.
        let mark = live.builder().mark();
        live.builder()
            .encode(200, key_budget(4096), traces(&["undone"]), None);
        assert!(holds(&live.snapshot().unwrap(), 200, "undone"));
        live.builder().rewind(mark);
        live.builder()
            .encode(200, key_budget(4096), traces(&["written"]), None);
        let index = live.snapshot().unwrap();
        assert!(holds(&index, 200, "written"));
        assert!(!holds(&index, 200, "undone"));
        assert!(holds(&index, 40, "a") && holds(&index, 100, "b"));
        assert_eq!(index.blocks.len(), 3);
    }

    /// Collecting stops once an attribute cannot be keyed, and only then: one with exactly as many values as the
    /// filter holds is keyed whole, and one more value leaves it out, with its range complete.
    #[test]
    fn an_attribute_is_keyed_up_to_the_budget_of_its_block() {
        let budget = key_budget(4096);
        for distinct in [budget, budget + 1, budget + 500] {
            let mut lines = String::from(
                "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
            );
            for i in 0..distinct {
                // Every value twice, once in a row and once after all the others.
                for (at, value) in [(0, i), (1, i), (2, distinct - 1 - i)] {
                    lines += &format!(
                        "{{\"type\":\"record\",\"seq\":\"{}\",\"time\":\"2026-01-01T00:00:00Z\",\
                         \"severity_number\":9,\"attributes\":[[\"order\",{value}]]}}\n",
                        i * 3 + at + 1
                    );
                }
            }
            let count = distinct as u32 * 3;
            let id = "07".repeat(16);
            let data = crate::server::exchange::normalize(lines.as_bytes(), &id, 1, count).unwrap();
            let decoded = crate::server::wire::decode_block(&data, count).unwrap();
            let live = Live::new(Builder::default());
            let rows = &decoded.block.rows;
            live.builder()
                .add(40, 4096, &decoded.block, rows, &decoded.schemas)
                .unwrap();
            let index = live.snapshot().unwrap();
            let probe = index.block(&Entry::new(40, 4096, 3, count)).unwrap();
            let equals = |value: f64| probe.equals("order", Literal::Number(value, "-"));
            assert!((0..distinct).all(|i| equals(i as f64)));
            // Inside the range, only an attribute without keys accepts a value that no record has.
            assert_eq!(equals(0.5), distinct > budget);
            assert!(!equals(distinct as f64));
            assert!(probe.reaches("order", Side::Above, distinct as f64 - 1.5));
        }
    }
}
