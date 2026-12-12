//! Backups of a namespace: incremental creation, a retention count, verification, restore and restore drills.
//!
//! A backup is a directory `<backup-dir>/<namespace>/<nanos>-<random>` holding a complete store (`STORE.json`,
//! `INGEST-CHECKPOINT.json`, `segments/`) and a manifest, `BACKUP.json`, with the SHA-256 of every segment. Sealed
//! segments already present in the previous backup are hard links, so every backup is complete by itself: removing
//! one never makes another unrecoverable.
//!
//! With an encryption key (`--encryption-key-file`), every file except `BACKUP.json` is stored encrypted as
//! `<name>.enc` (`crypt`), and so are the segments archived by retention.
use super::{ApiError, ApiResult, Server, crypt, hex, new_key, now_nanos, store, time_text};
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

pub const MANIFEST: &str = "BACKUP.json";
/// `BACKUP.json` encrypted with the backup's key, written by encrypted backups: it authenticates the manifest.
pub const AUTHENTICATED_MANIFEST: &str = "BACKUP.json.enc";

pub fn namespace_dir(root: &Path, ns: &str) -> PathBuf {
    root.join(ns.replace('/', "~"))
}

fn not_configured() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "backup_not_configured",
        "start the server with a backup directory",
    )
}

/// True for a complete backup directory, plain or encrypted.
pub fn is_backup(path: &Path) -> bool {
    path.join("STORE.json").is_file() || path.join(format!("STORE.json{}", crypt::SUFFIX)).is_file()
}

pub fn root(server: &Server) -> ApiResult<PathBuf> {
    server.backup_dir.clone().ok_or_else(not_configured)
}

/// Backups of a namespace, oldest first, as `(name, path, manifest)`. Backups made before manifests existed have
/// `Value::Null` as their manifest.
pub fn list(root: &Path, ns: &str) -> std::io::Result<Vec<(String, PathBuf, Value)>> {
    let dir = namespace_dir(root, ns);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !is_backup(&entry.path()) {
            continue;
        }
        let manifest = fs::read(entry.path().join(MANIFEST))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        out.push((name, entry.path(), manifest));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Backs up one namespace. Runs with the namespace's administrative lock held by the caller.
pub fn create(server: &Server, ns: &str, keep: Option<usize>) -> ApiResult<Value> {
    let root = root(server)?;
    // Under legal hold nothing of the namespace is deleted: backups are made, none is pruned (here or remotely).
    let held = server
        .control
        .read()
        .namespaces
        .get(ns)
        .is_some_and(|config| config.legal_hold);
    let keep = keep.filter(|_| !held);
    let started = Instant::now();
    let namespace = server.open(ns, false)?;
    let target = namespace_dir(&root, ns);
    fs::create_dir_all(&target).map_err(ApiError::storage)?;
    // A backup interrupted by a crash leaves its staging directory; nothing else writes here under this lock.
    for entry in fs::read_dir(&target).map_err(ApiError::storage)?.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(".latticelog-backup-")
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let keys = server.keys.as_deref();
    let previous = list(&root, ns)
        .map_err(ApiError::storage)?
        .into_iter()
        .rev()
        .find(|(_, _, manifest)| {
            manifest["store_id"] == namespace.store_id.as_str()
                && manifest["encryption"].is_object() == keys.is_some()
        })
        .map(|(_, path, manifest)| (path, manifest));
    // Read before the snapshot: sealing a segment saves the cursors, and cursors newer than the copied records
    // would make the restored store acknowledge records it does not hold.
    let store_dir = server.store_path(ns);
    let checkpoint = store::checkpoint_file(&store_dir).map_err(ApiError::storage)?;
    let snapshot = namespace.snapshot();
    let created = now_nanos();
    let name = format!(
        "{created}-{}",
        hex(&new_key().map_err(ApiError::storage)?[..8])
    );
    let manifest = json!({
        "format": "latticelog.backup.v1", "namespace": ns, "store_id": namespace.store_id,
        "created": time_text(created), "last_sequence": snapshot.last.to_string(),
        "previous": previous.as_ref().and_then(|(p, _)| p.file_name()).map(|n| n.to_string_lossy().into_owned()),
    });
    let copy = match keys {
        Some(keys) => store::copy_backup_encrypted(
            &store_dir,
            &target.join(&name),
            &snapshot,
            checkpoint.as_deref(),
            previous
                .as_ref()
                .map(|(path, manifest)| (path.as_path(), manifest)),
            &manifest,
            keys,
            &server.work_dir(),
        ),
        None => store::copy_backup_reusing(
            &store_dir,
            &target.join(&name),
            &snapshot,
            checkpoint.as_deref(),
            previous.as_ref().map(|(path, _)| path.as_path()),
            &manifest,
        ),
    }
    .map_err(ApiError::storage)?;
    let mut removed = Vec::new();
    if let Some(keep) = keep.filter(|keep| *keep > 0) {
        // Only after the new backup is complete and verified; each backup is self-contained (hard links), so
        // removing older ones never affects the ones kept.
        let all = list(&root, ns).map_err(ApiError::storage)?;
        let excess = all.len().saturating_sub(keep);
        for (old, path, _) in all
            .into_iter()
            .take(excess)
            .filter(|(old, ..)| *old != name)
        {
            fs::remove_dir_all(&path).map_err(ApiError::storage)?;
            removed.push(old);
        }
    }
    // Uploads this backup and any earlier one a failed upload left behind; prunes and sweeps the remote copy.
    let remote = match server.remote.as_deref() {
        Some(target) => {
            let synced = super::remote::sync(server, target, ns, keep);
            // The client's error text names the operation, host and S3 code, never credentials.
            server
                .insight
                .uploaded(ns, &name, synced.as_ref().err().map(ToString::to_string));
            Some(synced.map_err(|error| super::remote::failed(error, &name))?)
        }
        None => None,
    };
    Ok(json!({
        "remote": remote, "pruning_skipped": if held { json!("legal_hold") } else { Value::Null },
        "namespace": ns, "backup": name, "segments": snapshot.segments.len(), "records": copy.records,
        "bytes": copy.bytes, "reused_bytes": copy.reused_bytes, "written_bytes": copy.bytes - copy.reused_bytes,
        "verified": true, "issues": [], "removed": removed, "seconds": started.elapsed().as_secs_f64(),
        "encrypted": keys.is_some(), "key_id": keys.map(crypt::Keyring::active_id),
    }))
}

/// Checks a backup: every file of the manifest exists with its size and SHA-256, every segment reads back, and the
/// record count matches.
///
/// An encrypted backup is checked against its manifest without the key. With a key that can read it, every file is
/// also decrypted (authenticating it) and every segment is decrypted into `work`, read back block by block and
/// removed; without one the result says `contents_checked: false`.
pub fn verify(path: &Path, keys: Option<&crypt::Keyring>, work: &Path) -> std::io::Result<Value> {
    let manifest: Value = match fs::read(path.join(MANIFEST)) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(error) => return Err(error),
    };
    // Encrypted live data: the backup's wrapped data keys are checked and registered before its segments are read.
    let early = data_key_issues(path, &manifest);
    let mut result = if manifest["encryption"].is_object() {
        verify_encrypted(path, &manifest, keys, work)?
    } else {
        verify_plain(path, &manifest)?
    };
    if !early.is_empty() {
        result["ok"] = json!(false);
        if let Some(issues) = result["issues"].as_array_mut() {
            issues.splice(0..0, early);
        }
    }
    Ok(result)
}

/// Checks the backup's `KEYS.json` against its manifest and registers its data keys, so encrypted segments read.
fn data_key_issues(path: &Path, manifest: &Value) -> Vec<Value> {
    let file = path.join(super::datakeys::FILE);
    let mut issues = Vec::new();
    match (manifest["data_keys"].as_str(), file.is_file()) {
        (None, false) => return issues,
        (Some(_), false) => {
            issues.push(json!({"file": super::datakeys::FILE, "message": "missing"}));
            return issues;
        }
        (Some(expected), true) => match store::sha256_file(&file) {
            Ok(actual) if actual == expected => {}
            Ok(_) => issues.push(json!({"file": super::datakeys::FILE, "message": "SHA-256 differs from the manifest"})),
            Err(error) => issues.push(json!({"file": super::datakeys::FILE, "message": error.to_string()})),
        },
        (None, true) => {}
    }
    if let Err(error) = super::datakeys::register_copy(path) {
        issues.push(json!({"file": super::datakeys::FILE, "message": format!("data keys cannot be opened: {error}")}));
    }
    issues
}

fn verify_plain(path: &Path, manifest: &Value) -> std::io::Result<Value> {
    let mut issues = Vec::new();
    let segments = path.join("segments");
    if let Some(files) = manifest["segments"].as_array() {
        for file in files {
            let name = file["file"].as_str().unwrap_or_default();
            if !plain_name(name) {
                issues.push(json!({"file": name, "message": "invalid file name in the manifest"}));
                continue;
            }
            let item = segments.join(name);
            match fs::metadata(&item) {
                Ok(meta) if Some(meta.len()) != file["bytes"].as_u64() => {
                    issues.push(json!({"file": name, "message": "size differs from the manifest"}))
                }
                Ok(_) => {
                    if store::sha256_file(&item)? != file["sha256"].as_str().unwrap_or_default() {
                        issues.push(
                            json!({"file": name, "message": "SHA-256 differs from the manifest"}),
                        );
                    }
                }
                Err(_) => issues.push(json!({"file": name, "message": "missing"})),
            }
        }
        let listed = files.len();
        let present = fs::read_dir(&segments)?.count();
        if present != listed {
            issues.push(
                json!({"message": format!("{present} segment files, the manifest lists {listed}")}),
            );
        }
    } else {
        issues.push(json!({"message": "no manifest (backup made before 0.4); only the segments were checked"}));
    }
    let (records, problems) = store::verify_segments_dir(&segments)?;
    issues.extend(problems);
    if let Some(expected) = manifest["records"].as_u64()
        && expected != records
    {
        issues.push(
            json!({"message": format!("{records} records read, the manifest says {expected}")}),
        );
    }
    Ok(json!({"ok": issues.is_empty(), "records": records, "issues": issues, "encrypted": false}))
}

fn verify_encrypted(
    path: &Path,
    manifest: &Value,
    keys: Option<&crypt::Keyring>,
    work: &Path,
) -> std::io::Result<Value> {
    let key_id = manifest["encryption"]["key_id"]
        .as_str()
        .unwrap_or_default();
    let keys = keys.filter(|keys| keys.has(key_id));
    let mut issues = Vec::new();
    let segments = path.join("segments");
    let files = manifest["segments"].as_array().cloned().unwrap_or_default();
    let scratch = work.join(format!("verify-{}", hex(&new_key()?[..8])));
    if keys.is_some() {
        fs::create_dir_all(work)?;
    }
    let mut records = 0;
    for file in &files {
        let name = file["file"].as_str().unwrap_or_default();
        if !plain_name(name) {
            issues.push(json!({"file": name, "message": "invalid file name in the manifest"}));
            continue;
        }
        let item = segments.join(format!("{name}{}", crypt::SUFFIX));
        match fs::metadata(&item) {
            Ok(meta) if Some(meta.len()) != file["bytes"].as_u64() => {
                issues.push(json!({"file": name, "message": "size differs from the manifest"}));
                continue;
            }
            Ok(_) => {
                if store::sha256_file(&item)? != file["sha256"].as_str().unwrap_or_default() {
                    issues.push(
                        json!({"file": name, "message": "SHA-256 differs from the manifest"}),
                    );
                    continue;
                }
            }
            Err(_) => {
                issues.push(json!({"file": name, "message": "missing"}));
                continue;
            }
        }
        let Some(keys) = keys else {
            records += file["records"].as_u64().unwrap_or_default();
            continue;
        };
        let decrypted = keys.decrypt_file(&item, &scratch);
        match decrypted {
            Ok(digest) if file["plain_sha256"] != digest.sha256.as_str() => issues.push(
                json!({"file": name, "message": "decrypted SHA-256 differs from the manifest"}),
            ),
            Ok(_) => {
                let (_, read, problems) = store::verify_file(&scratch);
                records += read;
                issues.extend(
                    problems
                        .into_iter()
                        .map(|problem| json!({"file": name, "message": problem})),
                );
            }
            Err(error) => issues.push(json!({"file": name, "message": error.to_string()})),
        }
        let _ = fs::remove_file(&scratch);
    }
    let present = fs::read_dir(&segments)?.count();
    if present != files.len() {
        issues.push(json!({"message": format!("{present} segment files, the manifest lists {}", files.len())}));
    }
    let mut authenticated = false;
    if let Some(keys) = keys {
        // The manifest itself: its encrypted copy must decrypt to exactly the plaintext one.
        let mut copy = Vec::new();
        match fs::File::open(path.join(AUTHENTICATED_MANIFEST)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => issues.push(json!({
                "file": MANIFEST,
                "message": format!("{AUTHENTICATED_MANIFEST} is missing: the manifest cannot be authenticated"),
            })),
            Err(error) => return Err(error),
            Ok(file) => match keys.decrypt(&mut std::io::BufReader::new(file), &mut copy) {
                Err(error) => issues.push(json!({"file": AUTHENTICATED_MANIFEST, "message": error.to_string()})),
                Ok(_) if copy != fs::read(path.join(MANIFEST))? => issues.push(json!({
                    "file": MANIFEST,
                    "message": "differs from its authenticated copy: the manifest was changed",
                })),
                Ok(_) => authenticated = true,
            },
        }
        for name in ["STORE.json", "INGEST-CHECKPOINT.json"] {
            let item = path.join(format!("{name}{}", crypt::SUFFIX));
            if item.exists()
                && let Err(error) = keys.check_file(&item)
            {
                issues.push(json!({"file": name, "message": error.to_string()}));
            }
        }
    }
    if let Some(expected) = manifest["records"].as_u64()
        && expected != records
        && issues.is_empty()
    {
        issues.push(
            json!({"message": format!("{records} records read, the manifest says {expected}")}),
        );
    }
    let mut result = json!({
        "ok": issues.is_empty(), "records": records, "issues": issues, "encrypted": true, "key_id": key_id,
        "contents_checked": keys.is_some(), "manifest_authenticated": authenticated,
    });
    if keys.is_none() {
        result["note"] = json!(
            "the key that encrypted this backup is not loaded: sizes and SHA-256 were checked, the contents were not decrypted"
        );
    }
    Ok(result)
}

/// Copies a backup directory, decrypting `*.enc` files with `keys`, leaving out the manifest.
fn copy_tree(from: &Path, to: &Path, keys: Option<&crypt::Keyring>) -> std::io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == MANIFEST || name == AUTHENTICATED_MANIFEST {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to.join(&name), keys)?;
            continue;
        }
        let text = name.to_string_lossy();
        match (text.strip_suffix(crypt::SUFFIX), keys) {
            (Some(plain), Some(keys)) => {
                keys.decrypt_file(&entry.path(), &to.join(plain))?;
            }
            (Some(_), None) => {
                return Err(std::io::Error::other(
                    "the backup is encrypted and no key is loaded",
                ));
            }
            (None, _) => {
                let target = to.join(&name);
                fs::copy(entry.path(), &target)?;
                sync_file(&target)?;
            }
        }
    }
    store::sync_dir(to)
}

/// What a restore accepts besides a backup that verifies.
#[derive(Clone, Copy, Default)]
pub struct Expect<'a> {
    /// The namespace the backup must have been taken of, when the caller knows it.
    pub namespace: Option<&'a str>,
    /// On a server with encryption keys, restore a backup that is not encrypted (its manifest is not authenticated).
    pub allow_plaintext: bool,
}

/// Copies a verified backup into `target` (which must not exist) through a staging directory, so a crash never
/// leaves a half-restored store under the final name. An encrypted backup needs the key that encrypted it.
pub fn restore_into(
    backup: &Path,
    target: &Path,
    keys: Option<&crypt::Keyring>,
    work: &Path,
    expect: Expect,
) -> ApiResult<Value> {
    let check = verify(backup, keys, work).map_err(ApiError::storage)?;
    if keys.is_some() && check["encrypted"] != true && !expect.allow_plaintext {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "plaintext_backup",
            "this server encrypts its backups and this one is not encrypted, so its manifest cannot be authenticated; \
             restore it with allow_plaintext=true (--allow-plaintext) if you know where it comes from",
        ));
    }
    if let Some(expected) = expect.namespace
        && let Ok(bytes) = fs::read(backup.join(MANIFEST))
        && let Some(taken) = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|manifest| manifest["namespace"].as_str().map(str::to_owned))
        && taken != expected
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "backup_invalid",
            format!("this backup was taken of namespace {taken}, not {expected}"),
        ));
    }
    if check["encrypted"] == true && check["contents_checked"] != true {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "encryption_key_missing",
            "the backup is encrypted with a key that is not loaded (--encryption-key-file)",
        ));
    }
    if !check["ok"].as_bool().unwrap_or(false) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            json!({"error": "backup_invalid", "message": "the backup failed verification", "issues": check["issues"]}),
            None,
        ));
    }
    if target.exists() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "namespace_exists",
            "the namespace exists; delete it first (it stays recoverable in the trash)",
        ));
    }
    let parent = target.parent().expect("namespace directory parent");
    let staging = parent.join(format!(
        ".restore-{}",
        hex(&new_key().map_err(ApiError::storage)?[..8])
    ));
    let result = copy_tree(backup, &staging, keys).and_then(|()| {
        fs::rename(&staging, target)?;
        store::sync_dir(parent)
    });
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(ApiError::storage(error));
    }
    Ok(json!({"records": check["records"]}))
}

/// Restores the newest backup of `ns` into a scratch directory, opens it as a store (running crash recovery),
/// compares the records with the manifest and removes it. The time it takes is a measured restore time for this size.
///
/// With `remote`, the newest remote backup is downloaded first (its SHA-256 checked) and the time includes the
/// download.
pub fn restore_test(server: &Server, ns: &str, remote: bool) -> ApiResult<Value> {
    let no_backup = || {
        ApiError::new(
            StatusCode::CONFLICT,
            "no_backup",
            "the namespace has no backup to test",
        )
    };
    if remote {
        let target = server.remote.as_deref().ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "remote_not_configured",
                "start the server with --remote-backup",
            )
        })?;
        let started = Instant::now();
        let name = super::remote::list(target, ns)
            .map_err(super::remote::remote_error)?
            .pop()
            .ok_or_else(no_backup)?;
        let mut result = super::remote::with_download(server, target, ns, &name, |dir| {
            let manifest: Value =
                serde_json::from_slice(&fs::read(dir.join(MANIFEST)).map_err(ApiError::storage)?)
                    .map_err(|error| ApiError::storage(std::io::Error::from(error)))?;
            restore_test_from(server, ns, &name, dir, &manifest)
        })?;
        result["source"] = json!("remote");
        result["restore_seconds"] = json!(started.elapsed().as_secs_f64());
        return Ok(result);
    }
    let root = root(server)?;
    let Some((name, path, manifest)) = list(&root, ns).map_err(ApiError::storage)?.pop() else {
        return Err(no_backup());
    };
    let mut result = restore_test_from(server, ns, &name, &path, &manifest)?;
    result["source"] = json!("local");
    Ok(result)
}

fn restore_test_from(
    server: &Server,
    ns: &str,
    name: &str,
    path: &Path,
    manifest: &Value,
) -> ApiResult<Value> {
    let scratch = server.data.join("ops").join("restore-test");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).map_err(ApiError::storage)?;
    let target = scratch.join("store");
    let started = Instant::now();
    let outcome = (|| {
        // A drill never makes anything live: a backup that is not encrypted is still worth timing.
        restore_into(
            path,
            &target,
            server.keys.as_deref(),
            &server.work_dir(),
            Expect {
                namespace: Some(ns),
                allow_plaintext: true,
            },
        )?;
        let opened =
            store::Store::open(&target, server.storage_options).map_err(ApiError::storage)?;
        let snapshot = opened.catalog.read().expect("catalog lock").clone();
        let records: u64 = snapshot
            .segments
            .iter()
            .map(|segment| segment.records())
            .sum();
        let (verified, issues) = store::verify_snapshot(&snapshot);
        drop(opened);
        Ok::<_, ApiError>((records, verified, issues))
    })();
    let seconds = started.elapsed().as_secs_f64();
    let _ = fs::remove_dir_all(&scratch);
    let (records, verified, issues) = outcome?;
    let expected = manifest["records"].as_u64();
    let ok = issues.is_empty()
        && expected.is_none_or(|expected| expected == records)
        && verified == records;
    let result = json!({
        "namespace": ns, "backup": name, "ok": ok, "records": records, "expected_records": expected,
        "bytes": manifest["bytes"], "restore_seconds": seconds, "issues": issues,
    });
    if ok {
        Ok(result)
    } else {
        Err(ApiError(
            StatusCode::CONFLICT,
            json!({"error": "restore_test_failed", "message": "the restored store differs from its backup", "detail": result}),
            None,
        ))
    }
}

/// Copies sealed segments to `<archive>/<namespace>/` before retention removes them, verified, with one line per
/// segment in `ARCHIVE.jsonl`. Returns the IDs that are safely archived.
///
/// With `keys`, segments and `STORE.json` are stored encrypted (`<name>.enc`); a segment counts as archived once its
/// encrypted copy decrypts to the SHA-256 of the segment in the store.
///
/// With a remote target, the archived files are also uploaded (`<ns>/archive/...`), and a segment only counts as
/// archived once every upload has succeeded.
pub fn archive_segments(
    archive: &Path,
    ns: &str,
    store_dir: &Path,
    segments: &[std::sync::Arc<store::Segment>],
    keys: Option<&crypt::Keyring>,
    remote: Option<&super::remote::Target>,
) -> std::io::Result<std::collections::HashSet<u64>> {
    let done = archive_local(archive, ns, store_dir, segments, keys)?;
    let Some(target) = remote else {
        return Ok(done);
    };
    let dir = namespace_dir(archive, ns);
    let suffix = if keys.is_some() { crypt::SUFFIX } else { "" };
    let mut files = vec![format!("STORE.json{suffix}")];
    for segment in segments.iter().filter(|segment| done.contains(&segment.id)) {
        let name = segment
            .path
            .file_name()
            .expect("segment file name")
            .to_string_lossy();
        files.push(format!("segments/{name}{suffix}"));
    }
    files.push("ARCHIVE.jsonl".into());
    for file in files {
        let local = dir.join(&file);
        let sha256 = store::sha256_file(&local)?;
        let mutable = !file.starts_with("segments/");
        super::remote::upload_archived(target, ns, &local, &file, &sha256, mutable)?;
    }
    Ok(done)
}

fn archive_local(
    archive: &Path,
    ns: &str,
    store_dir: &Path,
    segments: &[std::sync::Arc<store::Segment>],
    keys: Option<&crypt::Keyring>,
) -> std::io::Result<std::collections::HashSet<u64>> {
    use std::io::Write;
    let dir = namespace_dir(archive, ns);
    fs::create_dir_all(dir.join("segments"))?;
    if let Some(keys) = keys {
        return archive_encrypted(&dir, store_dir, segments, keys);
    }
    if !dir.join("STORE.json").exists() {
        fs::copy(store_dir.join("STORE.json"), dir.join("STORE.json"))?;
    }
    let mut done = std::collections::HashSet::new();
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ARCHIVE.jsonl"))?;
    for segment in segments.iter().filter(|segment| segment.sealed) {
        let name = segment.path.file_name().expect("segment file name");
        let target = dir.join("segments").join(name);
        if !target.exists() {
            let staging = dir.join(format!(".{}.partial", name.to_string_lossy()));
            fs::copy(&*segment.local_copy()?, &staging)?;
            sync_file(&staging)?;
            fs::rename(&staging, &target)?;
            store::sync_dir(&dir.join("segments"))?;
        }
        let (_, records, issues) = store::verify_file(&target);
        if !issues.is_empty() || records != segment.records() {
            return Err(std::io::Error::other(format!(
                "archived copy of {} did not verify",
                name.to_string_lossy()
            )));
        }
        let line = json!({
            "time": time_text(now_nanos()), "segment_id": segment.id.to_string(), "file": name.to_string_lossy(),
            "records": records, "sha256": store::sha256_file(&target)?,
        });
        writeln!(log, "{line}")?;
        done.insert(segment.id);
    }
    log.sync_all()?;
    Ok(done)
}

fn archive_encrypted(
    dir: &Path,
    store_dir: &Path,
    segments: &[std::sync::Arc<store::Segment>],
    keys: &crypt::Keyring,
) -> std::io::Result<std::collections::HashSet<u64>> {
    use std::io::Write;
    let metadata = dir.join(format!("STORE.json{}", crypt::SUFFIX));
    if !metadata.exists() {
        let staging = dir.join(".STORE.json.partial");
        let _ = fs::remove_file(&staging);
        keys.encrypt_file(&store_dir.join("STORE.json"), &staging)?;
        fs::rename(&staging, &metadata)?;
    }
    let mut done = std::collections::HashSet::new();
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ARCHIVE.jsonl"))?;
    for segment in segments.iter().filter(|segment| segment.sealed) {
        let name = segment
            .path
            .file_name()
            .expect("segment file name")
            .to_string_lossy()
            .into_owned();
        let local = segment.local_copy()?;
        let (_, records, issues) = store::verify_file(&local);
        if !issues.is_empty() || records != segment.records() {
            return Err(std::io::Error::other(format!(
                "segment {name} did not verify before archiving"
            )));
        }
        let plain = store::sha256_file(&local)?;
        let target = dir
            .join("segments")
            .join(format!("{name}{}", crypt::SUFFIX));
        if !target.exists() {
            let staging = dir.join(format!(".{name}.partial"));
            let _ = fs::remove_file(&staging);
            keys.encrypt_file(&local, &staging)?;
            fs::rename(&staging, &target)?;
            store::sync_dir(&dir.join("segments"))?;
        }
        if keys.check_file(&target)?.sha256 != plain {
            return Err(std::io::Error::other(format!(
                "archived copy of {name} did not verify"
            )));
        }
        let line = json!({
            "time": time_text(now_nanos()), "segment_id": segment.id.to_string(), "file": format!("{name}{}", crypt::SUFFIX),
            "records": records, "sha256": store::sha256_file(&target)?, "plain_sha256": plain,
            "key_id": crypt::file_key_id(&target)?,
        });
        writeln!(log, "{line}")?;
        done.insert(segment.id);
    }
    log.sync_all()?;
    store::sync_dir(dir)?;
    Ok(done)
}

/// A file name a manifest may name: one plain component (see [`super::remote::safe_path`]).
fn plain_name(name: &str) -> bool {
    !name.contains('/') && super::remote::safe_path(name)
}

/// Flushes a file to disk. Windows flushes only through a handle that can write.
fn sync_file(path: &Path) -> std::io::Result<()> {
    fs::OpenOptions::new().write(true).open(path)?.sync_all()
}
