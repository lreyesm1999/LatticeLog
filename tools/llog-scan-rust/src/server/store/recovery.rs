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
    /// Like `Recover`, but a segment that ends with a complete block stays open to continue it.
    Resume,
}

/// A scanned segment and what its writer had collected for its footer and its index.
pub(super) struct Scanned {
    pub segment: Segment,
    pub link_keys: HashSet<u64>,
    pub index: sidecar::Builder,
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

/// The newest segment when it can be continued: unsealed, undamaged and never recorded as sealed.
pub(super) fn resume_segment(
    path: &Path,
    scanner: &mut Scanner,
    cursors: &mut HashMap<String, u64>,
    upstream: Option<(&mut RelayCursors, u64)>,
) -> Result<Scanned> {
    scan(
        path,
        SegmentAccess::Resume,
        scanner,
        Some((cursors, upstream)),
    )
}

pub(super) fn scan_segment(
    path: &Path,
    access: SegmentAccess,
    scanner: &mut Scanner,
    recovery: Option<RecoveryCursors<'_>>,
) -> Result<Segment> {
    scan(path, access, scanner, recovery).map(|scanned| scanned.segment)
}

fn scan(
    path: &Path,
    access: SegmentAccess,
    scanner: &mut Scanner,
    mut recovery: Option<RecoveryCursors<'_>>,
) -> Result<Scanned> {
    let recovering = matches!(access, SegmentAccess::Recover | SegmentAccess::Resume);
    let mut input = BufReader::new(File::open(path)?);
    let length = input.get_ref().metadata()?.len();
    let mut header = [0; 40];
    input.read_exact(&mut header)?;
    let id = u64::from_le_bytes(header[20..28].try_into().unwrap());
    if &header[..8] != b"LLOG\r\n\x1a\n"
        || !valid_crc(&header, 36)
        || header[8..10] != [0, 0]
        || crate::le32(&header[12..16]) & !crate::SUPPORTED_REQUIRED != 0
        || segment_id(path).is_some_and(|name_id| id != name_id)
    {
        return Err(invalid("invalid segment header"));
    }
    let mut segment = Segment {
        id,
        path: path.into(),
        lease: SegmentLease::new(path),
        sealed: false,
        torn: false,
        compacted: false,
        schemas: Schemas::default(),
        blocks: Log::default(),
        contexts: Contexts::default(),
        totals: None,
        footer_crc: 0,
        length: 40,
        created: i64::from_le_bytes(header[28..36].try_into().unwrap()),
        required: crate::le32(&header[12..16]),
        live: None,
        remote: None,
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
        return Ok(Scanned {
            segment,
            link_keys: HashSet::new(),
            index: sidecar::Builder::default(),
        });
    }
    let mut last_sequence = 0;
    let mut received = HashMap::new();
    let mut link_keys = HashSet::new();
    let mut block_index = sidecar::Builder::default();
    let schemas = &mut segment.schemas;
    let contexts = &mut segment.contexts;
    let end = footer.unwrap_or(length);
    // A sealed segment's records are decoded with its footer's catalog copy (format §3.6): its catalog blocks are
    // skipped here, so a damaged one loses no record; `catalog_copy_issue` compares them with the copy.
    let copied = match footer {
        Some(offset) => {
            let (index, _) = read_index(&mut input, scanner, offset, length)?;
            read_catalog_copy(&index.totals, schemas, contexts)?
        }
        None => false,
    };
    input.seek(SeekFrom::Start(40))?;
    while end - segment.length >= 24 {
        let frame = match Frame::read(&mut input) {
            Ok(frame) => frame,
            Err(error) if recovering && footer.is_none() => {
                torn_tail(&mut input, segment.length, end, error)?;
                break;
            }
            Err(error) => return Err(error),
        };
        let size = 24 + frame.stored as u64;
        if size > end - segment.length || frame.kind == 15 {
            if footer.is_some() {
                return Err(invalid("bad frame in sealed segment"));
            }
            break;
        }
        if copied && frame.kind != 3 {
            input.seek_relative(frame.stored as i64)?;
            let entry = Entry::new(segment.length, size, frame.kind, frame.records);
            segment.length += size;
            segment.blocks.push(entry);
            continue;
        }
        let data = match scanner.payload(&mut input, &frame) {
            Ok(data) => data,
            Err(error) if recovering && footer.is_none() => {
                torn_tail(&mut input, segment.length, end, error)?;
                break;
            }
            Err(error) => return Err(error),
        };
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
                if footer.is_none() && recovering {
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
    } else if access == SegmentAccess::Recover
        || access == SegmentAccess::Resume && segment.length < length
    {
        if segment.length < length {
            set_aside(path, &mut input, segment.length, length)?;
        }
        drop(input);
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        file.set_len(segment.length)?;
        file.seek(SeekFrom::Start(segment.length))?;
        let sealer = super::super::frames::sealer_for_segment(path)?;
        append_footer(&mut file, &mut segment, &link_keys, sealer.as_ref())?;
        if let Err(error) = block_index.write(&segment, sealer.as_ref()) {
            eprintln!("block index of segment {id}: {error}");
        }
    } else {
        segment.torn = segment.length < length;
    }
    Ok(Scanned {
        segment,
        link_keys,
        index: block_index,
    })
}

pub(super) fn read_catalog_copy(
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

/// Copies the bytes of a segment from `from` on into `recovered/`.
fn set_aside(path: &Path, input: &mut BufReader<File>, from: u64, length: u64) -> Result<()> {
    let root = path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| invalid("segment path has no store"))?;
    let recovered = root.join("recovered");
    fs::create_dir_all(&recovered)?;
    let name = path.file_stem().and_then(|name| name.to_str());
    let tail = recovered.join(format!(
        "{}-tail-{}.bin",
        name.ok_or_else(|| invalid("invalid segment name"))?,
        hex(&super::super::new_key()?[..8])
    ));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tail)?;
    input.seek(SeekFrom::Start(from))?;
    if io::copy(&mut input.take(length - from), &mut output)? != length - from {
        return Err(invalid("segment tail changed while recovering"));
    }
    output.sync_all()?;
    sync_dir(&recovered)?;
    eprintln!(
        "recovery: the last {} bytes of {} were not complete blocks; they are in {}",
        length - from,
        path.display(),
        tail.display()
    );
    Ok(())
}

/// Damage in an unsealed segment is an unfinished write only when nothing complete follows it. Otherwise it is
/// corruption of data that may have been acknowledged: `error` is returned and nothing changes.
fn torn_tail(input: &mut BufReader<File>, from: u64, end: u64, error: io::Error) -> Result<()> {
    if !matches!(
        error.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
    ) {
        return Err(error);
    }
    let mut rest = Vec::new();
    input.seek(SeekFrom::Start(from))?;
    input.take(end - from).read_to_end(&mut rest)?;
    for at in 1..rest.len().saturating_sub(23) {
        let header = &rest[at..at + 24];
        if matches!(header[0], 1..=3 | 15) && header[1] <= 2 && header[2] <= 1 && header[3] == 0 {
            let mut bytes = &rest[at..];
            if let Ok(frame) = Frame::read(&mut bytes)
                && bytes
                    .get(..frame.stored)
                    .is_some_and(|payload| crc32fast::hash(payload) == frame.crc)
            {
                return Err(error);
            }
        }
    }
    Ok(())
}

/// A power cut can leave the newest segment without its header, which is written before any block. Such a file holds no
/// complete block; it is moved to `recovered/`. Returns whether that happened.
pub(super) fn discard_unstarted(path: &Path) -> Result<bool> {
    let mut input = BufReader::new(File::open(path)?);
    let length = input.get_ref().metadata()?.len();
    let mut header = [0; 40];
    if length >= 40 {
        input.read_exact(&mut header)?;
        if &header[..8] == b"LLOG\r\n\x1a\n" && valid_crc(&header, 36) {
            return Ok(false);
        }
    }
    torn_tail(&mut input, 0, length, invalid("invalid segment header"))?;
    set_aside(path, &mut input, 0, length)?;
    drop(input);
    fs::remove_file(path)?;
    sync_dir(path.parent().unwrap())?;
    Ok(true)
}

pub(super) fn read_index(
    input: &mut (impl Read + Seek),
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

/// Format §3.6: the catalog blocks of a sealed segment against its footer's copy. Records are read with the copy, so
/// a difference or an unreadable catalog block loses none; both are reported. Nothing when the segment has no
/// readable footer (reported elsewhere); without a copy, the catalog comes from the blocks and nothing differs.
pub(super) fn catalog_copy_issue(path: &Path, scanner: &mut Scanner) -> Option<Value> {
    let copy = scan_segment(path, SegmentAccess::Footer, scanner, None).ok()?;
    let mut from_blocks = || -> Result<(Schemas, Contexts)> {
        let mut input = BufReader::new(File::open(path)?);
        let (mut schemas, mut contexts) = (Schemas::default(), Contexts::default());
        for entry in copy.blocks.iter().filter(|entry| entry.kind != 3) {
            input.seek(SeekFrom::Start(entry.offset))?;
            let frame = Frame::read(&mut input)?;
            if frame.kind != entry.kind || 24 + frame.stored as u64 != entry.length {
                return Err(invalid("catalog frame disagrees with directory"));
            }
            let mut bytes = Bytes(scanner.payload(&mut input, &frame)?);
            if entry.kind == 1 {
                read_schemas(&mut schemas, &mut bytes)?;
            } else {
                read_contexts(&mut contexts, &mut bytes)?;
            }
            bytes.end()?;
        }
        Ok((schemas, contexts))
    };
    let mut found = match from_blocks() {
        Ok((schemas, contexts)) => {
            if encoding::catalog_bytes(&schemas, &contexts, false)
                == encoding::catalog_bytes(&copy.schemas, &copy.contexts, false)
            {
                return None;
            }
            issue(
                path,
                "CatalogMismatch",
                0,
                "the catalog blocks differ from the footer's catalog copy; records are read with the copy (format §3.6)",
            )
        }
        Err(error) => issue(
            path,
            "CorruptCatalogBlock",
            0,
            &format!("{error}; records are read with the footer's catalog copy (format §3.6)"),
        ),
    };
    found["lost_records"] = json!(0);
    Some(found)
}
