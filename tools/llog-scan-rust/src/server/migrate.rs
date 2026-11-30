//! Incremental, idempotent import of append-only log files into a store, with the managed checkpoint format
//! (`LatticeLog.Sources.IncrementalImporter`, specs/local-sources.md "Checkpoints").
//!
//! Only complete new lines are read. A checkpoint per file remembers the byte offset, the file's identity (hash of its
//! first bytes and of the bytes just before the offset, so rotation renames are followed and truncation or replacement
//! is detected) and how many records of the current range are already stored. Before a range is imported the
//! checkpoint names it as pending with the store's last sequence; after a crash, the store's recovered last sequence
//! says how many records of that range are durable, and they are skipped. Inputs are only read.
use super::{
    formats::{self, LogFormat, RangeOptions},
    local::atomic_json,
    now_nanos,
    store::{Store, StoreOptions},
};
use crate::{Result, invalid};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub use formats::{LogFormat as Format, Loss, RangeOutcome, describe_key, detect, json_keys};

const HEAD_BYTES: u64 = 1024;

#[derive(Clone)]
struct FileState {
    key: String,
    path: PathBuf,
    format: String,
    head_len: u64,
    head_sha256: String,
    offset: u64,
    skip: u64,
    records: u64,
    unparsed: u64,
    size: u64,
    last_producer_seq: u64,
    tail_len: u64,
    tail_sha256: String,
    /// `Some` once the checkpoint records the last raw-text timestamp (which may itself be absent).
    last_text_timestamp: Option<Option<i64>>,
    defs: Vec<String>,
}

impl FileState {
    fn read(value: &Value) -> Result<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        let number = |key: &str| value[key].as_u64().unwrap_or_default();
        Ok(Self {
            key: text("key").ok_or_else(|| invalid("checkpoint file without a key"))?,
            path: PathBuf::from(
                text("path").ok_or_else(|| invalid("checkpoint file without a path"))?,
            ),
            format: text("format").ok_or_else(|| invalid("checkpoint file without a format"))?,
            head_len: number("head_len").min(HEAD_BYTES),
            head_sha256: text("head_sha256").unwrap_or_else(|| hash(&[])),
            offset: number("offset"),
            skip: number("skip"),
            records: number("records"),
            unparsed: number("unparsed"),
            size: number("size"),
            last_producer_seq: number("last_producer_seq"),
            tail_len: number("tail_len").min(HEAD_BYTES),
            tail_sha256: text("tail_sha256").unwrap_or_default(),
            last_text_timestamp: value
                .as_object()
                .and_then(|o| o.get("last_text_timestamp_unix_nanos"))
                .map(Value::as_i64),
            defs: value["defs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| d.as_str().map(str::to_owned))
                .collect(),
        })
    }

    fn document(&self) -> Value {
        let mut value = json!({"key": self.key, "path": self.path, "format": self.format, "head_len": self.head_len,
            "head_sha256": self.head_sha256, "offset": self.offset, "skip": self.skip, "records": self.records,
            "unparsed": self.unparsed, "size": self.size, "last_producer_seq": self.last_producer_seq,
            "tail_len": self.tail_len, "tail_sha256": self.tail_sha256, "defs": self.defs});
        if let Some(time) = self.last_text_timestamp {
            value["last_text_timestamp_unix_nanos"] = json!(time);
        }
        value
    }
}

struct Checkpoint {
    store_last_sequence: u64,
    pending: Option<String>,
    next_file_id: u64,
    files: Vec<FileState>,
}

impl Checkpoint {
    fn load(path: &Path) -> Result<Self> {
        let value: Value = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    store_last_sequence: 0,
                    pending: None,
                    next_file_id: 0,
                    files: Vec::new(),
                });
            }
            Err(error) => return Err(error),
        };
        if value["format"] != "latticelog.checkpoint" || value["version"] != 1 {
            return Err(invalid("unknown checkpoint format"));
        }
        Ok(Self {
            store_last_sequence: value["store_last_sequence"].as_u64().unwrap_or_default(),
            pending: value["pending"].as_str().map(str::to_owned),
            next_file_id: value["next_file_id"].as_u64().unwrap_or_default(),
            files: value["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(FileState::read)
                .collect::<Result<_>>()?,
        })
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let files: Vec<Value> = self.files.iter().map(FileState::document).collect();
        atomic_json(
            path,
            &json!({"format": "latticelog.checkpoint", "version": 1, "store_last_sequence": self.store_last_sequence,
                "pending": self.pending, "next_file_id": self.next_file_id, "files": files}),
            true,
        )
    }
}

/// The format each file of a checkpoint was first imported with (a file keeps it).
pub fn known_formats(checkpoint: &Path) -> Result<Vec<(PathBuf, LogFormat)>> {
    Ok(Checkpoint::load(checkpoint)?
        .files
        .into_iter()
        .filter_map(|f| LogFormat::from_id(&f.format).map(|format| (f.path, format)))
        .collect())
}

/// Lines kept as text over the whole checkpoint.
pub fn total_unparsed(checkpoint: &Path) -> Result<u64> {
    Ok(Checkpoint::load(checkpoint)?
        .files
        .iter()
        .map(|f| f.unparsed)
        .sum())
}

pub struct Options {
    /// `service.name` for records that carry none (structured JSON and text).
    pub service: Option<String>,
    /// Also import a final line without `\n` when the file has not been written for this long. `None`: only
    /// complete lines, ever (follow mode).
    pub unterminated_tail_after_idle: Option<Duration>,
}

pub struct FileOutcome {
    pub path: PathBuf,
    pub format: String,
    pub records_imported: u64,
    pub records_total: u64,
    pub offset: u64,
    pub size: u64,
    pub status: &'static str,
}

#[derive(Default)]
pub struct RunResult {
    pub imported: u64,
    pub unparsed: u64,
    pub loss: Loss,
    pub files: Vec<FileOutcome>,
    pub warnings: Vec<String>,
}

/// Imports what is new in `inputs` into the store at `store_path`.
pub fn run(
    store_path: &Path,
    checkpoint_path: &Path,
    inputs: &[(PathBuf, LogFormat)],
    options: &Options,
) -> Result<RunResult> {
    let mut result = RunResult::default();
    let mut checkpoint = Checkpoint::load(checkpoint_path)?;
    let mut store = Store::resume(store_path, StoreOptions::SERVER)?;
    reconcile(&mut checkpoint, store.last_sequence(), &mut result.warnings);
    checkpoint.save(checkpoint_path)?;
    let now = now_nanos();
    let heads: Vec<(&PathBuf, LogFormat, u64, SystemTime)> = inputs
        .iter()
        .filter_map(|(path, format)| {
            let meta = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
            Some((
                path,
                *format,
                meta.len(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ))
        })
        .collect();
    let claims = claim(
        &checkpoint,
        &heads
            .iter()
            .map(|h| (h.0.as_path(), h.2))
            .collect::<Vec<_>>(),
    );
    for ((path, format, _, modified), claimed) in heads.into_iter().zip(claims) {
        let index = match claimed {
            Some(index) => {
                if !same_path(&checkpoint.files[index].path, path) {
                    result.warnings.push(format!(
                        "{}: continues {} (renamed by rotation); only new lines are imported",
                        path.display(),
                        checkpoint.files[index].path.display()
                    ));
                    checkpoint.files[index].path = path.clone();
                }
                index
            }
            None => {
                checkpoint.next_file_id += 1;
                checkpoint.files.push(FileState {
                    key: format!("f{}", checkpoint.next_file_id),
                    path: path.clone(),
                    format: format.id().into(),
                    head_len: 0,
                    head_sha256: hash(&[]),
                    offset: 0,
                    skip: 0,
                    records: 0,
                    unparsed: 0,
                    size: 0,
                    last_producer_seq: 0,
                    tail_len: 0,
                    tail_sha256: String::new(),
                    last_text_timestamp: None,
                    defs: Vec::new(),
                });
                checkpoint.files.len() - 1
            }
        };
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let state = &mut checkpoint.files[index];
        if state.head_len < HEAD_BYTES && size > state.head_len {
            state.head_len = size.min(HEAD_BYTES);
            state.head_sha256 = hash_range(&mut file, 0, state.head_len)?;
        }
        let format = LogFormat::from_id(&state.format).unwrap_or(format);
        let end = if format == LogFormat::OtlpJsonDocument {
            // A single JSON document cannot be read incrementally: import it once, report later changes.
            if state.offset > 0 {
                if size != state.offset {
                    result.warnings.push(format!(
                        "{}: OTLP JSON document changed after it was imported; not re-imported (it would duplicate records)",
                        path.display()
                    ));
                }
                result.files.push(outcome(state, 0, size, "unchanged"));
                continue;
            }
            size
        } else {
            let end = last_line_end(&mut file, state.offset, size)?;
            let idle = options
                .unterminated_tail_after_idle
                .is_some_and(|idle| modified.elapsed().is_ok_and(|age| age > idle));
            if end < size && idle { size } else { end }
        };
        if end <= state.offset {
            let status = if end < size {
                "waiting for the line being written"
            } else {
                "up to date"
            };
            result.files.push(outcome(state, 0, size, status));
            continue;
        }
        if format == LogFormat::Text && state.last_text_timestamp.is_none() {
            // Older checkpoints lack the timestamp. Recover it once from the bytes already consumed.
            state.last_text_timestamp = Some(if state.offset == 0 {
                None
            } else {
                formats::find_last_timestamp(&mut file, state.offset)?
            });
        }
        let state = state.clone();
        checkpoint.pending = Some(state.key.clone());
        checkpoint.store_last_sequence = store.last_sequence();
        checkpoint.save(checkpoint_path)?;

        file.seek(SeekFrom::Start(state.offset))?;
        let range = (&mut file).take(end - state.offset);
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut new_defs = Vec::new();
        let range_outcome = formats::import_range(
            format,
            range,
            &RangeOptions {
                file_name: &file_name,
                service: options.service.as_deref(),
                now,
                previous_text_time: state.last_text_timestamp.flatten(),
                defs: &state.defs,
                skip: state.skip,
            },
            &mut new_defs,
            &mut store,
            &mut result.loss,
        )?;
        if range_outcome.produced < state.skip {
            return Err(invalid("a log file changed during import"));
        }
        result.imported += range_outcome.written;
        result.unparsed += range_outcome.unparsed;
        let state = &mut checkpoint.files[index];
        state.records += range_outcome.written;
        state.unparsed += range_outcome.unparsed;
        state.offset = end;
        state.skip = 0;
        if format == LogFormat::Text {
            state.last_text_timestamp = Some(range_outcome.last_text_time);
        }
        state.defs.extend(new_defs);
        state.size = size;
        state.tail_len = end.min(HEAD_BYTES);
        state.tail_sha256 = hash_range(&mut file, end - state.tail_len, state.tail_len)?;
        let file_outcome = outcome(state, range_outcome.written, size, "imported");
        checkpoint.pending = None;
        checkpoint.store_last_sequence = store.last_sequence();
        checkpoint.save(checkpoint_path)?;
        result.files.push(file_outcome);
    }
    store.pause()?;
    Ok(result)
}

fn outcome(state: &FileState, imported: u64, size: u64, status: &'static str) -> FileOutcome {
    FileOutcome {
        path: state.path.clone(),
        format: state.format.clone(),
        records_imported: imported,
        records_total: state.records,
        offset: state.offset,
        size,
        status,
    }
}

/// After a crash the store may hold records of the pending range that the checkpoint does not count yet.
fn reconcile(checkpoint: &mut Checkpoint, last: u64, warnings: &mut Vec<String>) {
    if last > checkpoint.store_last_sequence {
        let extra = last - checkpoint.store_last_sequence;
        let pending = checkpoint.pending.clone();
        match pending.and_then(|key| checkpoint.files.iter_mut().find(|f| f.key == key)) {
            Some(state) => {
                state.skip += extra;
                state.records += extra;
                warnings.push(format!(
                    "resumed after an interruption: {extra} record(s) of {} were already stored and are skipped",
                    state.path.display()
                ));
            }
            None => warnings.push(format!(
                "the store has {extra} record(s) the checkpoint does not account for (written by another tool?)"
            )),
        }
    } else if last < checkpoint.store_last_sequence {
        warnings.push(format!(
            "the store lost {} record(s) since the last checkpoint (damaged segment recovered by 'repair'?)",
            checkpoint.store_last_sequence - last
        ));
    }
    checkpoint.store_last_sequence = last;
    checkpoint.pending = None;
}

/// Assigns each input to the checkpoint entry whose content it continues: same path first, then any entry with the
/// same first bytes (renamed by rotation). A shorter file or different bytes start a new entry.
fn claim(checkpoint: &Checkpoint, inputs: &[(&Path, u64)]) -> Vec<Option<usize>> {
    let mut taken = HashSet::new();
    let mut claims = vec![None; inputs.len()];
    let continues = |state: &FileState, path: &Path, size: u64| {
        if size < state.offset || size < state.head_len {
            return false;
        }
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        hash_range(&mut file, 0, state.head_len)
            .is_ok_and(|h| h.eq_ignore_ascii_case(&state.head_sha256))
            && (state.offset == 0
                || hash_range(
                    &mut file,
                    state.offset - state.tail_len.min(state.offset),
                    state.tail_len.min(state.offset),
                )
                .is_ok_and(|h| h.eq_ignore_ascii_case(&state.tail_sha256)))
    };
    for (i, &(path, size)) in inputs.iter().enumerate() {
        if let Some(index) = checkpoint
            .files
            .iter()
            .enumerate()
            .position(|(index, state)| {
                !taken.contains(&index)
                    && same_path(&state.path, path)
                    && continues(state, path, size)
            })
        {
            claims[i] = Some(index);
            taken.insert(index);
        }
    }
    for (i, &(path, size)) in inputs.iter().enumerate() {
        if claims[i].is_some() {
            continue;
        }
        if let Some(index) = checkpoint
            .files
            .iter()
            .enumerate()
            .position(|(index, state)| {
                !taken.contains(&index) && state.offset > 0 && continues(state, path, size)
            })
        {
            claims[i] = Some(index);
            taken.insert(index);
        }
    }
    claims
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

fn hash_range(file: &mut File, start: u64, len: u64) -> Result<String> {
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes)?;
    Ok(hash(&bytes))
}

fn hash(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes), true)
}

/// Position just after the last `\n` in `[from, size)`, or `from` when there is none.
fn last_line_end(file: &mut File, from: u64, size: u64) -> Result<u64> {
    let mut position = size;
    let mut bytes = vec![0; 64 * 1024];
    while position > from {
        let count = (position - from).min(bytes.len() as u64) as usize;
        position -= count as u64;
        file.seek(SeekFrom::Start(position))?;
        file.read_exact(&mut bytes[..count])?;
        if let Some(index) = bytes[..count].iter().rposition(|&b| b == b'\n') {
            return Ok(position + index as u64 + 1);
        }
    }
    Ok(from)
}

/// Reads the first lines of `path` (at most `max_lines` and `max_bytes`, a whole OTLP document) into a new store
/// at `store_path`: the migration preview's sample. Returns the outcome, the bytes and the lines read.
pub fn sample(
    path: &Path,
    format: LogFormat,
    store_path: &Path,
    max_lines: u64,
    max_bytes: u64,
    loss: &mut Loss,
) -> Result<(formats::RangeOutcome, u64)> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let end = if format == LogFormat::OtlpJsonDocument {
        size
    } else {
        let mut head = vec![0; size.min(max_bytes) as usize];
        let read = read_up_to(&mut file, &mut head)?;
        let mut lines = 0;
        let mut cut = None;
        for (i, &b) in head[..read].iter().enumerate() {
            if b == b'\n' {
                lines += 1;
                cut = Some(i as u64 + 1);
                if lines >= max_lines {
                    break;
                }
            }
        }
        cut.unwrap_or(read as u64)
    };
    file.seek(SeekFrom::Start(0))?;
    let mut store = Store::open(store_path, StoreOptions::SERVER)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let outcome = formats::import_range(
        format,
        (&mut file).take(end),
        &RangeOptions {
            file_name: &name,
            service: None,
            now: now_nanos(),
            previous_text_time: None,
            defs: &[],
            skip: 0,
        },
        &mut Vec::new(),
        &mut store,
        loss,
    )?;
    store.finish()?;
    Ok((outcome, end))
}

fn read_up_to(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match file.read(&mut buffer[read..])? {
            0 => break,
            n => read += n,
        }
    }
    Ok(read)
}

/// A digest as hex text (sha2 0.11 digests no longer implement `LowerHex`/`UpperHex`).
fn hex_digest(bytes: &[u8], upper: bool) -> String {
    bytes
        .iter()
        .map(|b| {
            if upper {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect()
}
