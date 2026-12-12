//! Assisted repair (CORE-11) of an unsealed segment whose damage is followed by complete blocks. Opening refuses such a
//! segment: the damaged bytes may hold acknowledged records, and setting everything after them aside would lose the
//! complete blocks too. A repair plan says which blocks would be kept, byte for byte and with their sequence numbers,
//! and what would be lost; nothing changes until the plan is applied.
//!
//! Catalog entries are referenced by position, so a block after a stretch whose catalog entries are unknown is kept only
//! when every entry it refers to comes before that stretch. A data block whose header is intact but whose records are
//! damaged takes no catalog entries with it, and the blocks after it are read as usual.
use super::*;

/// What repairing one segment keeps and loses.
pub struct SegmentRepair {
    path: PathBuf,
    /// Length and checksum of the file the plan was made from: a file that changed since is not touched.
    length: u64,
    crc: u32,
    /// Frames kept as they are, in order: offset and length.
    kept: Vec<(usize, usize)>,
    pub document: Value,
}

/// The frame at the start of `rest`, when its header is valid, and whether its payload is complete and matches.
fn frame_at(rest: &[u8]) -> Option<(Frame, usize, bool)> {
    let header = rest.get(..24)?;
    if !(matches!(header[0], 1..=3 | 15) && header[1] <= 2 && header[2] <= 1 && header[3] <= 1) {
        return None;
    }
    let mut input = rest;
    let frame = Frame::read(&mut input).ok()?;
    let size = 24 + frame.stored;
    let whole = rest
        .get(24..size)
        .is_some_and(|payload| crc32fast::hash(payload) == frame.crc);
    Some((frame, size, whole))
}

fn complete_frame_at(rest: &[u8]) -> bool {
    matches!(frame_at(rest), Some((frame, _, true)) if frame.kind != 15)
}

/// Records of the lost stretches that are not between two kept data blocks, where sequence numbers do not tell.
#[derive(Default)]
struct Outside {
    before: Vec<Option<u64>>,
    pending: Vec<Option<u64>>,
    kept_data: bool,
}

/// The repair plan of an unsealed segment, or `None` when it needs none: no damage, or only an unfinished write at its
/// end, which opening the store sets aside.
pub(super) fn plan_segment(path: &Path, scanner: &mut Scanner) -> Result<Option<SegmentRepair>> {
    let bytes = fs::read(path)?;
    let length = bytes.len();
    if length < 40 || &bytes[..8] != b"LLOG\r\n\x1a\n" || !valid_crc(&bytes[..40], 36) {
        // Opening sets aside a segment without a header when nothing complete follows; otherwise it stops.
        return Ok(None);
    }
    if length >= 60 {
        let trailer = &bytes[length - 20..];
        if &trailer[12..16] == b"LFLT" && valid_crc(trailer, 16) {
            return Ok(None);
        }
    }
    let (mut schemas, mut contexts) = (Schemas::default(), Contexts::default());
    // Set at the first stretch whose catalog entries are unknown: later catalog blocks cannot be placed.
    let mut frozen = false;
    let mut kept = Vec::new();
    let mut lost = Vec::new();
    let mut outside = Outside::default();
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    let mut tail = None;
    let mut at = 40;
    let mut lose = |entry: Value, records: Option<u64>, outside: &mut Outside| {
        lost.push(entry);
        outside.pending.push(records);
    };
    while at < length {
        match frame_at(&bytes[at..]) {
            Some((frame, size, true)) if frame.kind != 15 => {
                let data = scanner
                    .payload(&mut &bytes[at + 24..at + size], &frame)
                    .map(<[u8]>::to_vec);
                let base = json!({"offset": at, "length": size});
                let entry = |kind: &str, count: u32, reason: String| {
                    let mut entry = base.clone();
                    entry["kind"] = json!(kind);
                    entry[if kind == "records" {
                        "records"
                    } else {
                        "entries"
                    }] = json!(count);
                    entry["reason"] = json!(reason);
                    entry
                };
                match frame.kind {
                    1 | 2 if frozen => lose(
                        entry(
                            "catalog",
                            frame.records,
                            "follows lost catalog entries: where its own entries belong is unknown"
                                .into(),
                        ),
                        Some(0),
                        &mut outside,
                    ),
                    1 | 2 => {
                        let read = data.and_then(|data| {
                            let mut bytes = Bytes(&data);
                            if frame.kind == 1 {
                                read_schemas(&mut schemas, &mut bytes)?;
                            } else {
                                read_contexts(&mut contexts, &mut bytes)?;
                            }
                            bytes.end()
                        });
                        match read {
                            Ok(()) => kept.push((at, size)),
                            Err(error) => {
                                frozen = true;
                                lose(
                                    entry("catalog", frame.records, error.to_string()),
                                    Some(0),
                                    &mut outside,
                                );
                            }
                        }
                    }
                    _ => {
                        let read = data.and_then(|data| {
                            let block = wire::Block::read(
                                &data,
                                frame.codec,
                                frame.records,
                                &schemas,
                                contexts.len(),
                            )?;
                            let first = block.rows[0].sequence;
                            let last = block.rows.last().unwrap().sequence;
                            let previous = ranges.last().map_or(0, |range| range.1);
                            if first <= previous
                                || block
                                    .rows
                                    .windows(2)
                                    .any(|rows| rows[0].sequence >= rows[1].sequence)
                            {
                                return Err(invalid("record sequence out of order"));
                            }
                            Ok((first, last))
                        });
                        match read {
                            Ok(range) => {
                                kept.push((at, size));
                                ranges.push(range);
                                if !outside.kept_data {
                                    outside.before = std::mem::take(&mut outside.pending);
                                    outside.kept_data = true;
                                }
                                outside.pending.clear();
                            }
                            Err(error) => {
                                let reason = if frozen {
                                    format!("{error}: it refers to catalog entries that were lost")
                                } else {
                                    error.to_string()
                                };
                                lose(
                                    entry("records", frame.records, reason),
                                    Some(u64::from(frame.records)),
                                    &mut outside,
                                );
                            }
                        }
                    }
                }
                at += size;
            }
            // A data block whose header is intact: its size is known, and it held no catalog entries.
            Some((frame, size, false)) if frame.kind == 3 && at + size <= length => {
                lose(
                    json!({"offset": at, "length": size, "kind": "records", "records": frame.records,
                        "reason": "record checksum mismatch"}),
                    Some(u64::from(frame.records)),
                    &mut outside,
                );
                at += size;
            }
            header => {
                let Some(next) = (at + 1..length).find(|&next| complete_frame_at(&bytes[next..]))
                else {
                    tail = Some(at);
                    break;
                };
                let mut entry = json!({"offset": at, "length": next - at, "kind": "unreadable",
                    "reason": "bytes that are not a complete block"});
                if let Some((frame, _, _)) = header {
                    entry["block_kind"] = json!(frame.kind);
                    entry["records_or_entries"] = json!(frame.records);
                }
                // Even a catalog block with an intact header loses entries that later blocks refer to by position.
                frozen = true;
                lose(entry, None, &mut outside);
                at = next;
            }
        }
    }
    if lost.is_empty() {
        return Ok(None);
    }
    let missing: Vec<(u64, u64)> = ranges
        .windows(2)
        .filter(|pair| pair[1].0 > pair[0].1 + 1)
        .map(|pair| (pair[0].1 + 1, pair[1].0 - 1))
        .collect();
    let between: u64 = missing.iter().map(|(first, last)| last - first + 1).sum();
    let ends: Vec<Option<u64>> = outside.before.into_iter().chain(outside.pending).collect();
    let at_ends: u64 = ends.iter().flatten().sum();
    let exact = ends.iter().all(Option::is_some);
    let kept_records: u64 = ranges.iter().map(|(first, last)| last - first + 1).sum();
    let document = json!({
        "file": path.file_name().map(|name| name.to_string_lossy()),
        "kept": {
            "blocks": kept.len(),
            "records": kept_records,
            "first_sequence": ranges.first().map(|range| range.0.to_string()),
            "last_sequence": ranges.last().map(|range| range.1.to_string()),
        },
        "lost": lost,
        "missing_sequences": missing.iter()
            .map(|(first, last)| json!([first.to_string(), last.to_string()]))
            .collect::<Vec<_>>(),
        "records_lost": exact.then_some(between + at_ends),
        "records_lost_at_least": between + at_ends,
        "unfinished_tail_bytes": tail.map(|tail| length - tail),
    });
    Ok(Some(SegmentRepair {
        path: path.to_owned(),
        length: length as u64,
        crc: crc32fast::hash(&bytes),
        kept,
        document,
    }))
}

/// Plans the repair of every unsealed segment of a store, under its lock.
pub fn plan_repair(dir: &Path) -> Result<Vec<SegmentRepair>> {
    let _lock = lock_store(dir)?;
    // Reads the manifest without cutting a torn line: the plan changes nothing.
    let history = read_manifest(dir, false)?;
    let mut paths = fs::read_dir(dir.join("segments"))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>>>()?;
    paths.retain(|path| segment_id(path).is_some_and(|id| !history.retired.contains(&id)));
    paths.sort_unstable_by_key(|path| segment_id(path));
    let mut scanner = Scanner::default();
    let mut plans = Vec::new();
    for path in paths {
        plans.extend(plan_segment(&path, &mut scanner)?);
    }
    Ok(plans)
}

/// Applies repair plans: each segment keeps the frames its plan lists, and the file as it was goes to `recovered/`.
/// Opening the store afterwards seals the repaired segments.
pub fn apply_repair(dir: &Path, plans: &[SegmentRepair]) -> Result<Vec<PathBuf>> {
    let _lock = lock_store(dir)?;
    let recovered = dir.join("recovered");
    fs::create_dir_all(&recovered)?;
    let mut copies = Vec::new();
    for plan in plans {
        let bytes = fs::read(&plan.path)?;
        if bytes.len() as u64 != plan.length || crc32fast::hash(&bytes) != plan.crc {
            return Err(invalid(
                "the segment changed since the repair plan was made; plan again",
            ));
        }
        let name = plan
            .path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("invalid segment name"))?;
        let copy = recovered.join(format!(
            "{name}-before-repair-{}.llog",
            hex(&super::super::new_key()?[..8])
        ));
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy)?;
        output.write_all(&bytes)?;
        output.sync_all()?;
        sync_dir(&recovered)?;
        let staged = plan.path.with_extension("llog.repair");
        let mut output = File::create(&staged)?;
        output.write_all(&bytes[..40])?;
        for &(offset, length) in &plan.kept {
            output.write_all(&bytes[offset..offset + length])?;
        }
        output.sync_all()?;
        drop(output);
        fs::rename(&staged, &plan.path)?;
        sync_dir(plan.path.parent().unwrap())?;
        copies.push(copy);
    }
    Ok(copies)
}
