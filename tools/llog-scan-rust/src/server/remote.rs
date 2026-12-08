//! Remote copies of backups and retention archives on S3-compatible storage (ADR-0016, first step).
//!
//! Layout under the configured prefix, one directory per namespace (`/` in its name becomes `~`):
//!
//! - `<ns>/objects/<sha256>`: the content of a backup file (encrypted when the backup is), stored once however many
//!   backups contain it;
//! - `<ns>/backups/<backup>/FILES.json`: the backup's files, each with its path, size and SHA-256;
//! - `<ns>/backups/<backup>/BACKUP.json`: the backup's manifest, uploaded last. A backup without it is incomplete
//!   and is neither listed nor restored;
//! - `<ns>/archive/...`: segments archived by retention, under their own names.
//!
//! Local backups are uploaded by the next backup of their namespace if an upload failed, so a failed upload is caught
//! up by the job's retry. Old remote backups are removed by the same `keep` as local ones; objects no backup refers
//! to are deleted once they are older than a grace period (24 hours by default), which protects an upload running
//! elsewhere at the same time.
use super::{
    ApiError, ApiResult, Server, backups, control, hex, new_key, now_nanos, s3, store, time_text,
};
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, BufWriter},
    path::{Path, PathBuf},
};

const FILES: &str = "FILES.json";
const MANIFEST: &str = "BACKUP.json";

/// The remote backup target of a server.
pub struct Target {
    pub s3: s3::Remote,
    /// Unreferenced objects younger than this many seconds are kept.
    pub sweep_grace: i64,
}

impl Target {
    /// Builds the target from `s3://bucket/prefix` and the environment: `LATTICELOG_S3_ENDPOINT`,
    /// `LATTICELOG_S3_REGION` (or `AWS_REGION`, default `us-east-1`), `LATTICELOG_S3_PATH_STYLE` (`1`/`0`),
    /// `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `LATTICELOG_S3_SWEEP_GRACE` (a duration).
    pub fn from_env(target: &str) -> io::Result<Self> {
        let var = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
        let region = var("LATTICELOG_S3_REGION")
            .or_else(|| var("AWS_REGION"))
            .unwrap_or_else(|| "us-east-1".into());
        let path_style = match var("LATTICELOG_S3_PATH_STYLE").as_deref() {
            None => None,
            Some("1" | "true") => Some(true),
            Some("0" | "false") => Some(false),
            Some(_) => {
                return Err(io::Error::other("LATTICELOG_S3_PATH_STYLE must be 1 or 0"));
            }
        };
        let sweep_grace = match var("LATTICELOG_S3_SWEEP_GRACE") {
            Some(text) => {
                control::duration(&text).ok_or_else(|| {
                    io::Error::other("LATTICELOG_S3_SWEEP_GRACE must be a duration such as 24h")
                })? / 1_000_000_000
            }
            None => 24 * 3600,
        };
        let s3 = s3::Remote::new(
            target,
            var("LATTICELOG_S3_ENDPOINT").as_deref(),
            &region,
            path_style,
            s3::Credentials {
                access_key: var("AWS_ACCESS_KEY_ID").unwrap_or_default(),
                secret_key: var("AWS_SECRET_ACCESS_KEY").unwrap_or_default(),
                session_token: var("AWS_SESSION_TOKEN"),
            },
        )?;
        Ok(Self { s3, sweep_grace })
    }

    fn ns_key(&self, ns: &str, path: &str) -> String {
        self.s3.key(&format!("{}/{path}", ns.replace('/', "~")))
    }

    fn object_key(&self, ns: &str, sha256: &str) -> String {
        self.ns_key(ns, &format!("objects/{sha256}"))
    }

    fn backup_key(&self, ns: &str, backup: &str, file: &str) -> String {
        self.ns_key(ns, &format!("backups/{backup}/{file}"))
    }

    pub fn describe(&self) -> Value {
        json!({"target": self.s3.target(), "location": self.s3.describe(), "sweep_grace_seconds": self.sweep_grace})
    }
}

/// A failure of the remote storage, for the API.
pub fn remote_error(error: io::Error) -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "remote_backup_failed",
        error.to_string(),
    )
}

/// Names of the complete remote backups of a namespace, oldest first.
pub fn list(target: &Target, ns: &str) -> io::Result<Vec<String>> {
    let prefix = target.ns_key(ns, "backups/");
    let mut names: Vec<String> = target
        .s3
        .list(&prefix)?
        .into_iter()
        .filter_map(|object| {
            object
                .key
                .strip_prefix(&prefix)?
                .strip_suffix(&format!("/{MANIFEST}"))
                .filter(|name| !name.contains('/'))
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    Ok(names)
}

/// The files of a local backup directory, as paths relative to it, without the manifest.
fn backup_files(dir: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_dir() {
            for inner in fs::read_dir(entry.path())? {
                let inner = inner?;
                files.push(format!("{name}/{}", inner.file_name().to_string_lossy()));
            }
        } else if name != MANIFEST {
            files.push(name);
        }
    }
    files.sort();
    Ok(files)
}

/// Uploads one local backup: objects first (skipping those already there), then `FILES.json`, then the manifest.
fn upload(
    target: &Target,
    ns: &str,
    name: &str,
    dir: &Path,
    manifest: &Value,
) -> io::Result<(u64, u64)> {
    let known: std::collections::HashMap<String, &Value> = manifest["segments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let file = entry["file"].as_str()?;
            let stored = if manifest["encryption"].is_object() {
                format!("segments/{file}{}", super::crypt::SUFFIX)
            } else {
                format!("segments/{file}")
            };
            Some((stored, entry))
        })
        .collect();
    let (mut uploaded, mut reused) = (0, 0);
    let mut listing = Vec::new();
    for path in backup_files(dir)? {
        let local = dir.join(&path);
        let bytes = fs::metadata(&local)?.len();
        let sha256 = match known.get(&path).and_then(|entry| entry["sha256"].as_str()) {
            Some(sha256) => sha256.to_owned(),
            None => store::sha256_file(&local)?,
        };
        let key = target.object_key(ns, &sha256);
        if target.s3.head(&key)? == Some(bytes) {
            reused += bytes;
        } else {
            target.s3.put_file(&key, &local, &sha256)?;
            if target.s3.head(&key)? != Some(bytes) {
                return Err(io::Error::other(format!(
                    "{key} has the wrong size after its upload"
                )));
            }
            uploaded += bytes;
        }
        listing.push(json!({"path": path, "sha256": sha256, "bytes": bytes}));
    }
    let files = json!({"format": "latticelog.remote-backup.v1", "namespace": ns, "backup": name, "files": listing});
    target.s3.put_bytes(
        &target.backup_key(ns, name, FILES),
        &serde_json::to_vec_pretty(&files)?,
    )?;
    target.s3.put_bytes(
        &target.backup_key(ns, name, MANIFEST),
        &serde_json::to_vec_pretty(manifest)?,
    )?;
    Ok((uploaded, reused))
}

/// Uploads the local backups of `ns` that are not complete remotely, removes remote backups beyond `keep` (newest
/// kept), and deletes objects no remaining backup refers to. Runs under the namespace's administrative lock.
pub fn sync(server: &Server, target: &Target, ns: &str, keep: Option<usize>) -> io::Result<Value> {
    let root = server
        .backup_dir
        .clone()
        .ok_or_else(|| io::Error::other("no backup directory"))?;
    let mut remote: Vec<String> = list(target, ns)?;
    let present: HashSet<String> = remote.iter().cloned().collect();
    let (mut uploaded_bytes, mut reused_bytes) = (0, 0);
    let mut uploaded = Vec::new();
    for (name, path, manifest) in backups::list(&root, ns)? {
        if present.contains(&name) || !manifest.is_object() {
            continue;
        }
        let (sent, skipped) = upload(target, ns, &name, &path, &manifest)?;
        uploaded_bytes += sent;
        reused_bytes += skipped;
        uploaded.push(name.clone());
        remote.push(name);
    }
    remote.sort();
    let mut pruned = Vec::new();
    if let Some(keep) = keep.filter(|keep| *keep > 0) {
        let excess = remote.len().saturating_sub(keep);
        for name in remote.drain(..excess) {
            // The manifest first: from then on the backup is incomplete and nobody restores it.
            target.s3.delete(&target.backup_key(ns, &name, MANIFEST))?;
            target.s3.delete(&target.backup_key(ns, &name, FILES))?;
            pruned.push(name);
        }
    }
    let swept = sweep(target, ns)?;
    Ok(json!({
        "target": target.s3.target(), "uploaded": uploaded, "uploaded_bytes": uploaded_bytes,
        "reused_bytes": reused_bytes, "remote_backups": remote.len(), "pruned": pruned, "swept_objects": swept,
    }))
}

/// Deletes objects and incomplete backup listings older than the grace period that no complete or recent backup
/// refers to. Returns how many objects were deleted.
fn sweep(target: &Target, ns: &str) -> io::Result<usize> {
    let objects = target.s3.list(&target.ns_key(ns, ""))?;
    let backups_prefix = target.ns_key(ns, "backups/");
    let objects_prefix = target.ns_key(ns, "objects/");
    let oldest_kept = now_nanos() / 1_000_000_000 - target.sweep_grace;
    let old = |object: &s3::Object| object.modified.is_some_and(|time| time < oldest_kept);
    let complete: HashSet<&str> = objects
        .iter()
        .filter_map(|object| {
            object
                .key
                .strip_prefix(&backups_prefix)?
                .strip_suffix(&format!("/{MANIFEST}"))
        })
        .collect();
    let mut referenced = HashSet::new();
    for object in &objects {
        let Some(rest) = object.key.strip_prefix(&backups_prefix) else {
            continue;
        };
        let Some(name) = rest.strip_suffix(&format!("/{FILES}")) else {
            continue;
        };
        if !complete.contains(name) && old(object) {
            // An upload that never finished, or a pruning that stopped halfway.
            target.s3.delete(&object.key)?;
            continue;
        }
        let files: Value = serde_json::from_slice(&target.s3.get_bytes(&object.key)?)?;
        for file in files["files"].as_array().into_iter().flatten() {
            if let Some(sha256) = file["sha256"].as_str() {
                referenced.insert(sha256.to_owned());
            }
        }
    }
    let mut swept = 0;
    for object in &objects {
        if let Some(sha256) = object.key.strip_prefix(&objects_prefix)
            && !referenced.contains(sha256)
            && old(object)
        {
            target.s3.delete(&object.key)?;
            swept += 1;
        }
    }
    Ok(swept)
}

fn files_of(target: &Target, ns: &str, name: &str) -> io::Result<(Value, Vec<u8>)> {
    let manifest = target
        .s3
        .get_bytes(&target.backup_key(ns, name, MANIFEST))
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("remote backup {name} not found or incomplete"),
                )
            } else {
                error
            }
        })?;
    let files: Value =
        serde_json::from_slice(&target.s3.get_bytes(&target.backup_key(ns, name, FILES))?)?;
    Ok((files, manifest))
}

/// A relative path of plain names (`segments/0001.llog`): ASCII letters, digits, `.`, `_` and `-`, no part that is
/// empty, `.` or `..`. Rules out absolute paths, `..`, and on Windows drive prefixes (`C:x`), streams and `\`.
pub fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

fn valid_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Downloads a complete remote backup into `dir`, which must not exist, checking every file's SHA-256 as it arrives.
pub fn download(target: &Target, ns: &str, name: &str, dir: &Path) -> io::Result<()> {
    let (files, manifest) = files_of(target, ns, name)?;
    fs::create_dir(dir)?;
    for file in files["files"].as_array().into_iter().flatten() {
        let path = file["path"].as_str().unwrap_or_default();
        let sha256 = file["sha256"].as_str().unwrap_or_default();
        let declared = file["bytes"].as_u64();
        if !safe_path(path) || !valid_sha256(sha256) || declared.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid entry in {FILES}: {path}"),
            ));
        }
        let local = dir.join(path);
        if let Some(parent) = local.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = BufWriter::new(fs::File::create(&local)?);
        let (bytes, got) = target.s3.get_to(
            &target.object_key(ns, sha256),
            &mut output,
            declared.unwrap_or_default(),
        )?;
        output
            .into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        if got != sha256 || Some(bytes) != file["bytes"].as_u64() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{path} of remote backup {name} does not match its SHA-256"),
            ));
        }
    }
    fs::write(dir.join(MANIFEST), manifest)?;
    Ok(())
}

/// Checks a remote backup without downloading it (every object exists with its size), or with `deep` by downloading
/// every object and comparing its SHA-256.
pub fn verify(target: &Target, ns: &str, name: &str, deep: bool) -> io::Result<Value> {
    let (files, _) = files_of(target, ns, name)?;
    let mut issues = Vec::new();
    let mut total = 0;
    let list = files["files"].as_array().cloned().unwrap_or_default();
    for file in &list {
        let path = file["path"].as_str().unwrap_or_default();
        let sha256 = file["sha256"].as_str().unwrap_or_default();
        if !valid_sha256(sha256) {
            issues.push(json!({"file": path, "message": "invalid SHA-256 in the remote manifest"}));
            continue;
        }
        let key = target.object_key(ns, sha256);
        match target.s3.head(&key)? {
            None => issues.push(json!({"file": path, "message": "missing on the remote"})),
            Some(size) if Some(size) != file["bytes"].as_u64() => {
                issues.push(json!({"file": path, "message": "size differs on the remote"}))
            }
            Some(size) => {
                total += size;
                if deep {
                    let (_, got) = target.s3.get_to(&key, &mut io::sink(), size)?;
                    if got != sha256 {
                        issues.push(
                            json!({"file": path, "message": "SHA-256 differs on the remote"}),
                        );
                    }
                }
            }
        }
    }
    Ok(
        json!({"ok": issues.is_empty(), "backup": name, "files": list.len(), "bytes": total, "deep": deep, "issues": issues}),
    )
}

/// Downloads a remote backup into the server's work directory, runs `then` on it, and removes it.
pub fn with_download<R>(
    server: &Server,
    target: &Target,
    ns: &str,
    name: &str,
    then: impl FnOnce(&Path) -> ApiResult<R>,
) -> ApiResult<R> {
    let work = server.work_dir();
    fs::create_dir_all(&work).map_err(ApiError::storage)?;
    let dir: PathBuf = work.join(format!(
        "remote-{}",
        hex(&new_key().map_err(ApiError::storage)?[..8])
    ));
    let result = download(target, ns, name, &dir)
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                ApiError::new(StatusCode::NOT_FOUND, "backup_not_found", error.to_string())
            }
            _ => remote_error(error),
        })
        .and_then(|()| then(&dir));
    let _ = fs::remove_dir_all(&dir);
    result
}

/// Uploads an archived file (already verified locally) under `<ns>/archive/<path>` and checks its size. A segment,
/// which never changes, is skipped when it is already there with its size; `STORE.json` and `ARCHIVE.jsonl`
/// (`mutable`) are always sent.
pub fn upload_archived(
    target: &Target,
    ns: &str,
    local: &Path,
    path: &str,
    sha256: &str,
    mutable: bool,
) -> io::Result<()> {
    let key = target.ns_key(ns, &format!("archive/{path}"));
    let bytes = fs::metadata(local)?.len();
    if mutable || target.s3.head(&key)? != Some(bytes) {
        target.s3.put_file(&key, local, sha256)?;
        if target.s3.head(&key)? != Some(bytes) {
            return Err(io::Error::other(format!(
                "{key} has the wrong size after its upload"
            )));
        }
    }
    Ok(())
}

/// Writes, reads back and deletes a probe object: checks the endpoint, the credentials and the permissions.
pub fn check(target: &Target) -> io::Result<Value> {
    let key = target
        .s3
        .key(&format!(".latticelog-check-{}", hex(&new_key()?[..8])));
    let body = format!("latticelog remote check {}", time_text(now_nanos()));
    target.s3.put_bytes(&key, body.as_bytes())?;
    let read = target.s3.get_bytes(&key);
    target.s3.delete(&key)?;
    if read? != body.as_bytes() {
        return Err(io::Error::other("the probe object read back differently"));
    }
    Ok(json!({"ok": true, "remote": target.describe()}))
}

/// Maps a remote failure for the API, keeping what was done locally in the message.
pub fn failed(error: io::Error, local_backup: &str) -> ApiError {
    ApiError(
        StatusCode::BAD_GATEWAY,
        json!({"error": "remote_backup_failed", "message": error.to_string(),
               "local_backup": local_backup, "note": "the local backup is complete; the next backup of this namespace uploads it"}),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_paths_stay_inside_the_restore_directory() {
        for good in [
            "STORE.json",
            "segments/00000001-abc.llog.enc",
            "INGEST-CHECKPOINT.json",
        ] {
            assert!(safe_path(good), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "segments/../../x",
            "a//b",
            "./x",
            "C:evil.dll",
            "c:/x",
            "x:stream",
            "a\\b",
            "..\\x",
            "seg ments",
            "é",
        ] {
            assert!(!safe_path(bad), "{bad:?}");
        }
        assert!(valid_sha256(&"a".repeat(64)));
        assert!(
            !valid_sha256(&"A".repeat(64))
                && !valid_sha256(&"../".repeat(21))
                && !valid_sha256("ab")
        );
    }
}
