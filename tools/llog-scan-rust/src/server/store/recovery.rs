//! Opening segments after a restart: scanning, recovery of torn tails and relay cursors.
use super::*;

pub(super) fn track_relay(upstream: &mut HashMap<String, (u64, u64)>, producer: &str, first: u64) {
    let entry = upstream.entry(producer.into()).or_default();
    if first == entry.0 {
        entry.1 = entry.1.saturating_add(1);
    } else if first > entry.0 {
        *entry = (first, 1);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SegmentAccess {
    Sealed,
    Recover,
    Read,
    /// The footer when there is one, else the records.
    Indexed,
    /// The footer; a segment without one is an error.
    Footer,
}

pub(super) type RelayCursors = HashMap<String, (u64, u64)>;
pub(super) type RecoveryCursors<'a> = (
    &'a mut HashMap<String, u64>,
    Option<(&'a mut RelayCursors, u64)>,
);

pub(super) fn recover_segment(
    path: &Path,
    newest: bool,
    scanner: &mut Scanner,
    cursors: &mut HashMap<String, u64>,
    upstream: Option<(&mut RelayCursors, u64)>,
) -> Result<Segment> {
    let access = if newest {
        SegmentAccess::Recover
    } else {
        SegmentAccess::Sealed
    };
    scan_segment(path, access, scanner, Some((cursors, upstream)))
}

pub(super) fn scan_segment(
    path: &Path,
    access: SegmentAccess,
    scanner: &mut Scanner,
    mut recovery: Option<RecoveryCursors<'_>>,
) -> Result<Segment> {
    let mut input = BufReader::new(File::open(path)?);
    let length = input.get_ref().metadata()?.len();
    let mut header = [0; 40];
    input.read_exact(&mut header)?;
    let id = u64::from_le_bytes(header[20..28].try_into().unwrap());
    if &header[..8] != b"LLOG\r\n\x1a\n"
        || !valid_crc(&header, 36)
        || header[8..10] != [0, 0]
        || header[12..16] != [0; 4]
        || segment_id(path).is_some_and(|name_id| id != name_id)
    {
        return Err(invalid("invalid segment header"));
    }
    let mut segment = Segment {
        id,
        path: path.into(),
        lease: SegmentLease::new(path),
        sealed: false,
        schemas: Schemas::default(),
        blocks: Log::default(),
        contexts: Contexts::default(),
        totals: None,
        footer_crc: 0,
        length: 40,
        created: i64::from_le_bytes(header[28..36].try_into().unwrap()),
    };
    let footer = if length >= 60 {
        input.seek(SeekFrom::End(-20))?;
        let mut trailer = [0; 20];
        input.read_exact(&mut trailer)?;
        (&trailer[12..16] == b"LFLT" && valid_crc(&trailer, 16))
            .then(|| u64::from_le_bytes(trailer[..8].try_into().unwrap()))
    } else {
        None
    };
    if footer.is_none() && matches!(access, SegmentAccess::Sealed | SegmentAccess::Footer) {
        return Err(invalid("only the newest segment may need tail recovery"));
    }
    if footer.is_some_and(|offset| !(40..=length - 44).contains(&offset)) {
        return Err(invalid("invalid footer bounds"));
    }
    if matches!(access, SegmentAccess::Indexed | SegmentAccess::Footer)
        && let Some(offset) = footer
    {
        let (index, footer_crc) = read_index(&mut input, scanner, offset, length)?;
        segment.footer_crc = footer_crc;
        let schemas = &mut segment.schemas;
        let contexts = &mut segment.contexts;
        // Records of a sealed segment are decoded with the footer's catalog copy (format 3.6); without one the
        // catalog comes from its blocks.
        let copied = read_catalog_copy(&index.totals, schemas, contexts)?;
        for entry in &index.entries {
            if entry.kind != 3 && !copied {
                input.seek(SeekFrom::Start(entry.offset))?;
                let frame = Frame::read(&mut input)?;
                if frame.kind != entry.kind || 24 + frame.stored as u64 != entry.length {
                    return Err(invalid("catalog frame disagrees with directory"));
                }
                let mut bytes = Bytes(scanner.payload(&mut input, &frame)?);
                if entry.kind == 1 {
                    read_schemas(schemas, &mut bytes)?;
                } else {
                    read_contexts(contexts, &mut bytes)?;
                }
                bytes.end()?;
            }
            segment
                .blocks
                .push(Entry::from_index(entry, &index.totals.names));
        }
        segment.totals = Some(Arc::new(Totals {
            catalog: None,
            ..index.totals
        }));
        segment.length = offset;
        segment.sealed = true;
        return Ok(segment);
    }
    let mut last_sequence = 0;
    let mut received = HashMap::new();
    let mut link_keys = HashSet::new();
    let mut block_index = sidecar::Builder::default();
    let schemas = &mut segment.schemas;
    let contexts = &mut segment.contexts;
    let end = footer.unwrap_or(length);
    input.seek(SeekFrom::Start(40))?;
    while end - segment.length >= 24 {
        let frame = Frame::read(&mut input)?;
        let size = 24 + frame.stored as u64;
        if size > end - segment.length || frame.kind == 15 {
            if footer.is_some() {
                return Err(invalid("bad frame in sealed segment"));
            }
            break;
        }
        let data = scanner.payload(&mut input, &frame)?;
        let mut entry = Entry::new(segment.length, size, frame.kind, frame.records);
        match frame.kind {
            1 => {
                let mut bytes = Bytes(data);
                read_schemas(schemas, &mut bytes)?;
                bytes.end()?;
            }
            2 => {
                let mut bytes = Bytes(data);
                read_contexts(contexts, &mut bytes)?;
                bytes.end()?;
            }
            3 => {
                let block =
                    wire::Block::read(data, frame.codec, frame.records, schemas, contexts.len())?;
                let first = block.rows[0].sequence;
                if first <= last_sequence
                    || block
                        .rows
                        .windows(2)
                        .any(|rows| rows[0].sequence >= rows[1].sequence)
                {
                    return Err(invalid("invalid record sequence in store"));
                }
                entry.records(&block.rows, first, schemas, contexts, &[]);
                entry.last = block.rows.last().unwrap().sequence;
                if footer.is_none() && access == SegmentAccess::Recover {
                    block.collect_link_keys(&block.rows, &mut link_keys);
                    block_index.add(entry.offset, entry.length, &block, &block.rows, schemas)?;
                }
                last_sequence = entry.last;
                if let Some((_, upstream)) = &mut recovery {
                    for row in &block.rows {
                        if let Some(i) = row.context.checked_sub(1)
                            && contexts[i].provenance.is_some()
                        {
                            *received.entry(i).or_insert(0u64) += 1;
                            if let Some((relays, after)) = upstream
                                && row.sequence > *after
                                && let Some((producer, first)) =
                                    wire::provenance(contexts, contexts[i].parent)
                            {
                                track_relay(relays, producer, *first);
                            }
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
        segment.length += size;
        segment.blocks.push(entry);
    }
    if let Some((cursors, _)) = recovery {
        let mut batches = HashMap::new();
        for (reference, count) in received {
            let provenance = contexts[reference].provenance.as_ref().unwrap();
            *batches.entry(provenance).or_insert(0u64) += count;
        }
        for ((producer, first), count) in batches {
            let last = first
                .checked_add(count - 1)
                .ok_or_else(|| invalid("invalid stored cursor"))?;
            let saved = cursors.entry(producer.clone()).or_default();
            *saved = (*saved).max(last);
        }
    }
    if let Some(offset) = footer {
        if offset != segment.length {
            return Err(invalid("footer missing record frames"));
        }
        let (index, footer_crc) = read_index(&mut input, scanner, offset, length)?;
        segment.footer_crc = footer_crc;
        if index.entries.len() != segment.blocks.len()
            || index
                .entries
                .iter()
                .zip(segment.blocks.iter())
                .any(|(index, block)| {
                    index.offset != block.offset
                        || index.length != block.length
                        || index.kind != block.kind
                        || (index.kind == 3
                            && (index.records != block.count
                                || index.first != block.first
                                || index.last != block.last
                                || index.min != block.min
                                || index.max != block.max))
                })
        {
            return Err(invalid("footer entries disagree with segment contents"));
        }
        segment.sealed = true;
    } else if access == SegmentAccess::Recover {
        if segment.length < length {
            let root = path
                .parent()
                .and_then(Path::parent)
                .ok_or_else(|| invalid("segment path has no store"))?;
            let recovered = root.join("recovered");
            fs::create_dir_all(&recovered)?;
            let tail = recovered.join(format!(
                "seg-{id:010}-tail-{}.bin",
                hex(&super::super::new_key()?[..8])
            ));
            let mut output = OpenOptions::new().write(true).create_new(true).open(tail)?;
            input.seek(SeekFrom::Start(segment.length))?;
            if io::copy(&mut (&mut input).take(length - segment.length), &mut output)?
                != length - segment.length
            {
                return Err(invalid("segment tail changed while recovering"));
            }
            output.sync_all()?;
            sync_dir(&recovered)?;
        }
        drop(input);
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        file.set_len(segment.length)?;
        file.seek(SeekFrom::Start(segment.length))?;
        append_footer(&mut file, &mut segment, &link_keys)?;
        if let Err(error) = block_index.write(&segment) {
            eprintln!("block index of segment {id}: {error}");
        }
    }
    Ok(segment)
}

fn read_catalog_copy(
    totals: &Totals,
    schemas: &mut Schemas,
    contexts: &mut Contexts,
) -> Result<bool> {
    let Some((compression, decoded, stored)) = &totals.catalog else {
        return Ok(false);
    };
    let mut plain = Vec::new();
    let data = if *compression == 0 {
        stored
    } else {
        flate2::read::DeflateDecoder::new(&stored[..])
            .take(*decoded as u64 + 1)
            .read_to_end(&mut plain)?;
        &plain
    };
    if data.len() != *decoded {
        return Err(invalid("footer catalog size mismatch"));
    }
    let mut bytes = Bytes(data);
    read_schemas(schemas, &mut bytes)?;
    read_contexts(contexts, &mut bytes)?;
    bytes.end()?;
    Ok(true)
}

pub(super) fn read_index(
    input: &mut BufReader<File>,
    scanner: &mut Scanner,
    offset: u64,
    length: u64,
) -> Result<(Index, u32)> {
    input.seek(SeekFrom::Start(offset))?;
    let frame = Frame::read(input)?;
    if frame.kind != 15 || offset + 24 + frame.stored as u64 != length - 20 {
        return Err(invalid("invalid footer frame"));
    }
    Ok((
        Index::read(scanner.payload(input, &frame)?, offset)?,
        frame.crc,
    ))
}

/// Opens a sealed segment from its footer when its records have nothing to add: none came through the ingest protocol,
/// or the checkpoint already covers them. Block contents are verified when they are read (and by `verify`).
pub(super) fn open_indexed(path: &Path, scanner: &mut Scanner, checkpoint: u64) -> Option<Segment> {
    let segment = scan_segment(path, SegmentAccess::Footer, scanner, None).ok()?;
    let covered = segment
        .blocks
        .iter()
        .rev()
        .find(|entry| entry.kind == 3)
        .is_none_or(|entry| entry.last <= checkpoint)
        || segment
            .contexts
            .iter()
            .all(|context| context.provenance.is_none());
    covered.then_some(segment)
}
