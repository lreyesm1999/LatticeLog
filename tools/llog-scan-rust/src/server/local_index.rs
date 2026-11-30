//! Incremental indexing of canonical SDK log files, with the managed checkpoint format.
use super::{
    exchange::{CanonicalImport, read_document, read_line},
    local::atomic_json,
    store::{Store, StoreOptions},
};
use crate::{Result, invalid};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const PREFIX: u64 = 1024;

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    format: String,
    version: u8,
    store_last_sequence: u64,
    pending: Option<String>,
    #[serde(default)]
    next_file_id: u64,
    files: Vec<FileState>,
}

#[derive(Serialize, Deserialize)]
struct FileState {
    key: String,
    path: PathBuf,
    format: String,
    head_len: u64,
    head_sha256: String,
    offset: u64,
    skip: u64,
    records: u64,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    last_producer_seq: u64,
    #[serde(default)]
    tail_len: u64,
    #[serde(default)]
    tail_sha256: String,
    #[serde(default)]
    defs: Vec<String>,
}

impl Checkpoint {
    fn read(path: &Path) -> Result<Self> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    format: "latticelog.checkpoint".into(),
                    version: 1,
                    store_last_sequence: 0,
                    pending: None,
                    next_file_id: 0,
                    files: Vec::new(),
                });
            }
            Err(error) => return Err(error),
        };
        let value: Self = serde_json::from_reader(BufReader::new(file))?;
        if value.format != "latticelog.checkpoint"
            || value.version != 1
            || value.files.iter().any(|file| {
                file.format != "LatticeJsonl"
                    || file.head_len > PREFIX
                    || file.tail_len > PREFIX
                    || file.tail_len > file.offset
            })
        {
            return Err(invalid("unsupported SDK checkpoint"));
        }
        Ok(value)
    }

    fn write(&self, path: &Path) -> Result<()> {
        atomic_json(path, &serde_json::to_value(self)?, true)
    }

    fn reconcile(&mut self, last: u64) -> Result<()> {
        let extra = last
            .checked_sub(self.store_last_sequence)
            .ok_or_else(|| invalid("SDK index is behind its checkpoint"))?;
        if extra > 0 {
            let state = self
                .pending
                .as_ref()
                .and_then(|key| self.files.iter_mut().find(|file| &file.key == key))
                .ok_or_else(|| invalid("SDK index contains records without a checkpoint"))?;
            state.skip = state
                .skip
                .checked_add(extra)
                .ok_or_else(|| invalid("SDK checkpoint record count overflow"))?;
            state.records = state
                .records
                .checked_add(extra)
                .ok_or_else(|| invalid("SDK checkpoint record count overflow"))?;
        }
        self.store_last_sequence = last;
        self.pending = None;
        Ok(())
    }
}

pub fn refresh(store: &Path, checkpoint: &Path, paths: &[PathBuf]) -> Result<u64> {
    if paths.is_empty() {
        return Ok(0);
    }
    // Most passes find nothing new. Deciding that needs only the checkpoint and the ends of the files: a writer that
    // changes either meanwhile is doing this pass's work.
    if store.join("STORE.json").is_file() && unchanged(checkpoint, paths).unwrap_or(false) {
        return Ok(0);
    }
    // The writer lock protects the checkpoint, including two clients using different executables.
    let mut store = Store::resume(store, StoreOptions::SERVER)?;
    let mut progress = Checkpoint::read(checkpoint)?;
    progress.reconcile(store.last_sequence())?;
    let mut claimed = HashSet::new();
    let mut assigned = vec![None; paths.len()];
    // Reserve matching current paths first so identical prefixes in separate process folders do not steal them.
    for (path_index, path) in paths.iter().enumerate() {
        let Ok(mut file) = File::open(path) else {
            continue;
        };
        let size = file.metadata()?.len();
        assigned[path_index] = progress
            .files
            .iter()
            .enumerate()
            .find(|(i, state)| {
                !claimed.contains(i)
                    && same_path(&state.path, path)
                    && continues(state, &mut file, size)
            })
            .map(|(i, _)| i);
        if let Some(i) = assigned[path_index] {
            claimed.insert(i);
        }
    }
    let mut total = 0;
    for (path_index, path) in paths.iter().enumerate() {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        let current =
            assigned[path_index].filter(|&i| continues(&progress.files[i], &mut file, size));
        let continuation = current.or_else(|| {
            progress
                .files
                .iter()
                .enumerate()
                .find(|(i, state)| {
                    !claimed.contains(i) && state.offset > 0 && continues(state, &mut file, size)
                })
                .map(|(i, _)| i)
        });
        let offset = continuation.map_or(0, |i| progress.files[i].offset);
        let end = last_newline(&mut file, offset, size)?;
        if end <= offset {
            continue;
        }
        let index = match continuation {
            Some(index) => index,
            None => {
                progress.next_file_id = progress
                    .next_file_id
                    .checked_add(1)
                    .ok_or_else(|| invalid("checkpoint file ID exhausted"))?;
                progress.files.push(FileState {
                    key: format!("f{}", progress.next_file_id),
                    path: path.clone(),
                    format: "LatticeJsonl".into(),
                    head_len: 0,
                    head_sha256: hash(&[]),
                    offset: 0,
                    skip: 0,
                    records: 0,
                    size: 0,
                    last_producer_seq: 0,
                    tail_len: 0,
                    tail_sha256: String::new(),
                    defs: Vec::new(),
                });
                progress.files.len() - 1
            }
        };
        claimed.insert(index);
        let state = &mut progress.files[index];
        state.path = path.clone();
        state.head_len = end.min(PREFIX);
        state.head_sha256 = hash_range(&mut file, 0, state.head_len)?;
        progress.pending = Some(state.key.clone());
        progress.store_last_sequence = store.last_sequence();
        progress.write(checkpoint)?;

        let state = &mut progress.files[index];
        let mut parser = CanonicalImport::default();
        for definition in &state.defs {
            if let Some(document) = read_document(definition.as_bytes())? {
                parser.push(&document, false, &mut store)?;
            }
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut range = BufReader::new((&mut file).take(end - offset));
        let mut line = Vec::new();
        let floor = state.last_producer_seq;
        let mut seen = 0;
        let mut max = floor;
        let mut definitions = Vec::new();
        while read_line(&mut range, &mut line)? {
            let Some(document) = read_document(&line)? else {
                continue;
            };
            if document["type"] == "record" {
                let sequence = document["seq"]
                    .as_str()
                    .and_then(|seq| seq.parse::<u64>().ok())
                    .ok_or_else(|| invalid("SDK record is missing its producer sequence"))?;
                if sequence <= floor {
                    continue;
                }
                seen += 1;
                max = max.max(sequence);
                parser.push(&document, seen > state.skip, &mut store)?;
            } else {
                parser.push(&document, false, &mut store)?;
                definitions.push(document.to_string());
            }
        }
        if range.into_inner().limit() != 0 || seen < state.skip {
            return Err(invalid("SDK log changed during indexing"));
        }
        let imported = parser.finish(&mut store)?;
        total += imported;
        state.offset = end;
        state.skip = 0;
        state.records = state
            .records
            .checked_add(imported)
            .ok_or_else(|| invalid("SDK checkpoint record count overflow"))?;
        state.size = size;
        state.last_producer_seq = max;
        state.tail_len = end.min(PREFIX);
        state.tail_sha256 = hash_range(&mut file, end - state.tail_len, state.tail_len)?;
        state.defs.extend(definitions);
        progress.pending = None;
        progress.store_last_sequence = store.last_sequence();
        progress.write(checkpoint)?;
    }
    store.pause()?;
    Ok(total)
}

fn unchanged(checkpoint: &Path, paths: &[PathBuf]) -> Result<bool> {
    let progress = Checkpoint::read(checkpoint)?;
    if progress.pending.is_some() {
        return Ok(false);
    }
    for path in paths {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        let known = progress
            .files
            .iter()
            .find(|state| same_path(&state.path, path) && continues(state, &mut file, size));
        let offset = known.map_or(0, |state| state.offset);
        if last_newline(&mut file, offset, size)? > offset {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_uppercase() == b.to_string_lossy().to_uppercase()
    } else {
        a == b
    }
}

fn continues(state: &FileState, file: &mut File, size: u64) -> bool {
    size >= state.offset
        && size >= state.head_len
        && hash_range(file, 0, state.head_len)
            .is_ok_and(|hash| hash.eq_ignore_ascii_case(&state.head_sha256))
        && (state.offset == 0
            || hash_range(file, state.offset - state.tail_len, state.tail_len)
                .is_ok_and(|hash| hash.eq_ignore_ascii_case(&state.tail_sha256)))
}

fn hash_range(file: &mut File, start: u64, len: u64) -> Result<String> {
    file.seek(SeekFrom::Start(start))?;
    let mut data = [0; PREFIX as usize];
    let bytes = &mut data[..len as usize];
    file.read_exact(bytes)?;
    Ok(hash(bytes))
}

fn hash(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes), true)
}

fn last_newline(file: &mut File, offset: u64, size: u64) -> Result<u64> {
    let mut position = size;
    let mut bytes = [0; 64 * 1024];
    while position > offset {
        let count = (position - offset).min(bytes.len() as u64) as usize;
        position -= count as u64;
        file.seek(SeekFrom::Start(position))?;
        file.read_exact(&mut bytes[..count])?;
        if let Some(index) = bytes[..count].iter().rposition(|&byte| byte == b'\n') {
            return Ok(position + index as u64 + 1);
        }
    }
    Ok(offset)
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
