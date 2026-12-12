//! Segments kept in object storage (ADR-0016, storage tiers).
//!
//! A sealed segment moved out of the store leaves a **stub** next to where its file was, `segments/seg-<id>.remote`:
//! where the object is (key, size, SHA-256, storage class) plus the segment's 40-byte header and everything from its
//! footer frame to the end of the file. The footer holds the block directory, the catalog copy and the block
//! summaries, so the store opens the segment, plans queries and prunes blocks without touching object storage; its
//! block index (`index/seg-<id>.lidx`) stays local too. Only the record blocks a query actually reads are fetched,
//! each with one HTTP Range request, through the reader the server installs ([`install_reader`]), which caches them.
//!
//! The stub is written (and synced) before the local file is released, and the local file is removed only when no
//! reader of an older snapshot still holds it. A local file and a stub for the same segment can both exist after an
//! interruption: the local file wins until the move is completed again.
use super::*;
use std::sync::OnceLock;

const STUB_MAGIC: &[u8; 8] = b"LLREMOT\x01";
pub const STUB_EXTENSION: &str = "remote";

/// The object that holds a segment.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Remote {
    /// Full object key.
    pub object: String,
    /// Size of the segment file (and the object).
    pub bytes: u64,
    /// SHA-256 of the segment file, hex.
    pub sha256: String,
    /// `warm` (queried with ranged reads) or `cold` (an archival storage class: recall before querying).
    pub tier: String,
    /// The storage class the object was given (`STANDARD`, `GLACIER`, ...).
    pub storage_class: String,
    /// When it was uploaded (nanoseconds since the epoch).
    pub uploaded: i64,
    /// The data key of its frames when the segment is encrypted (`datakeys`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
}

impl Remote {
    pub fn cold(&self) -> bool {
        self.tier == "cold"
    }
}

/// Fetches byte ranges and whole objects of segments in object storage (installed by the server).
pub trait ObjectReader: Send + Sync {
    /// `length` bytes from `offset` of the segment's object.
    fn range(&self, remote: &Remote, offset: u64, length: u64) -> Result<Arc<Vec<u8>>>;
    /// The whole object into `to`, its size and SHA-256 checked.
    fn fetch(&self, remote: &Remote, to: &Path) -> Result<()>;
    /// The object exists with the segment's size.
    fn check(&self, remote: &Remote) -> Result<()>;
}

static READER: OnceLock<std::sync::RwLock<Option<Arc<dyn ObjectReader>>>> = OnceLock::new();

fn reader_slot() -> &'static std::sync::RwLock<Option<Arc<dyn ObjectReader>>> {
    READER.get_or_init(|| std::sync::RwLock::new(None))
}

/// Makes `reader` the way this process reads segments in object storage.
pub fn install_reader(reader: Arc<dyn ObjectReader>) {
    *reader_slot().write().expect("object reader") = Some(reader);
}

pub fn reader() -> Result<Arc<dyn ObjectReader>> {
    reader_slot()
        .read()
        .expect("object reader")
        .clone()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                "the segment is in object storage and no storage tier is configured (--tier-storage)",
            )
        })
}

/// `segments/seg-<id>.remote` for `segments/seg-<id>.llog`.
pub fn stub_path(segment: &Path) -> PathBuf {
    segment.with_extension(STUB_EXTENSION)
}

/// The segment file a stub stands for.
pub fn segment_path(stub: &Path) -> PathBuf {
    stub.with_extension("llog")
}

pub fn stub_id(path: &Path) -> Option<u64> {
    path.file_name()?
        .to_str()?
        .strip_prefix("seg-")?
        .strip_suffix(".remote")?
        .parse()
        .ok()
}

/// What a stub holds.
pub struct Stub {
    pub remote: Remote,
    header: Vec<u8>,
    /// Offset of the footer frame in the segment file.
    tail_at: u64,
    /// The file from the footer frame to its end (footer frame and trailer).
    tail: Vec<u8>,
}

/// Writes the stub of a sealed local segment, synced and renamed into place. Returns its path.
pub fn write_stub(segment: &Segment, remote: &Remote) -> Result<PathBuf> {
    let mut file = File::open(&segment.path)?;
    let mut header = vec![0; 40];
    file.read_exact(&mut header)?;
    let tail_at = segment.length;
    let total = file.metadata()?.len();
    if total != remote.bytes || tail_at < 40 || tail_at >= total {
        return Err(invalid("the segment changed since it was uploaded"));
    }
    file.seek(SeekFrom::Start(tail_at))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let json = serde_json::to_vec(remote)?;
    let mut out = Vec::with_capacity(64 + json.len() + tail.len());
    out.extend_from_slice(STUB_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&header);
    out.extend_from_slice(&tail_at.to_le_bytes());
    out.extend_from_slice(&tail);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    let path = stub_path(&segment.path);
    write_atomic(&path, &out)?;
    Ok(path)
}

/// Rewrites a stub with a changed description (a new storage class), keeping its footer bytes.
pub fn update_stub(path: &Path, remote: &Remote) -> Result<()> {
    let stub = read_stub(path)?;
    let json = serde_json::to_vec(remote)?;
    let mut out = Vec::new();
    out.extend_from_slice(STUB_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&stub.header);
    out.extend_from_slice(&stub.tail_at.to_le_bytes());
    out.extend_from_slice(&stub.tail);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    write_atomic(path, &out)
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let staging = path.with_extension("remote.partial");
    {
        let mut file = File::create(&staging)?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    fs::rename(&staging, path)?;
    sync_dir(
        path.parent()
            .ok_or_else(|| invalid("stub without a directory"))?,
    )
}

pub fn read_stub(path: &Path) -> Result<Stub> {
    let data = fs::read(path)?;
    let corrupt = || invalid("corrupt remote segment stub");
    if data.len() < 8 + 4 + 40 + 8 + 4 || &data[..8] != STUB_MAGIC {
        return Err(corrupt());
    }
    let (body, crc) = data.split_at(data.len() - 4);
    if crc32fast::hash(body).to_le_bytes() != crc {
        return Err(corrupt());
    }
    let json_len = crate::le32(&body[8..12]) as usize;
    let json_end = 12usize.checked_add(json_len).ok_or_else(corrupt)?;
    if body.len() < json_end + 48 {
        return Err(corrupt());
    }
    let remote: Remote = serde_json::from_slice(&body[12..json_end])?;
    let header = body[json_end..json_end + 40].to_vec();
    let tail_at = u64::from_le_bytes(body[json_end + 40..json_end + 48].try_into().unwrap());
    let tail = body[json_end + 48..].to_vec();
    if tail_at.checked_add(tail.len() as u64) != Some(remote.bytes) {
        return Err(corrupt());
    }
    Ok(Stub {
        remote,
        header,
        tail_at,
        tail,
    })
}

/// The parts of a segment file a stub holds, readable at their offsets; reading anything else is an error.
struct Sparse<'a> {
    stub: &'a Stub,
    position: u64,
}

impl Read for Sparse<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let position = self.position;
        let (part, start) = if position < 40 {
            (&self.stub.header[..], position)
        } else if position >= self.stub.tail_at {
            (&self.stub.tail[..], position - self.stub.tail_at)
        } else {
            return Err(invalid("block of a remote segment read from its stub"));
        };
        let available = part.get(start as usize..).unwrap_or_default();
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for Sparse<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let length = self.stub.remote.bytes as i64;
        let next = match to {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::End(delta) => length + delta,
            SeekFrom::Current(delta) => self.position as i64 + delta,
        };
        if next < 0 {
            return Err(invalid("seek before the start of a remote segment"));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}

/// Opens the segment a stub stands for, from its footer.
pub fn open_remote(stub_file: &Path, scanner: &mut Scanner) -> Result<Segment> {
    let stub = read_stub(stub_file)?;
    let header = &stub.header;
    if &header[..8] != b"LLOG\r\n\x1a\n" || !valid_crc(header, 36) {
        return Err(invalid("invalid segment header in stub"));
    }
    let mut input = Sparse {
        stub: &stub,
        position: 0,
    };
    let (index, footer_crc) =
        recovery::read_index(&mut input, scanner, stub.tail_at, stub.remote.bytes)?;
    let path = segment_path(stub_file);
    let mut segment = Segment {
        id: stub_id(stub_file).ok_or_else(|| invalid("invalid stub name"))?,
        lease: SegmentLease::new(&path),
        path,
        sealed: true,
        torn: false,
        compacted: false,
        schemas: Schemas::default(),
        contexts: Contexts::default(),
        blocks: Log::default(),
        totals: None,
        footer_crc,
        length: stub.tail_at,
        created: i64::from_le_bytes(header[28..36].try_into().unwrap()),
        required: crate::le32(&header[12..16]),
        live: None,
        remote: Some(Arc::new(stub.remote.clone())),
    };
    if !recovery::read_catalog_copy(&index.totals, &mut segment.schemas, &mut segment.contexts)? {
        return Err(invalid(
            "a remote segment needs the catalog copy in its footer",
        ));
    }
    for entry in &index.entries {
        segment
            .blocks
            .push(Entry::from_index(entry, &index.totals.names));
    }
    segment.totals = Some(Arc::new(Totals {
        catalog: None,
        ..index.totals
    }));
    Ok(segment)
}

/// Reads blocks of one segment by offset: from its file, or with ranged reads from object storage.
pub struct BlockSource<'s> {
    segment: &'s Segment,
    file: Option<BufReader<File>>,
    buffer: Vec<u8>,
    held: Option<Arc<Vec<u8>>>,
    /// Bytes fetched from object storage (cache misses and hits alike).
    pub remote_bytes: u64,
}

impl<'s> BlockSource<'s> {
    pub fn new(segment: &'s Segment) -> Self {
        Self {
            segment,
            file: None,
            buffer: Vec::new(),
            held: None,
            remote_bytes: 0,
        }
    }

    /// The `length` bytes at `offset`: a frame header and its payload.
    pub fn block(&mut self, offset: u64, length: u64) -> Result<&[u8]> {
        if let Some(remote) = &self.segment.remote {
            if remote.cold() {
                return Err(cold_error(self.segment.id, remote));
            }
            let bytes = reader()?.range(remote, offset, length)?;
            self.remote_bytes += length;
            return Ok(&self.held.insert(bytes)[..]);
        }
        if self.file.is_none() {
            self.file = Some(BufReader::new(File::open(&self.segment.path)?));
        }
        let file = self.file.as_mut().expect("open segment file");
        file.seek(SeekFrom::Start(offset))?;
        self.buffer.resize(length as usize, 0);
        file.read_exact(&mut self.buffer)?;
        Ok(&self.buffer)
    }
}

/// The error for a read of a segment in an archival storage class.
pub fn cold_error(id: u64, remote: &Remote) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "segment {id} is in cold storage ({}): recall it before reading it",
            remote.storage_class
        ),
    )
}

/// A whole copy of a segment as a local file: the segment's own file, or a download that is removed when dropped.
pub struct LocalCopy {
    path: PathBuf,
    temporary: bool,
}

impl std::ops::Deref for LocalCopy {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for LocalCopy {
    fn drop(&mut self) {
        if self.temporary {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Segment {
    /// Checksum of its footer: what identifies its contents.
    pub fn footer_crc(&self) -> u32 {
        self.footer_crc
    }

    /// Nanoseconds of its newest record (by record time), from the block directory.
    pub fn newest_time(&self) -> Option<i64> {
        self.blocks
            .iter()
            .filter(|block| block.kind == 3)
            .map(|block| block.max)
            .max()
    }

    /// The segment as a local file, downloading it (size and SHA-256 checked) into `segments/.fetch-*` when it is
    /// in object storage.
    pub fn local_copy(&self) -> Result<LocalCopy> {
        let Some(remote) = &self.remote else {
            return Ok(LocalCopy {
                path: self.path.clone(),
                temporary: false,
            });
        };
        if remote.cold() {
            return Err(cold_error(self.id, remote));
        }
        let name = format!(".fetch-{}-{}", self.id, hex(&super::super::new_key()?[..8]));
        let path = self.path.with_file_name(name);
        let copy = LocalCopy {
            path,
            temporary: true,
        };
        reader()?.fetch(remote, &copy)?;
        Ok(copy)
    }
}

impl Store {
    /// Replaces a local sealed segment with its object (`stub` already written): readers of new snapshots read it
    /// remotely; the local file goes once older snapshots are released. Fails when the segment is gone or changed
    /// (retention or a rewrite ran meanwhile); the caller then leaves the stub to be cleaned up.
    pub fn tier_swap(&mut self, id: u64, stub: &Path) -> Result<Arc<Segment>> {
        let current = self.catalog.read().expect("catalog lock").clone();
        let old = current
            .segments
            .iter()
            .find(|segment| segment.id == id && segment.sealed && segment.remote.is_none())
            .cloned()
            .ok_or_else(|| invalid("the segment is no longer a local sealed segment"))?;
        let mut segment = open_remote(stub, &mut Scanner::default())?;
        if segment.footer_crc != old.footer_crc {
            return Err(invalid("the stub does not describe the segment"));
        }
        segment.compacted = old.compacted;
        let segment = Arc::new(segment);
        self.replace_segment(id, segment.clone());
        old.lease.retire(RETIRED_MOVED);
        Ok(segment)
    }

    /// Replaces a remote segment with its local file, downloaded and checked by the caller at its usual path.
    pub fn recall_swap(&mut self, id: u64) -> Result<Arc<Segment>> {
        let current = self.catalog.read().expect("catalog lock").clone();
        let old = current
            .segments
            .iter()
            .find(|segment| segment.id == id && segment.remote.is_some())
            .cloned()
            .ok_or_else(|| invalid("the segment is no longer in object storage"))?;
        let mut segment = scan_segment(
            &old.path,
            SegmentAccess::Footer,
            &mut Scanner::default(),
            None,
        )?;
        if segment.footer_crc != old.footer_crc {
            return Err(invalid(
                "the downloaded segment differs from the one in object storage",
            ));
        }
        segment.compacted = old.compacted;
        let segment = Arc::new(segment);
        self.replace_segment(id, segment.clone());
        old.lease.retire(RETIRED_RECALLED);
        Ok(segment)
    }

    /// Records a new description of a remote segment (its storage class changed).
    pub fn retier(&mut self, id: u64, remote: Remote) -> Result<()> {
        let current = self.catalog.read().expect("catalog lock").clone();
        let old = current
            .segments
            .iter()
            .find(|segment| segment.id == id && segment.remote.is_some())
            .cloned()
            .ok_or_else(|| invalid("the segment is no longer in object storage"))?;
        update_stub(&stub_path(&old.path), &remote)?;
        let mut segment = (*old).clone();
        segment.remote = Some(Arc::new(remote));
        // The same files: the old entry's lease goes on with the new one.
        self.replace_segment(id, Arc::new(segment));
        Ok(())
    }

    fn replace_segment(&mut self, id: u64, segment: Arc<Segment>) {
        let mut current = self.catalog.write().expect("catalog lock");
        let snapshot = Arc::make_mut(&mut current);
        for entry in &mut snapshot.segments {
            if entry.id == id {
                *entry = segment.clone();
            }
        }
    }
}
