//! Staged rewrites of a segment (redaction and erasure): count, stage and publish.
use super::*;
use sha2::{Digest, Sha256};

pub struct Rewrite {
    pub(super) output: u64,
    pub(super) inputs: Vec<Arc<Segment>>,
    pub(super) path: PathBuf,
    /// Seals the output when live data is encrypted: a rewrite moves its records to the active data key.
    pub(super) sealer: Option<Arc<Sealer>>,
}

impl Rewrite {
    pub(super) fn ids(&self) -> Vec<u64> {
        self.inputs.iter().map(|segment| segment.id).collect()
    }
}

pub struct StagedRewrite {
    pub(super) segment: Segment,
    pub(super) records: u64,
    pub(super) input_bytes: u64,
    pub(super) output_bytes: u64,
    pub(super) elapsed: Duration,
}

pub fn count_matches(
    segment: &Segment,
    predicate: &super::super::query::Predicate<'_>,
) -> Result<u64> {
    let mut count = 0;
    visit_blocks(segment, |block| {
        for row in &block.rows {
            count +=
                u64::from(predicate.matches(block, row, &segment.schemas, &segment.contexts)?);
        }
        Ok(())
    })?;
    Ok(count)
}

/// Decides which records a rewrite leaves out (erasure, retention by record class).
pub type DropFilter<'f> = &'f dyn Fn(&wire::Block<'_>, &wire::Row<'_>, &Segment) -> Result<bool>;

pub fn stage_rewrite(
    rewrite: &Rewrite,
    erase: Option<DropFilter<'_>>,
    compression: Compression,
) -> Result<StagedRewrite> {
    let started = std::time::Instant::now();
    let staging = rewrite.path.with_extension("llog.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)?;
    let created = now_nanos();
    let required = rewrite
        .inputs
        .iter()
        .fold(0, |required, input| required | input.required)
        & !ENCRYPTED
        | if rewrite.sealer.is_some() {
            ENCRYPTED
        } else {
            0
        };
    file.write_all(&header(rewrite.output, created, required))?;
    let segment = Segment {
        id: rewrite.output,
        path: rewrite.path.clone(),
        lease: SegmentLease::new(&rewrite.path),
        sealed: false,
        torn: false,
        compacted: false,
        schemas: Schemas::default(),
        contexts: Contexts::default(),
        blocks: Log::default(),
        totals: None,
        footer_crc: 0,
        length: 40,
        created,
        required,
        live: None,
        remote: None,
    };
    let mut output = Output {
        sealer: rewrite.sealer.clone(),
        segment,
        file,
        compression,
        schemas: HashMap::new(),
        contexts: HashMap::new(),
        written: (0, 0),
        raw: Vec::new(),
        rows: 0,
        records: 0,
        keys: HashSet::new(),
        index: sidecar::Builder::default(),
        context_writer: wire::ContextWriter::new(required & COMPACT_INGEST != 0),
    };
    let mut input_bytes = 0;
    let mut expected = Sha256::new();
    for source in &rewrite.inputs {
        match &source.remote {
            // In object storage: each block is checked (CRC, authentication) as it is read below.
            Some(remote) => input_bytes += remote.bytes,
            None => {
                input_bytes += fs::metadata(&source.path)?.len();
                recover_segment(
                    &source.path,
                    false,
                    &mut Scanner::default(),
                    &mut HashMap::new(),
                    None,
                )?;
            }
        }
        let mut moved = Moved::default();
        let mut content = Content::default();
        visit_blocks(source, |block| {
            for row in &block.rows {
                if let Some(filter) = erase
                    && filter(block, row, source)?
                {
                    continue;
                }
                content.add(block, row, source, &mut expected)?;
                output.push(block, row, source, &mut moved)?;
            }
            Ok(())
        })?;
    }
    output.flush()?;
    let Output {
        mut segment,
        mut file,
        records,
        keys,
        index,
        ..
    } = output;
    append_footer(&mut file, &mut segment, &keys, rewrite.sealer.as_deref())?;
    let output_bytes = file.metadata()?.len();
    drop(file);
    fs::rename(staging, &rewrite.path)?;
    sync_dir(rewrite.path.parent().unwrap())?;
    recover_segment(
        &rewrite.path,
        false,
        &mut Scanner::default(),
        &mut HashMap::new(),
        None,
    )?;
    // The inputs are deleted once this is committed, so every record is read back and compared first.
    let mut actual = Sha256::new();
    let mut content = Content::default();
    visit_blocks(&segment, |block| {
        for row in &block.rows {
            content.add(block, row, &segment, &mut actual)?;
        }
        Ok(())
    })?;
    if actual.finalize() != expected.finalize() {
        return Err(invalid("rewritten records differ from their source"));
    }
    if let Err(error) = index.write(&segment, rewrite.sealer.as_deref()) {
        eprintln!("block index of segment {}: {error}", segment.id);
    }
    segment.compacted = true;
    Ok(StagedRewrite {
        segment,
        records,
        input_bytes,
        output_bytes,
        elapsed: started.elapsed(),
    })
}

// Makes the next copy skip one record, to test that the comparison notices.
#[cfg(test)]
thread_local!(pub static LOSE_A_RECORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Records per output block, unless their bytes reach the limit first.
const MERGED_ROWS: u32 = 4096;
const MERGED_BYTES: usize = 4 * 1024 * 1024;

/// References of one source segment in the output.
#[derive(Default)]
struct Moved {
    schemas: HashMap<usize, usize>,
    contexts: HashMap<usize, usize>,
}

/// The segment being written. Records are gathered across the blocks and segments they come from.
struct Output {
    sealer: Option<Arc<Sealer>>,
    segment: Segment,
    file: File,
    compression: Compression,
    schemas: HashMap<Arc<[u8]>, usize>,
    contexts: HashMap<(usize, Vec<u8>), usize>,
    /// Schemas and contexts already in the file.
    written: (usize, usize),
    raw: Vec<u8>,
    rows: u32,
    records: u64,
    keys: HashSet<u64>,
    index: sidecar::Builder,
    context_writer: wire::ContextWriter,
}

impl Output {
    fn push<'a>(
        &mut self,
        block: &wire::Block<'a>,
        row: &wire::Row<'a>,
        source: &Segment,
        moved: &mut Moved,
    ) -> Result<()> {
        #[cfg(test)]
        if LOSE_A_RECORD.take() {
            return Ok(());
        }
        let schema = self.schema(row.schema_reference(), source, moved);
        let context = self.context(row.context, source, moved);
        block.append_raw(row, &source.schemas, schema, context, &mut self.raw)?;
        self.rows += 1;
        if self.rows == MERGED_ROWS || self.raw.len() >= MERGED_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn schema(&mut self, reference: usize, source: &Segment, moved: &mut Moved) -> usize {
        if reference == 0 {
            return 0;
        }
        *moved.schemas.entry(reference).or_insert_with(|| {
            let schema = &source.schemas[reference - 1];
            *self
                .schemas
                .entry(schema.encoded.clone())
                .or_insert_with(|| {
                    self.segment.schemas.push(schema.clone());
                    self.segment.schemas.len()
                })
        })
    }

    /// Only contexts of surviving records are copied, so an erased value does not stay in the catalog.
    fn context(&mut self, reference: usize, source: &Segment, moved: &mut Moved) -> usize {
        if reference == 0 {
            return 0;
        }
        if let Some(&known) = moved.contexts.get(&reference) {
            return known;
        }
        let mut context = source.contexts[reference - 1].clone();
        context.parent = self.context(context.parent, source, moved);
        let key = (context.parent, context.fields.clone());
        let new = *self.contexts.entry(key).or_insert_with(|| {
            self.segment.contexts.push(context);
            self.segment.contexts.len()
        });
        moved.contexts.insert(reference, new);
        new
    }

    fn flush(&mut self) -> Result<()> {
        if self.rows == 0 {
            return Ok(());
        }
        let (schemas, contexts) = self.written;
        self.written = (self.segment.schemas.len(), self.segment.contexts.len());
        let new = self.written.0 - schemas;
        if new != 0 {
            let mut payload = Vec::new();
            write_schemas(&mut payload, self.segment.schemas.iter().skip(schemas));
            self.frame((1, 0, new as u32), &payload)?;
        }
        let new = self.written.1 - contexts;
        if new != 0 {
            let mut payload = Vec::new();
            wire::var(&mut payload, new as u64);
            for reference in contexts + 1..=self.segment.contexts.len() {
                self.context_writer
                    .write(&self.segment.contexts, reference, &mut payload);
            }
            self.frame((2, 0, new as u32), &payload)?;
        }
        let raw = std::mem::take(&mut self.raw);
        let block = wire::Block::read(
            &raw,
            0,
            self.rows,
            &self.segment.schemas,
            self.segment.contexts.len(),
        )?;
        // A fresh Raw block: a source dictionary, which may hold erased text, is never copied.
        let schema_refs: Vec<_> = (0..=self.written.0).collect();
        let context_refs: Vec<_> = (0..=self.written.1).collect();
        let (codec, data) = block.place(
            &block.rows,
            &self.segment.schemas,
            &Placement {
                contexts: &context_refs,
                schemas: &schema_refs,
                observed: None,
                first: None,
            },
        )?;
        let mut entry = self.frame_entry((3, codec, self.rows), &data)?;
        entry.records(
            &block.rows,
            block.rows[0].sequence,
            &self.segment.schemas,
            &self.segment.contexts,
            &[],
        );
        entry.last = block.rows.last().unwrap().sequence;
        self.index.add(
            entry.offset,
            entry.length,
            &block,
            &block.rows,
            &self.segment.schemas,
        )?;
        block.collect_link_keys(&block.rows, &mut self.keys);
        self.push_entry(entry);
        self.records += u64::from(self.rows);
        self.rows = 0;
        self.raw = raw;
        self.raw.clear();
        Ok(())
    }

    fn frame(&mut self, fields: (u8, u8, u32), payload: &[u8]) -> Result<()> {
        let entry = self.frame_entry(fields, payload)?;
        self.push_entry(entry);
        Ok(())
    }

    fn frame_entry(
        &mut self,
        (kind, codec, count): (u8, u8, u32),
        payload: &[u8],
    ) -> Result<Entry> {
        let data = frame_with_level(
            kind,
            codec,
            count,
            payload,
            self.compression,
            self.sealer.as_deref(),
        )?;
        self.file.write_all(&data)?;
        Ok(Entry::new(
            self.segment.length,
            data.len() as u64,
            kind,
            count,
        ))
    }

    fn push_entry(&mut self, entry: Entry) {
        self.segment.length += entry.length;
        self.segment.blocks.push(entry);
    }
}

/// Feeds what a record says to a digest. It goes through the lossless export, which shares no code with the copy that
/// it checks.
#[derive(Default)]
struct Content {
    /// Digest of each context with its ancestors.
    contexts: HashMap<usize, [u8; 32]>,
    bytes: Vec<u8>,
}

impl Content {
    fn add<'a>(
        &mut self,
        block: &wire::Block<'a>,
        row: &wire::Row<'a>,
        segment: &Segment,
        digest: &mut Sha256,
    ) -> Result<()> {
        self.bytes.clear();
        serde_json::to_writer(
            &mut self.bytes,
            &block.lossless(row, 0, 0, &segment.schemas)?,
        )?;
        digest.update((self.bytes.len() as u64).to_le_bytes());
        digest.update(&self.bytes);
        if let Some(index) = row.schema_reference().checked_sub(1) {
            digest.update(&segment.schemas[index].encoded);
        }
        digest.update(self.context(row.context, segment));
        Ok(())
    }

    fn context(&mut self, reference: usize, segment: &Segment) -> [u8; 32] {
        if reference == 0 {
            return [0; 32];
        }
        if let Some(known) = self.contexts.get(&reference) {
            return *known;
        }
        let context = &segment.contexts[reference - 1];
        let parent = self.context(context.parent, segment);
        let mut digest = Sha256::new();
        digest.update(parent);
        digest.update(&context.fields);
        let value: [u8; 32] = digest.finalize().into();
        self.contexts.insert(reference, value);
        value
    }
}

pub fn visit_blocks(
    segment: &Segment,
    mut visit: impl FnMut(&wire::Block<'_>) -> Result<()>,
) -> Result<()> {
    let mut source = super::tier::BlockSource::new(segment);
    let mut scanner = Scanner::default();
    for entry in segment.blocks.iter().filter(|b| b.kind == 3) {
        let mut file = source.block(entry.offset, entry.length)?;
        let frame = Frame::read(&mut file)?;
        if frame.kind != 3
            || 24 + frame.stored as u64 != entry.length
            || frame.records != entry.count
        {
            return Err(invalid("record frame disagrees with the rewrite snapshot"));
        }
        let data = scanner.payload(&mut file, &frame)?;
        let block = wire::Block::read(
            data,
            frame.codec,
            frame.records,
            &segment.schemas,
            segment.contexts.len(),
        )?;
        visit(&block)?;
    }
    Ok(())
}
