//! Local operations shared by the command-line tools and the HTTP engine.
pub use super::formats::{ExportFormat, ImportFormat, Json};
use super::{
    ApiError, Cursor, Scope, SearchDisplay, cost_document, evidence, exchange, formats, now_nanos,
    parse_time, read,
    reports::{self, Report, ReportQuery},
    search_document, store, walk,
};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Write},
    path::Path,
    time::{Duration, Instant, UNIX_EPOCH},
};

const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct Error {
    pub exit_code: u8,
    message: String,
}

impl Error {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            message: message.into(),
        }
    }

    /// Another process holds what this one needs (a service already running for the data folder).
    pub fn already_running(message: impl Into<String>) -> Self {
        Self {
            exit_code: 6,
            message: message.into(),
        }
    }

    pub fn not_found(message: &str) -> Self {
        Self {
            exit_code: 2,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, writer: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(writer)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        let exit_code = match error.kind() {
            io::ErrorKind::NotFound => 2,
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => 5,
            io::ErrorKind::WouldBlock => 6,
            _ if cfg!(windows) && error.raw_os_error() == Some(32) => 6,
            _ => 10,
        };
        Self {
            exit_code,
            message: error.to_string(),
        }
    }
}

impl From<ApiError> for Error {
    fn from(error: ApiError) -> Self {
        let exit_code = match error.0 {
            StatusCode::BAD_REQUEST => 1,
            StatusCode::NOT_FOUND => 2,
            StatusCode::SERVICE_UNAVAILABLE if error.1["error"] == "query_timeout" => 4,
            _ => 5,
        };
        Self {
            exit_code,
            message: error.1["message"]
                .as_str()
                .unwrap_or("operation failed")
                .into(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Selection {
    pub filter: String,
    pub since: Option<String>,
    pub until: Option<String>,
    pub descending: bool,
    pub show_secrets: bool,
}

impl Selection {
    fn scope(self, reference: i64) -> Result<Scope, Error> {
        let since = parse_time(self.since.as_deref(), reference)?;
        let until = parse_time(self.until.as_deref(), reference)?;
        if since.zip(until).is_some_and(|(since, until)| since > until) {
            return Err(Error::usage("query time window is reversed"));
        }
        Ok(Scope {
            since,
            until,
            descending: self.descending,
            filter: self.filter,
            redact: !self.show_secrets,
        })
    }
}

#[derive(Serialize)]
struct EncodedCursor<'a> {
    version: u8,
    store: &'a str,
    position: &'a Cursor,
}

#[derive(Deserialize)]
struct LocalCursor {
    version: u8,
    store: String,
    position: Cursor,
}

pub enum Evidence<'a> {
    Schema,
    Event(&'a str),
    Overview,
    Errors,
    Context,
    Trace(&'a str),
    Related(&'a str),
    /// Kinds of event seen at most `limit` times in the scope (default 3), the first occurrence of each.
    Rare,
}

#[derive(Serialize, Deserialize)]
pub struct ContextPosition {
    store_id: String,
    watermark: u64,
    after: u64,
}

pub struct ContextCensus {
    stamp: [u8; 32],
    levels: [usize; 25],
}

pub struct ContextPage {
    pub document: Value,
    pub next: Option<ContextPosition>,
    pub census: Option<ContextCensus>,
}

pub struct LocalStore(store::ReadSnapshot);

impl LocalStore {
    #[allow(clippy::too_many_arguments)] // independent inputs; a parameter struct would only repeat their names
    pub fn context_page(
        &self,
        selection: Selection,
        reference: i64,
        previous: Option<&ContextPosition>,
        census: Option<&ContextCensus>,
        budget: usize,
        trace: bool,
        groups: usize,
        delivered: Option<&std::collections::BTreeSet<u64>>,
    ) -> Result<ContextPage, Error> {
        let mut cursor = self.cursor(selection, reference)?;
        if let Some(previous) = previous {
            if previous.store_id != self.store_id()
                || previous.after > previous.watermark
                || previous.watermark > self.last_sequence()
            {
                return Err(Error::usage(
                    "context continuation does not match the store snapshot",
                ));
            }
            cursor.watermark = previous.watermark;
            cursor.after = previous.after;
        }
        let stamp = self.census_stamp(&cursor);
        let cached = census.filter(|cached| previous.is_some() && stamp == Some(cached.stamp));
        let read = |levels| {
            reports::context_page(
                self.store_id(),
                &self.0.snapshot,
                &cursor,
                budget,
                trace,
                groups,
                levels,
                delivered,
            )
        };
        let (mut document, mut after, mut levels) = read(cached.map(|cached| cached.levels))?;
        let stable = (cached.is_some() || (after.is_some() && levels.is_some()))
            && stamp.is_some()
            && stamp == self.census_stamp(&cursor);
        if cached.is_some() && !stable {
            (document, after, levels) = read(None)?;
        }
        if self.partial() {
            document["coverage"]["partial_results"] = json!(true);
            document["coverage"]["partial_reason"] = json!("store integrity issues; run verify");
            document["coverage"]["exhaustive"] = json!("no");
            document["coverage"]["matched_events"] = json!("unknown (partial scan)");
            document["summary"]
                .as_object_mut()
                .unwrap()
                .remove("total_events");
        }
        let next = after.map(|after| ContextPosition {
            store_id: self.store_id().into(),
            watermark: cursor.watermark,
            after,
        });
        let census = if next.is_some() && stable {
            stamp
                .zip(levels)
                .map(|(stamp, levels)| ContextCensus { stamp, levels })
        } else {
            None
        };
        Ok(ContextPage {
            document,
            next,
            census,
        })
    }

    fn census_stamp(&self, cursor: &Cursor) -> Option<[u8; 32]> {
        if self.partial() {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&(self.store_id(), cursor.watermark, &cursor.scope)).ok()?);
        // Appends in new segments above the watermark cannot change this census.
        for segment in &self.0.snapshot.segments {
            if segment
                .blocks
                .iter()
                .find(|block| block.kind == 3)
                .is_none_or(|block| block.first > cursor.watermark)
            {
                continue;
            }
            let path = segment.path.as_os_str().as_encoded_bytes();
            hash.update(path.len().to_le_bytes());
            hash.update(path);
            hash.update(segment.id.to_le_bytes());
            hash.update([u8::from(segment.sealed)]);
            let metadata = fs::metadata(&segment.path).ok()?;
            hash.update(metadata.len().to_le_bytes());
            hash.update(
                metadata
                    .modified()
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_nanos()
                    .to_le_bytes(),
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                hash.update(metadata.dev().to_le_bytes());
                hash.update(metadata.ino().to_le_bytes());
                hash.update(metadata.ctime().to_le_bytes());
                hash.update(metadata.ctime_nsec().to_le_bytes());
            }
            #[cfg(windows)]
            hash.update(
                metadata
                    .created()
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_nanos()
                    .to_le_bytes(),
            );
        }
        Some(hash.finalize().into())
    }

    pub fn open(path: &Path) -> Result<Self, Error> {
        Ok(Self(store::ReadSnapshot::open(path, true)?))
    }

    pub fn catalog(&self) -> Value {
        json!({"store_id": self.0.store_id, "segments": self.0.snapshot.segments.iter()
            .map(|segment| segment.describe()).collect::<Vec<_>>(),
            "issues": self.0.issues, "manifest_problems": self.0.manifest_problems})
    }

    pub fn partial(&self) -> bool {
        !self.0.issues.is_empty() || !self.0.manifest_problems.is_empty()
    }

    pub fn store_id(&self) -> &str {
        &self.0.store_id
    }

    pub fn last_sequence(&self) -> u64 {
        self.0.snapshot.last
    }

    pub fn read_after(
        &self,
        mut selection: Selection,
        sequence: u64,
        mut output: impl FnMut(Value) -> io::Result<()>,
    ) -> Result<bool, Error> {
        selection.descending = false;
        let mut cursor = self.cursor(selection, now_nanos())?;
        cursor.after = sequence;
        let mut write_error = None;
        let stats = walk(&self.0.snapshot, &cursor, TIMEOUT, |block, row, segment| {
            let value = block.friendly(
                row,
                self.store_id(),
                &segment.schemas,
                &segment.contexts,
                cursor.scope.redact,
            )?;
            if let Err(error) = output(value) {
                write_error = Some(error);
                return Ok(false);
            }
            Ok(true)
        })?;
        if let Some(error) = write_error {
            return Err(error.into());
        }
        Ok(stats.partial.is_some() || self.partial())
    }

    fn cursor(&self, selection: Selection, reference: i64) -> Result<Cursor, Error> {
        let scope = selection.scope(reference)?;
        let after = if scope.descending { u64::MAX } else { 0 };
        Ok(Cursor {
            scope,
            after,
            watermark: self.0.snapshot.last,
            reference_time: reference,
            expiration: 0,
        })
    }

    pub fn start_cursor(&self, selection: Selection, reference: i64) -> Result<String, Error> {
        Ok(self.encode_cursor(&self.cursor(selection, reference)?))
    }

    pub fn cursor_after(&self, cursor: &str, sequence: u64) -> Result<String, Error> {
        let mut position = self.decode_cursor(cursor)?;
        if sequence > position.watermark {
            return Err(Error::usage("cursor position is outside its snapshot"));
        }
        position.after = sequence;
        Ok(self.encode_cursor(&position))
    }

    fn encode_cursor(&self, position: &Cursor) -> String {
        URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&EncodedCursor {
                version: 1,
                store: &self.0.store_id,
                position,
            })
            .expect("serializable local cursor"),
        )
    }

    fn decode_cursor(&self, encoded: &str) -> Result<Cursor, Error> {
        if encoded.len() > 65_536 {
            return Err(Error::usage("invalid query cursor"));
        }
        let decoded = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| Error::usage("invalid query cursor"))?;
        let cursor: LocalCursor =
            serde_json::from_slice(&decoded).map_err(|_| Error::usage("invalid query cursor"))?;
        if cursor.version != 1 || cursor.store != self.0.store_id {
            return Err(Error::usage(
                "cursor belongs to a different store or version",
            ));
        }
        Ok(cursor.position)
    }

    pub fn query(
        &self,
        selection: Selection,
        cursor: Option<&str>,
        limit: usize,
        explain: bool,
        use_index: bool,
    ) -> Result<Value, Error> {
        let previous = cursor
            .map(|encoded| self.decode_cursor(encoded))
            .transpose()?;
        let reference = previous
            .as_ref()
            .map_or_else(now_nanos, |cursor| cursor.reference_time);
        let initial = self.cursor(selection, reference)?;
        if previous
            .as_ref()
            .is_some_and(|cursor| cursor.scope != initial.scope)
        {
            return Err(Error::usage("cursor belongs to a different query"));
        }
        let mut result = search_document(
            &self.0.snapshot,
            &self.0.store_id,
            previous.unwrap_or(initial),
            SearchDisplay {
                limit: limit.clamp(1, 10_000),
                timeout: TIMEOUT,
                explain,
                use_index,
            },
            |position| self.encode_cursor(position),
        )?;
        let coverage = &mut result["coverage"];
        coverage["storage_issues"] = json!(self.0.issues.len() + self.0.manifest_problems.len());
        if self.partial() {
            coverage["partial_results"] = json!(true);
            coverage["partial_reason"] = json!("store integrity issues; run verify");
        }
        if explain && !use_index {
            result["plan"] = json!(
                "Read candidate sequence ranges and evaluate the complete predicate without index pruning."
            );
        }
        Ok(result)
    }

    /// What a query would read, without reading a record block (`latticelog.cost.v1`).
    pub fn cost(&self, selection: Selection) -> Result<Value, Error> {
        let cursor = self.cursor(selection, now_nanos())?;
        let mut document = cost_document(&self.0.snapshot, &self.0.store_id, cursor, TIMEOUT)?;
        if self.partial() {
            document["estimate"]["partial_reason"] = json!("store integrity issues; run verify");
        }
        Ok(document)
    }

    pub fn stats(
        &self,
        selection: Selection,
        by: Option<&str>,
        bucket: Option<&str>,
        top: usize,
    ) -> Result<Value, Error> {
        let reference = now_nanos();
        let bucket = read::bucket_width(bucket, reference)?;
        let default = if bucket.is_some() { "time" } else { "event" };
        let mut result = read::stats_document(
            &self.0.snapshot,
            selection.scope(reference)?,
            by.unwrap_or(default),
            bucket,
            top.clamp(1, 1_000),
            TIMEOUT,
            reference,
        )?;
        if self.partial() {
            result["partial"] = json!(true);
        }
        Ok(result)
    }

    pub fn evidence(
        &self,
        kind: Evidence<'_>,
        scope: Selection,
        limit: Option<usize>,
        top: Option<usize>,
        budget_bytes: Option<usize>,
    ) -> Result<Value, Error> {
        let store = &self.0.store_id;
        let snapshot = &self.0.snapshot;
        let options = ReportQuery {
            since: scope.since,
            until: scope.until,
            filter: scope.filter,
            order: scope.descending.then(|| "desc".into()),
            top,
            limit,
            budget_bytes,
            ..ReportQuery::default()
        };
        let mut document = match kind {
            Evidence::Schema => evidence::schema_document(store, snapshot)?,
            Evidence::Event(reference) => {
                evidence::event_document(store, snapshot, self.sequence(reference)?, TIMEOUT)?
            }
            other => {
                let report = match other {
                    Evidence::Overview => Report::Overview,
                    Evidence::Errors => Report::Errors,
                    Evidence::Context => Report::Context,
                    Evidence::Rare => Report::Rare,
                    Evidence::Trace(id) => {
                        if id.len() != 32
                            || !id.bytes().all(|b| b.is_ascii_hexdigit())
                            || id.bytes().all(|b| b == b'0')
                        {
                            return Err(Error::usage(
                                "trace ID must be 32 nonzero hexadecimal digits",
                            ));
                        }
                        Report::Trace(id.to_ascii_lowercase())
                    }
                    Evidence::Related(reference) => Report::Related(self.sequence(reference)?),
                    _ => unreachable!(),
                };
                reports::report_document(store, snapshot, options, report)?
            }
        };
        if self.partial() {
            document["coverage"]["partial_results"] = json!(true);
            document["coverage"]["exhaustive"] = json!("no");
        }
        Ok(document)
    }

    fn sequence(&self, reference: &str) -> Result<u64, Error> {
        if let Some(reference) = reference.strip_prefix("llog://") {
            let (store, value) = reference
                .split_once("/e/")
                .ok_or_else(|| Error::usage("invalid event reference"))?;
            if store != self.0.store_id {
                return Err(Error::not_found("event reference belongs to another store"));
            }
            return Ok(evidence::sequence(value)?);
        }
        Ok(evidence::sequence(reference)?)
    }

    pub fn export(&self, selection: Selection, output: &mut impl Write) -> Result<bool, Error> {
        let cursor = self.cursor(selection, now_nanos())?;
        let mut export = exchange::Export::new(&self.0.store_id)?;
        let mut write_error = None;
        let stats = walk(&self.0.snapshot, &cursor, TIMEOUT, |block, row, segment| {
            export.write(block, row, segment)?;
            if export.content.len() >= 64 * 1024 {
                if let Err(error) = output.write_all(&export.content) {
                    write_error = Some(error);
                    return Ok(false);
                }
                export.content.clear();
            }
            Ok(true)
        })?;
        if let Some(error) = write_error {
            return Err(error.into());
        }
        output.write_all(&export.content)?;
        output.flush()?;
        Ok(stats.partial.is_some() || self.partial())
    }

    /// Exports as OTLP/JSON or the original raw bytes. Returns whether results are partial, the record
    /// count and the fidelity report.
    pub fn export_format(
        &self,
        selection: Selection,
        format: ExportFormat,
        output: &mut impl Write,
    ) -> Result<(bool, u64, String), Error> {
        let mut exporter = formats::Exporter::new(format, output);
        let partial = self.export(selection, &mut exporter)?;
        exporter.finish()?;
        Ok((partial, exporter.records, exporter.loss.to_string()))
    }
}

pub fn verify(path: &Path) -> Result<Value, Error> {
    let start = Instant::now();
    let (segments, records, issues, manifest_problems, unsealed) = if path.is_file() {
        let (segments, records, issues) = store::verify_file(path);
        (segments, records, issues, Vec::new(), 0)
    } else {
        let data = store::ReadSnapshot::open(path, false)?;
        let open = data.open_segment().map(|segment| segment.id);
        let mut issues = data.issues;
        issues.extend(
            data.snapshot
                .segments
                .iter()
                .filter(|segment| Some(segment.id) != open)
                .filter_map(|segment| segment.footer_issue()),
        );
        issues.extend(
            data.snapshot
                .segments
                .iter()
                .filter(|segment| segment.sealed)
                .filter_map(|segment| store::catalog_issue(&segment.path)),
        );
        let records = data
            .snapshot
            .segments
            .iter()
            .map(|segment| segment.records())
            .sum::<u64>();
        (
            data.snapshot.segments.len(),
            records,
            issues,
            data.manifest_problems,
            usize::from(open.is_some()),
        )
    };
    Ok(
        json!({"ok": issues.is_empty() && manifest_problems.is_empty(), "segments": segments, "records": records,
        "elapsed_ms": start.elapsed().as_secs_f64() * 1000.0, "issues": issues, "manifest_problems": manifest_problems,
        "open_segments": unsealed}),
    )
}

pub fn initialize(path: &Path) -> Result<Value, Error> {
    let id = store::initialize(path)?;
    Ok(json!({"store_id": id, "path": std::path::absolute(path)?}))
}

pub fn import(path: &Path, source: &Path) -> Result<Value, Error> {
    import_from(path, &mut BufReader::new(std::fs::File::open(source)?))
}

/// Imports canonical `latticelog.jsonl` lines read from `input` (created by the caller or read from a file).
pub fn import_from(path: &Path, input: &mut impl std::io::BufRead) -> Result<Value, Error> {
    let mut store = store::Store::open(path, store::StoreOptions::SERVER)?;
    let result = exchange::import_canonical(input, &mut store);
    match result {
        Ok(count) => {
            store.finish()?;
            Ok(json!({"records": count, "last_sequence": store.last_sequence()}))
        }
        Err(error) => {
            let _ = store.finish();
            Err(error.into())
        }
    }
}

/// Imports OTLP/JSON, structured JSON lines or raw text. `mapping` lists what the mapping could not keep.
pub fn import_format(
    path: &Path,
    source: &Path,
    format: ImportFormat,
    service: Option<&str>,
) -> Result<Value, Error> {
    let input = File::open(source)?;
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut store = store::Store::open(path, store::StoreOptions::SERVER)?;
    let mut loss = formats::Loss::default();
    let result = formats::import(
        format,
        input,
        &file_name,
        service,
        now_nanos(),
        &mut store,
        &mut loss,
    );
    match result {
        Ok(count) => {
            store.finish()?;
            Ok(
                json!({"records": count, "last_sequence": store.last_sequence(), "mapping": loss.to_string()}),
            )
        }
        Err(error) => {
            let _ = store.finish();
            Err(error.into())
        }
    }
}

/// A file of the web console (`index.html`, `i18n.js`, `app.js`, `admin.js`, `app.css`): its content type and body.
pub fn console_asset(name: &str) -> Option<(&'static str, &'static str)> {
    use super::ops::{CONSOLE_ADMIN, CONSOLE_HTML, CONSOLE_I18N, CONSOLE_SCRIPT, CONSOLE_STYLES};
    Some(match name {
        "index.html" => ("text/html; charset=utf-8", CONSOLE_HTML),
        "app.js" => ("text/javascript; charset=utf-8", CONSOLE_SCRIPT),
        "admin.js" => ("text/javascript; charset=utf-8", CONSOLE_ADMIN),
        "i18n.js" => ("text/javascript; charset=utf-8", CONSOLE_I18N),
        "app.css" => ("text/css; charset=utf-8", CONSOLE_STYLES),
        _ => return None,
    })
}

/// The console's Content-Security-Policy.
pub const CONSOLE_POLICY: &str = super::ops::CONSOLE_POLICY;

pub fn inspect(path: &Path) -> Result<Value, Error> {
    if path.is_file() {
        Ok(store::inspect_file(path)?)
    } else {
        Ok(LocalStore(store::ReadSnapshot::open(path, false)?).catalog())
    }
}

pub fn backup(path: &Path, destination: &Path) -> Result<Value, Error> {
    Ok(store::backup_local(path, destination)?)
}

pub fn index_sdk_files(
    path: &Path,
    checkpoint: &Path,
    files: &[std::path::PathBuf],
) -> Result<u64, Error> {
    Ok(super::local_index::refresh(path, checkpoint, files)?)
}

pub fn compact(path: &Path, policy: &str, target_mb: u64) -> Result<Vec<Value>, Error> {
    let compression = match policy {
        "balanced" => flate2::Compression::default(),
        "fast" => flate2::Compression::fast(),
        "compact" => flate2::Compression::best(),
        _ => return Err(Error::usage("policy must be fast, balanced or compact")),
    };
    let target = target_mb.clamp(1, 4096) * 1024 * 1024;
    require_store(path)?;
    let mut store = store::Store::open(path, store::StoreOptions::SERVER)?;
    let snapshot = store.catalog.read().expect("catalog lock").clone();
    let mut results = Vec::new();
    for parts in store::plan_compaction(&snapshot, target)? {
        let plan = store.reserve_rewrite(parts)?;
        let staged = match store::stage_rewrite(&plan, None, compression) {
            Ok(staged) => staged,
            Err(error) => {
                store.abort_rewrite(&plan)?;
                return Err(error.into());
            }
        };
        results.push(store.commit_rewrite(&plan, staged)?);
    }
    Ok(results)
}

/// Builds the optional block indexes of a store (`rebuild` replaces existing ones), or checks them.
pub fn block_index(path: &Path, rebuild: bool, check: bool) -> Result<Value, Error> {
    require_store(path)?;
    let contents = store::ReadSnapshot::open(path, true)?;
    if !contents.issues.is_empty() || !contents.manifest_problems.is_empty() {
        return Err(invalid_store("cannot index a damaged store; run verify"));
    }
    Ok(if check {
        store::sidecar::check(&contents.snapshot)?
    } else {
        store::sidecar::build_missing(&contents.snapshot, rebuild)?
    })
}

fn invalid_store(message: &str) -> Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned()).into()
}

pub fn retention(
    path: &Path,
    age: Option<&str>,
    max_mb: Option<u64>,
    dry_run: bool,
) -> Result<Value, Error> {
    let now = now_nanos();
    let cutoff = parse_time(age, now)?;
    let max_bytes = max_mb.map(|mb| mb.clamp(1, i32::MAX as u64) * 1024 * 1024);
    if cutoff.is_none() && max_bytes.is_none()
        || cutoff.is_some_and(|cutoff| cutoff >= now)
        || max_mb == Some(0)
    {
        return Err(Error::usage(
            "retention requires --max-age with a positive duration or --max-mb greater than zero",
        ));
    }
    let age_reason = age.map_or_else(String::new, |age| format!("max_age {age}"));
    if dry_run {
        let contents = store::ReadSnapshot::open(path, true)?;
        if !contents.issues.is_empty() || !contents.manifest_problems.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cannot plan retention for a damaged store",
            )
            .into());
        }
        let plan = store::plan_retention(&contents.snapshot, cutoff, &age_reason, max_bytes)?;
        return Ok(store::retention_document(plan, true));
    }
    require_store(path)?;
    let mut store = store::Store::open(path, store::StoreOptions::SERVER)?;
    Ok(store.retention(cutoff, &age_reason, max_bytes, false)?)
}

pub fn repair(path: &Path) -> Result<usize, Error> {
    let contents = store::ReadSnapshot::open(path, true)?;
    let active = contents
        .snapshot
        .segments
        .iter()
        .filter(|segment| !segment.sealed)
        .count();
    store::Store::open(path, store::StoreOptions::SERVER)?;
    Ok(active)
}

/// Recovers the unsealed segments of a store, as [`repair`] does, and repairs those whose damage is followed by complete
/// blocks (CORE-11), which opening refuses. Without `confirm`, nothing changes: the report says what a repair would
/// keep and lose. With it, each damaged segment keeps its readable blocks as they are, its original goes to
/// `recovered/`, and the store is opened to seal it.
pub fn repair_assisted(path: &Path, confirm: bool) -> Result<Value, Error> {
    require_store(path)?;
    let plans = store::plan_repair(path)?;
    let damaged: Vec<Value> = plans.iter().map(|plan| plan.document.clone()).collect();
    if !plans.is_empty() && !confirm {
        return Ok(json!({
            "applied": false,
            "damaged_segments": damaged,
            "confirm": "nothing was changed; run again with --confirm to keep the blocks listed as kept, lose the rest and set each original aside in recovered/",
        }));
    }
    let originals = store::apply_repair(path, &plans)?;
    let recovered = repair(path)?;
    Ok(json!({
        "applied": true,
        "damaged_segments": damaged,
        "originals": originals.iter().map(|copy| copy.to_string_lossy()).collect::<Vec<_>>(),
        "recovered_segments": recovered,
    }))
}

fn require_store(path: &Path) -> Result<(), Error> {
    if path.join("STORE.json").is_file() {
        Ok(())
    } else {
        Err(Error::not_found("store metadata was not found"))
    }
}

pub fn atomic_json(path: &Path, value: &Value, private: bool) -> io::Result<()> {
    let mut nonce = [0; 8];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("metadata has no parent"))?;
    let staging = dir.join(format!(".llog-{:016x}.tmp", u64::from_le_bytes(nonce)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let _ = private;
    let result = (|| {
        let mut file = options.open(&staging)?;
        serde_json::to_writer(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, path)?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}
