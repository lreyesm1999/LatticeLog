//! Verification and backup of a store's segments.
use super::*;

pub fn verify_snapshot(snapshot: &Snapshot) -> (u64, Vec<Value>) {
    let mut issues = Vec::new();
    let mut count = 0;
    let mut scanner = Scanner::default();
    for segment in &snapshot.segments {
        let result = if segment.sealed {
            recover_segment(
                &segment.path,
                false,
                &mut scanner,
                &mut HashMap::new(),
                None,
            )
            .map(|seg| {
                seg.blocks
                    .iter()
                    .filter(|entry| entry.kind == 3)
                    .map(|entry| u64::from(entry.count))
                    .sum()
            })
        } else {
            verify_active(segment, &mut scanner)
        };
        match result {
            Ok(records) => count += records,
            Err(error) => issues.push(json!({
                "kind": "CorruptBlock", "file": segment.path.file_name().and_then(|n| n.to_str()),
                "offset": 0, "lost_records": segment.blocks.iter().filter(|entry| entry.kind == 3).map(|entry| u64::from(entry.count)).sum::<u64>(),
                "message": error.to_string(),
            })),
        }
    }
    (count, issues)
}

pub fn backup_snapshot(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
) -> Result<(u64, u64)> {
    let checkpoint = checkpoint_file(source)?;
    copy_backup(source, destination, snapshot, checkpoint.as_deref())
}

pub(super) fn checkpoint_file(source: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(source.join("INGEST-CHECKPOINT.json")) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn backup_local(source: &Path, destination: &Path) -> Result<Value> {
    for _ in 0..3 {
        let before = read_manifest(source, false)?;
        let checkpoint = checkpoint_file(source)?;
        let data = ReadSnapshot::open(source, false)?;
        if before != read_manifest(source, false)? || checkpoint != checkpoint_file(source)? {
            continue;
        }
        if !data.issues.is_empty() || !data.manifest_problems.is_empty() {
            return Err(invalid("cannot back up a store with integrity issues"));
        }
        let (records, bytes) =
            copy_backup(source, destination, &data.snapshot, checkpoint.as_deref())?;
        return Ok(
            json!({"segments": data.snapshot.segments.len(), "records": records, "bytes": bytes, "verified": true}),
        );
    }
    Err(io::Error::other(
        "store changed repeatedly while capturing backup metadata",
    ))
}

pub(super) fn copy_backup(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
    checkpoint: Option<&[u8]>,
) -> Result<(u64, u64)> {
    let destination = std::path::absolute(destination)?;
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "backup destination already exists",
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("backup destination has no parent"))?;
    let staging = parent.join(format!(
        ".latticelog-backup-{}",
        hex(&super::super::new_key()?[..8])
    ));
    fs::create_dir(&staging)?;
    let result = (|| {
        let segments_dir = staging.join("segments");
        fs::create_dir(&segments_dir)?;
        let mut metadata = File::create(staging.join("STORE.json"))?;
        io::copy(&mut File::open(source.join("STORE.json"))?, &mut metadata)?;
        metadata.sync_all()?;
        drop(metadata);
        if let Some(checkpoint) = checkpoint {
            let mut output = File::create(staging.join("INGEST-CHECKPOINT.json"))?;
            output.write_all(checkpoint)?;
            output.sync_all()?;
        }
        let mut bytes = 0u64;
        let mut records = 0u64;
        let mut scanner = Scanner::default();
        for segment in &snapshot.segments {
            let path = segments_dir.join(segment.path.file_name().unwrap());
            let input = File::open(&segment.path)?;
            let length = if segment.sealed {
                input.metadata()?.len()
            } else {
                segment.length
            };
            let mut output = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            if io::copy(&mut input.take(length), &mut output)? != length {
                return Err(invalid("backup source changed before copy finished"));
            }
            output.sync_all()?;
            drop(output);
            if !segment.sealed {
                recover_segment(&path, true, &mut scanner, &mut HashMap::new(), None)?;
            }
            let verified = recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None)?;
            records += verified.records();
            bytes += fs::metadata(path)?.len();
        }
        sync_dir(&segments_dir)?;
        sync_dir(&staging)?;
        if destination.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "backup destination already exists",
            ));
        }
        fs::rename(&staging, &destination)?;
        sync_dir(parent)?;
        Ok((records, bytes))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

pub(super) fn verify_active(segment: &Segment, scanner: &mut Scanner) -> Result<u64> {
    let mut input = BufReader::new(File::open(&segment.path)?);
    let mut header = [0; 40];
    input.read_exact(&mut header)?;
    if &header[..8] != b"LLOG\r\n\x1a\n"
        || !valid_crc(&header, 36)
        || header[20..28] != segment.id.to_le_bytes()
    {
        return Err(invalid(
            "active segment header disagrees with the published directory",
        ));
    }
    let mut catalog = Schemas::default();
    let mut contexts = Contexts::default();
    let mut count = 0;
    for entry in segment.blocks.iter() {
        let frame = Frame::read(&mut input)?;
        if frame.kind != entry.kind
            || 24 + frame.stored as u64 != entry.length
            || frame.records != entry.count
        {
            return Err(invalid(
                "active frame disagrees with the published directory",
            ));
        }
        let payload = scanner.payload(&mut input, &frame)?;
        let mut bytes = Bytes(payload);
        match frame.kind {
            1 => {
                read_schemas(&mut catalog, &mut bytes)?;
                bytes.end()?;
            }
            2 => {
                read_contexts(&mut contexts, &mut bytes)?;
                bytes.end()?;
            }
            3 => {
                wire::Block::read(
                    payload,
                    frame.codec,
                    frame.records,
                    &catalog,
                    contexts.len(),
                )?;
                count += u64::from(frame.records);
            }
            _ => return Err(invalid("unexpected active frame")),
        }
    }
    Ok(count)
}
