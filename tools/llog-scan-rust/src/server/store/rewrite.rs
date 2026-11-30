//! Staged rewrites of a segment (redaction and erasure): count, stage and publish.
use super::*;

pub struct Rewrite {
    pub(super) output: u64,
    pub(super) inputs: Vec<Arc<Segment>>,
    pub(super) path: PathBuf,
    pub(super) store_id: String,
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

pub fn stage_rewrite(
    rewrite: &Rewrite,
    erase: Option<&super::super::query::Predicate<'_>>,
    compression: Compression,
) -> Result<StagedRewrite> {
    let started = std::time::Instant::now();
    let staging = rewrite.path.with_extension("llog.tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)?;
    let created = now_nanos();
    file.write_all(&header(rewrite.output, created))?;
    let mut segment = Segment {
        id: rewrite.output,
        path: rewrite.path.clone(),
        lease: SegmentLease::new(&rewrite.path),
        sealed: false,
        schemas: Schemas::default(),
        contexts: Contexts::default(),
        blocks: Log::default(),
        totals: None,
        footer_crc: 0,
        length: 40,
        created,
    };
    let mut keys = HashSet::new();
    let mut block_index = sidecar::Builder::default();
    let mut schemas = HashMap::new();
    let mut contexts = HashMap::new();
    let mut record_count = 0;
    let mut input_bytes = 0;
    for source in &rewrite.inputs {
        input_bytes += fs::metadata(&source.path)?.len();
        recover_segment(
            &source.path,
            false,
            &mut Scanner::default(),
            &mut HashMap::new(),
            None,
        )?;
        visit_blocks(source, |block| {
            for rows in block.rows.chunks(4096) {
                let mut exchange = super::super::exchange::Export::new(&rewrite.store_id)?;
                let mut count = 0;
                for row in rows {
                    if let Some(filter) = erase
                        && filter.matches(block, row, &source.schemas, &source.contexts)?
                    {
                        continue;
                    }
                    exchange.write(block, row, source)?;
                    count += 1;
                }
                if count == 0 {
                    continue;
                }
                let payload = super::super::exchange::normalize_selection(
                    &exchange.content,
                    &rewrite.store_id,
                    count,
                )?;
                let decoded = wire::decode_block(&payload, count)?;
                let mut schema_refs = vec![0];
                let schema_catalog = &mut segment.schemas;
                let first_schema = schema_catalog.len();
                for schema in decoded.schemas.iter() {
                    let reference = *schemas.entry(schema.encoded.clone()).or_insert_with(|| {
                        schema_catalog.push(schema.clone());
                        schema_catalog.len()
                    });
                    schema_refs.push(reference);
                }
                let new = (schema_catalog.len() - first_schema) as u32;
                if new != 0 {
                    let mut payload = Vec::new();
                    write_schemas(&mut payload, schema_catalog.iter().skip(first_schema));
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (1, 0, new),
                        &payload,
                        compression,
                    )?;
                }
                let mut context_refs = vec![0];
                let context_catalog = &mut segment.contexts;
                let first_context = context_catalog.len();
                for mut context in decoded.contexts.iter().cloned() {
                    context.parent = context_refs[context.parent];
                    let reference = *contexts
                        .entry((context.parent, context.fields.clone()))
                        .or_insert_with(|| {
                            context_catalog.push(context);
                            context_catalog.len()
                        });
                    context_refs.push(reference);
                }
                let new = (context_catalog.len() - first_context) as u32;
                if new != 0 {
                    let mut payload = Vec::new();
                    wire::var(&mut payload, u64::from(new));
                    for context in context_catalog.iter().skip(first_context) {
                        context.write(&mut payload);
                    }
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (2, 0, new),
                        &payload,
                        compression,
                    )?;
                }
                // The exchange path decodes to a fresh Raw block, so a dictionary that may contain erased text is
                // never copied: the new one is built from the surviving records.
                let (codec, data) = decoded.block.place(
                    &decoded.block.rows,
                    &decoded.schemas,
                    &Placement {
                        contexts: &context_refs,
                        schemas: &schema_refs,
                        observed: None,
                        first: None,
                    },
                )?;
                let mut entry =
                    write_frame(&segment, &mut file, (3, codec, count), &data, compression)?;
                entry.records(
                    &decoded.block.rows,
                    decoded.block.rows[0].sequence,
                    &decoded.schemas,
                    &segment.contexts,
                    &context_refs,
                );
                entry.last = decoded.block.rows.last().unwrap().sequence;
                block_index.add(
                    entry.offset,
                    entry.length,
                    &decoded.block,
                    &decoded.block.rows,
                    &decoded.schemas,
                )?;
                push_frame(&mut segment, entry);
                decoded
                    .block
                    .collect_link_keys(&decoded.block.rows, &mut keys);
                record_count += u64::from(count);
            }
            Ok(())
        })?;
    }
    append_footer(&mut file, &mut segment, &keys)?;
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
    if let Err(error) = block_index.write(&segment) {
        eprintln!("block index of segment {}: {error}", segment.id);
    }
    Ok(StagedRewrite {
        segment,
        records: record_count,
        input_bytes,
        output_bytes,
        elapsed: started.elapsed(),
    })
}

pub(super) fn visit_blocks(
    segment: &Segment,
    mut visit: impl FnMut(&wire::Block<'_>) -> Result<()>,
) -> Result<()> {
    let mut file = BufReader::new(File::open(&segment.path)?);
    let mut scanner = Scanner::default();
    for entry in segment.blocks.iter().filter(|b| b.kind == 3) {
        file.seek(SeekFrom::Start(entry.offset))?;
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

fn rewrite_frame(
    segment: &mut Segment,
    file: &mut File,
    fields: (u8, u8, u32),
    payload: &[u8],
    compression: Compression,
) -> Result<()> {
    let entry = write_frame(segment, file, fields, payload, compression)?;
    push_frame(segment, entry);
    Ok(())
}

fn write_frame(
    segment: &Segment,
    file: &mut File,
    (kind, codec, count): (u8, u8, u32),
    payload: &[u8],
    compression: Compression,
) -> Result<Entry> {
    let data = frame_with_level(kind, codec, count, payload, compression)?;
    file.write_all(&data)?;
    Ok(Entry::new(segment.length, data.len() as u64, kind, count))
}

fn push_frame(segment: &mut Segment, entry: Entry) {
    segment.length += entry.length;
    segment.blocks.push(entry);
}
