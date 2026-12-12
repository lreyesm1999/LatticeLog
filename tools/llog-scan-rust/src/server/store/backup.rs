//! Verification and backup of a store's segments.
use super::*;

pub fn verify_snapshot(snapshot: &Snapshot) -> (u64, Vec<Value>) {
    let mut issues = Vec::new();
    let mut count = 0;
    let mut scanner = Scanner::default();
    for segment in &snapshot.segments {
        // A segment in object storage: its object must exist with its size (`deep` backups read it in full).
        if let Some(remote) = &segment.remote {
            match super::tier::reader().and_then(|reader| reader.check(remote)) {
                Ok(()) => count += segment.records(),
                Err(error) => issues.push(json!({
                    "kind": "RemoteObject", "file": segment.path.file_name().and_then(|n| n.to_str()),
                    "offset": 0, "lost_records": segment.records(), "message": error.to_string(),
                })),
            }
            continue;
        }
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

/// Copies the store's wrapped data keys (`KEYS.json`, see `server::datakeys`) when it has them, and returns their
/// SHA-256. They hold no key material in the clear: a restore still needs the key-encryption key. Keys are only ever
/// added, so a copy made after the snapshot opens every segment the snapshot names.
fn copy_data_keys(source: &Path, staging: &Path) -> Result<Option<String>> {
    let from = source.join(crate::server::datakeys::FILE);
    if !from.is_file() {
        return Ok(None);
    }
    let to = staging.join(crate::server::datakeys::FILE);
    fs::copy(&from, &to)?;
    OpenOptions::new().write(true).open(&to)?.sync_all()?;
    sha256_file(&to).map(Some)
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
        let data_keys = copy_data_keys(source, &staging)?;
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
            let length = match &segment.remote {
                Some(remote) => remote.bytes,
                None if segment.sealed => fs::metadata(&segment.path)?.len(),
                None => segment.length,
            };
            let mut reused = false;
            // A reused segment was read in full to compare its footer; that read is its verification.
            let mut checked = None;
            if segment.sealed
                && let Some(previous) = previous
            {
                let candidate = previous.join("segments").join(name);
                if fs::metadata(&candidate).is_ok_and(|m| m.len() == length)
                    && fs::hard_link(&candidate, &path).is_ok()
                {
                    match recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None) {
                        Ok(linked) if linked.sealed && linked.footer_crc == segment.footer_crc => {
                            reused = true;
                            checked = Some(linked);
                        }
                        _ => fs::remove_file(&path)?,
                    }
                }
            }
            if !reused {
                // A segment in object storage is downloaded (size and SHA-256 checked) and copied from there.
                let local = segment.local_copy()?;
                let input = File::open(&*local)?;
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
            let verified = match checked {
                Some(linked) => linked,
                None => recover_segment(&path, false, &mut scanner, &mut HashMap::new(), None)?,
            };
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
            document["data_keys"] = json!(data_keys);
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

/// Like [`copy_backup_reusing`], but every file of the backup is encrypted (`<name>.enc`, see `server::crypt`); only
/// `BACKUP.json` (names, counts and hashes, no log data) stays readable.
///
/// Sealed segments are checked by reading them in the store and encrypted straight from it; the active segment is
/// first copied to `work` (on the data volume), recovered to its last complete block and checked there. Every
/// encrypted file is then decrypted again and must give the same SHA-256 as the plaintext that went in.
///
/// A sealed segment whose entry in `previous` (an earlier encrypted backup of the same store, and its manifest) was
/// made with the active key from a segment of the same length and footer is hard-linked instead, after decrypting
/// it to check that its plaintext SHA-256 is the recorded one.
#[allow(clippy::too_many_arguments)] // independent inputs; a parameter struct would only repeat their names
pub fn copy_backup_encrypted(
    source: &Path,
    destination: &Path,
    snapshot: &Snapshot,
    checkpoint: Option<&[u8]>,
    previous: Option<(&Path, &Value)>,
    manifest: &Value,
    keys: &crate::server::crypt::Keyring,
    work: &Path,
) -> Result<BackupCopy> {
    use crate::server::crypt::SUFFIX;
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
    fs::create_dir(&staging).map_err(at("create staging", &staging))?;
    fs::create_dir_all(work).map_err(at("create work directory", work))?;
    let scratch = work.join(format!("backup-{}", hex(&super::super::new_key()?[..8])));
    let key_id = keys.active_id();
    let result = (|| {
        let segments_dir = staging.join("segments");
        fs::create_dir(&segments_dir).map_err(at("create", &segments_dir))?;
        let metadata = staging.join(format!("STORE.json{SUFFIX}"));
        let plain = keys
            .encrypt_file(&source.join("STORE.json"), &metadata)
            .map_err(at("encrypt", &metadata))?;
        if keys.check_file(&metadata).map_err(at("check", &metadata))? != plain {
            return Err(invalid(
                "encrypted STORE.json did not decrypt to its plaintext",
            ));
        }
        if let Some(checkpoint) = checkpoint {
            let path = staging.join(format!("INGEST-CHECKPOINT.json{SUFFIX}"));
            let plain = keys
                .encrypt_bytes_to(checkpoint, &path)
                .map_err(at("encrypt", &path))?;
            if keys.check_file(&path).map_err(at("check", &path))? != plain {
                return Err(invalid(
                    "encrypted checkpoint did not decrypt to its plaintext",
                ));
            }
        }
        let data_keys = copy_data_keys(source, &staging)?;
        let earlier: HashMap<String, &Value> = previous
            .and_then(|(_, manifest)| manifest["segments"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((entry["file"].as_str()?.to_owned(), entry)))
            .collect();
        let mut copy = BackupCopy {
            records: 0,
            bytes: 0,
            reused_bytes: 0,
            files: Vec::new(),
        };
        let mut scanner = Scanner::default();
        for segment in &snapshot.segments {
            let name = segment
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let path = segments_dir.join(format!("{name}{SUFFIX}"));
            let length = match &segment.remote {
                Some(remote) => remote.bytes,
                None if segment.sealed => fs::metadata(&segment.path)?.len(),
                None => segment.length,
            };
            let mut entry = None;
            if segment.sealed
                && let (Some((previous, _)), Some(old)) = (previous, earlier.get(&name))
                && old["key_id"] == key_id.as_str()
                && old["plain_bytes"].as_u64() == Some(length)
                && old["footer_crc"].as_u64() == Some(u64::from(segment.footer_crc))
                && old["records"].as_u64().is_some()
                && fs::hard_link(
                    previous.join("segments").join(format!("{name}{SUFFIX}")),
                    &path,
                )
                .is_ok()
            {
                match keys.check_file(&path) {
                    Ok(digest)
                        if digest.bytes == length
                            && old["plain_sha256"] == digest.sha256.as_str() =>
                    {
                        let mut reused = (*old).clone();
                        reused["reused"] = json!(true);
                        entry = Some(reused);
                    }
                    _ => fs::remove_file(&path).map_err(at("remove", &path))?,
                }
            }
            let entry = match entry {
                Some(entry) => entry,
                None => {
                    let (plain, records) = if segment.sealed {
                        let local = segment.local_copy()?;
                        let checked = recover_segment(
                            &*local,
                            false,
                            &mut scanner,
                            &mut HashMap::new(),
                            None,
                        )
                        .map_err(at("read", &*local))?;
                        let mut output = io::BufWriter::new(
                            OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(&path)
                                .map_err(at("create", &path))?,
                        );
                        let mut input =
                            File::open(&*local).map_err(at("open", &*local))?;
                        let digest = keys
                            .encrypt(&mut (&mut input).take(length), &mut output)
                            .map_err(at("encrypt", &path))?;
                        drop(input);
                        output
                            .into_inner()
                            .map_err(|error| error.into_error())
                            .and_then(|file| file.sync_all())
                            .map_err(at("flush", &path))?;
                        if digest.bytes != length {
                            return Err(invalid(
                                "backup source changed before encryption finished",
                            ));
                        }
                        (digest, checked.records())
                    } else {
                        let mut output = OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .open(&scratch)
                            .map_err(at("create", &scratch))?;
                        let mut input =
                            File::open(&segment.path).map_err(at("open", &segment.path))?;
                        if io::copy(&mut (&mut input).take(length), &mut output)
                            .map_err(at("copy to", &scratch))?
                            != length
                        {
                            return Err(invalid("backup source changed before copy finished"));
                        }
                        drop(input);
                        output.sync_all().map_err(at("flush", &scratch))?;
                        drop(output);
                        recover_segment(&scratch, true, &mut scanner, &mut HashMap::new(), None)
                            .map_err(at("seal", &scratch))?;
                        let checked = recover_segment(
                            &scratch,
                            false,
                            &mut scanner,
                            &mut HashMap::new(),
                            None,
                        )
                        .map_err(at("read", &scratch))?;
                        let digest = keys
                            .encrypt_file(&scratch, &path)
                            .map_err(at("encrypt", &path))?;
                        fs::remove_file(&scratch).map_err(at("remove", &scratch))?;
                        (digest, checked.records())
                    };
                    if keys.check_file(&path).map_err(at("check", &path))? != plain {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("encrypted {name} did not decrypt to its plaintext"),
                        ));
                    }
                    json!({
                        "file": name, "bytes": fs::metadata(&path)?.len(), "sha256": sha256_file(&path)?,
                        "records": records, "sealed": segment.sealed, "reused": false, "key_id": key_id,
                        "plain_bytes": plain.bytes, "plain_sha256": plain.sha256,
                        "footer_crc": if segment.sealed { json!(segment.footer_crc) } else { Value::Null },
                    })
                }
            };
            let bytes = entry["bytes"].as_u64().unwrap_or_default();
            copy.records += entry["records"].as_u64().unwrap_or_default();
            copy.bytes += bytes;
            if entry["reused"] == true {
                copy.reused_bytes += bytes;
            }
            copy.files.push(entry);
        }
        let mut document = manifest.clone();
        document["records"] = json!(copy.records);
        document["bytes"] = json!(copy.bytes);
        document["reused_bytes"] = json!(copy.reused_bytes);
        document["checkpoint"] = json!(checkpoint.is_some());
        document["data_keys"] = json!(data_keys);
        document["encryption"] =
            json!({"algorithm": crate::server::crypt::ALGORITHM, "key_id": key_id});
        document["segments"] = json!(copy.files);
        let bytes = serde_json::to_vec_pretty(&document)?;
        let manifest_path = staging.join("BACKUP.json");
        let mut output = File::create(&manifest_path).map_err(at("create", &manifest_path))?;
        output
            .write_all(&bytes)
            .and_then(|()| output.sync_all())
            .map_err(at("write", &manifest_path))?;
        drop(output);
        // The same manifest under the backup's key: whoever can write where backups are kept, but has no key,
        // cannot change names, counts or hashes (and so cannot swap, drop or replace encrypted files) unnoticed.
        let authenticated = staging.join(crate::server::backups::AUTHENTICATED_MANIFEST);
        keys.encrypt_bytes_to(&bytes, &authenticated)
            .map_err(at("encrypt", &authenticated))?;
        sync_dir(&segments_dir).map_err(at("sync", &segments_dir))?;
        sync_dir(&staging).map_err(at("sync", &staging))?;
        if destination.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "backup destination already exists",
            ));
        }
        fs::rename(&staging, &destination).map_err(at("rename", &staging))?;
        sync_dir(parent).map_err(at("sync", parent))?;
        Ok(copy)
    })();
    let _ = fs::remove_file(&scratch);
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

/// Adds what was being done, and to which path, to an error. It reaches only the server's log: the API answers a
/// storage error with a generic message.
fn at<'a>(step: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> io::Error + 'a {
    move |error| io::Error::new(error.kind(), format!("{step} {}: {error}", path.display()))
}
