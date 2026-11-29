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
        schemas: Arc::default(),
        contexts: Arc::default(),
        blocks: Vec::new(),
        length: 40,
        created,
    };
    let mut keys = HashSet::new();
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
                let schema_catalog = Arc::get_mut(&mut segment.schemas).unwrap();
                let first_schema = schema_catalog.len();
                for schema in &decoded.schemas {
                    let reference = *schemas.entry(schema.encoded.clone()).or_insert_with(|| {
                        schema_catalog.push(schema.clone());
                        schema_catalog.len()
                    });
                    schema_refs.push(reference);
                }
                let new_schemas = &schema_catalog[first_schema..];
                if !new_schemas.is_empty() {
                    let mut payload = Vec::new();
                    write_schemas(&mut payload, new_schemas);
                    let count = new_schemas.len() as u32;
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (1, 0, count),
                        &payload,
                        compression,
                    )?;
                }
                let mut context_refs = vec![0];
                let context_catalog = Arc::get_mut(&mut segment.contexts).unwrap();
                let first_context = context_catalog.len();
                for mut context in decoded.contexts {
                    context.parent = context_refs[context.parent];
                    let reference = *contexts
                        .entry((context.parent, context.fields.clone()))
                        .or_insert_with(|| {
                            context_catalog.push(context);
                            context_catalog.len()
                        });
                    context_refs.push(reference);
                }
                let new_contexts = &context_catalog[first_context..];
                if !new_contexts.is_empty() {
                    let mut payload = Vec::new();
                    wire::var(&mut payload, new_contexts.len() as u64);
                    for context in new_contexts {
                        context.write(&mut payload);
                    }
                    let count = new_contexts.len() as u32;
                    rewrite_frame(
                        &mut segment,
                        &mut file,
                        (2, 0, count),
                        &payload,
                        compression,
                    )?;
                }
                let data = decoded.block.rewrite_raw(&schema_refs, &context_refs);
                rewrite_frame(&mut segment, &mut file, (3, 0, count), &data, compression)?;
                let entry = segment.blocks.last_mut().unwrap();
                entry.records(
                    &decoded.block.rows,
                    decoded.block.rows[0].sequence,
                    &decoded.schemas,
                    &segment.contexts,
                    &context_refs,
                );
                entry.last = decoded.block.rows.last().unwrap().sequence;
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

pub(super) fn rewrite_frame(
    segment: &mut Segment,
    file: &mut File,
    (kind, codec, count): (u8, u8, u32),
    payload: &[u8],
    compression: Compression,
) -> Result<()> {
    let data = frame_with_level(kind, codec, count, payload, compression)?;
    file.write_all(&data)?;
    segment
        .blocks
        .push(Entry::new(segment.length, data.len() as u64, kind, count));
    segment.length += data.len() as u64;
    Ok(())
}
