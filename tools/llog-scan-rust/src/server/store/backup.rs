//! Verification and backup of a store's segments.
use super::*;

pub fn verify_snapshot(snapshot: &Snapshot) -> (u64, Vec<Value>) {
    let mut issues = Vec::new();
    let mut count = 0;
    let mut scanner = Scanner::default();
    for segment in &snapshot.segments {
        let result = if segment.sealed {
            issues.extend(recovery::catalog_copy_issue(&segment.path, &mut scanner));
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

pub fn checkpoint_file(source: &Path) -> Result<Option<Vec<u8>>> {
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

pub fn copy_backup(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
    checkpoint: Option<&[u8]>,
) -> Result<(u64, u64)> {
    copy_backup_reusing(
        source,
        destination,
        snapshot,
        checkpoint,
        None,
        &Value::Null,
    )
    .map(|copy| (copy.records, copy.bytes))
}

/// What a backup copied: totals and one manifest entry per file.
pub struct BackupCopy {
    pub records: u64,
    pub bytes: u64,
    /// Bytes taken from the previous backup as hard links instead of being written again.
    pub reused_bytes: u64,
    pub files: Vec<Value>,
}

pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut input = File::open(path)?;
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hex(&hash.finalize()))
}

/// Copies a store into `destination`, which must not exist, and verifies the copy by reading it back.
///
/// Sealed segments never change, so a sealed segment that `previous` (an earlier backup of the same store) already
/// holds with the same length and footer is hard-linked instead of copied: each backup stays complete on its own, and
/// deleting an older one never breaks a newer one. The linked file is still read and verified. When linking fails
/// (another file system, no support), the segment is copied.
///
/// `manifest` (an object) is written as `BACKUP.json`, completed with the file list, before the directory appears
/// under its final name.
pub fn copy_backup_reusing(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
    checkpoint: Option<&[u8]>,
    previous: Option<&Path>,
    manifest: &Value,
) -> Result<BackupCopy> {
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
        let mut copy = BackupCopy {
            records: 0,
            bytes: 0,
            reused_bytes: 0,
            files: Vec::new(),
        };
        let mut scanner = Scanner::default();
        for segment in &snapshot.segments {
            let name = segment.path.file_name().unwrap();
            let path = segments_dir.join(name);
            let input = File::open(&segment.path)?;
            let length = if segment.sealed {
                input.metadata()?.len()
            } else {
                segment.length
            };
            let mut reused = false;
            if segment.sealed
                && let Some(previous) = previous
            {
                let candidate = previous.join("segments").join(name);
                if fs::metadata(&candidate).is_ok_and(|m| m.len() == length)
                    && fs::hard_link(&candidate, &path).is_ok()
                {
                    match recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None) {
                        Ok(linked) if linked.sealed && linked.footer_crc == segment.footer_crc => {
                            reused = true
                        }
                        _ => fs::remove_file(&path)?,
                    }
                }
            }
            if !reused {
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
            }
            let verified = recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None)?;
            let bytes = fs::metadata(&path)?.len();
            copy.records += verified.records();
            copy.bytes += bytes;
            if reused {
                copy.reused_bytes += bytes;
            }
            copy.files.push(json!({
                "file": name.to_string_lossy(), "bytes": bytes, "records": verified.records(),
                "sha256": sha256_file(&path)?, "sealed": segment.sealed, "reused": reused,
            }));
        }
        if manifest.is_object() {
            let mut document = manifest.clone();
            document["records"] = json!(copy.records);
            document["bytes"] = json!(copy.bytes);
            document["reused_bytes"] = json!(copy.reused_bytes);
            document["checkpoint"] = json!(checkpoint.is_some());
            document["segments"] = json!(copy.files);
            let mut output = File::create(staging.join("BACKUP.json"))?;
            output.write_all(&serde_json::to_vec_pretty(&document)?)?;
            output.sync_all()?;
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
        Ok(copy)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

/// Records in a backup's segments, verified by reading every block. Used to check a backup and a restore.
pub fn verify_segments_dir(dir: &Path) -> Result<(u64, Vec<Value>)> {
    let mut scanner = Scanner::default();
    let mut records = 0;
    let mut issues = Vec::new();
    let mut names: Vec<_> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    names.sort();
    for path in names {
        match recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None) {
            Ok(segment) => records += segment.records(),
            Err(error) => issues.push(json!({
                "file": path.file_name().map(|n| n.to_string_lossy().into_owned()), "message": error.to_string(),
            })),
        }
    }
    Ok((records, issues))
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
