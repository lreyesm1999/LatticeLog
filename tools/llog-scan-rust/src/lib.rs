//! Experimental projected scans of sealed .llog v0 segments.

mod index;
mod records;
#[cfg(feature = "server-pilot")]
pub mod server;

use index::Index;
use records::Catalog;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;
use zlib_rs::{Inflate, InflateFlush, Status};

type Result<T> = io::Result<T>;
const MAX_PAYLOAD: usize = 64 * 1024 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Event {
    pub sequence: u64,
    pub timestamp: i64,
    pub severity: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    pub min_severity: u8,
    pub since: Option<i64>,
    pub until: Option<i64>,
}

impl Filter {
    fn contains(self, timestamp: i64, severity: u8) -> bool {
        severity >= self.min_severity
            && self.since.is_none_or(|since| timestamp >= since)
            && self.until.is_none_or(|until| timestamp <= until)
    }
}

/// Reuse a scanner per worker to retain the compressed and decompressed block buffers across runs.
pub struct Scanner {
    stored: Vec<u8>,
    opened: Vec<u8>,
    decoded: Vec<u8>,
    /// Raw DEFLATE reader (zlib-rs; the writers use flate2, same stream format).
    inflater: Inflate,
}

/// Bytes an encrypted frame adds to its payload (format §3.7): key ID (8), nonce (24) and tag (16).
pub const ENCRYPTION_OVERHEAD: usize = 48;

/// Opens the payload of an encrypted frame into `plain`. `fields` are the frame's kind, codec, compression flag,
/// decoded length and record count (11 bytes), which the payload's authentication covers.
pub type FrameOpener = fn(fields: &[u8; 11], stored: &[u8], plain: &mut Vec<u8>) -> Result<()>;

static FRAME_OPENER: OnceLock<FrameOpener> = OnceLock::new();

/// Lets every [`Scanner`] of this process read encrypted frames (the server installs it when it has data keys).
pub fn install_frame_opener(opener: FrameOpener) {
    let _ = FRAME_OPENER.set(opener);
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IndexedStats {
    pub records: u64,
    pub blocks: u64,
    pub blocks_pruned: u64,
    pub segment_pruned: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            stored: Vec::new(),
            opened: Vec::new(),
            decoded: Vec::new(),
            inflater: Inflate::new(false, 15),
        }
    }
}

impl Scanner {
    /// Visit matching event projections in file order and return the number of scanned records.
    /// Callers must discard results on error. The footer's index and optional extensions are not interpreted.
    pub fn scan(
        &mut self,
        path: impl AsRef<Path>,
        filter: Filter,
        mut emit: impl FnMut(Event),
    ) -> Result<u64> {
        let (mut input, footer_at, trailer_at) = open_segment(path.as_ref())?;
        input.seek(SeekFrom::Start(40))?;

        let mut position = 40;
        let mut catalog = Catalog::default();
        let mut scanned = 0;
        while position < trailer_at {
            if trailer_at - position < 24 {
                return Err(invalid("truncated frame header"));
            }
            let frame = Frame::read(&mut input)?;
            let next = position + 24 + frame.stored as u64;
            if (position == footer_at) != (frame.kind == 15)
                || (frame.kind == 15 && next != trailer_at)
                || (position < footer_at && next > footer_at)
                || next > trailer_at
            {
                return Err(invalid("frame does not fit the sealed segment"));
            }
            let payload = self.payload(&mut input, &frame)?;
            match frame.kind {
                1 => catalog.schemas(payload)?,
                2 => catalog.contexts(payload)?,
                3 => {
                    catalog.records(payload, frame.codec, frame.records, filter, &mut emit)?;
                    scanned += u64::from(frame.records);
                }
                15 => return Ok(scanned),
                _ => unreachable!(),
            }
            position = next;
        }
        Err(invalid("missing footer"))
    }

    /// Visit matches using the footer index. Skipped payloads are not read or verified.
    /// Callers must discard results on error.
    pub fn scan_indexed(
        &mut self,
        path: impl AsRef<Path>,
        filter: Filter,
        mut emit: impl FnMut(Event),
    ) -> Result<IndexedStats> {
        let (mut input, footer_at, trailer_at) = open_segment(path.as_ref())?;
        input.seek(SeekFrom::Start(footer_at))?;
        let footer = Frame::read(&mut input)?;
        if footer.kind != 15 || 24 + footer.stored as u64 != trailer_at - footer_at {
            return Err(invalid("frame does not fit the sealed segment"));
        }
        let index = Index::read(self.payload(&mut input, &footer)?, footer_at)?;
        let mut stats = IndexedStats::default();
        if !index.may_match(filter) {
            stats.segment_pruned = true;
            return Ok(stats);
        }
        let last_match = index
            .entries
            .iter()
            .rposition(|entry| entry.may_match(filter));
        let mut catalog = Catalog::default();
        let mut position = trailer_at;
        for (i, entry) in index.entries.iter().enumerate() {
            if entry.kind == 3 && !entry.may_match(filter) {
                stats.blocks_pruned += 1;
                continue;
            }
            // Only catalog entries up to the last relevant record block are needed.
            if last_match.is_none_or(|last| i > last) {
                continue;
            }
            if position != entry.offset {
                input.seek(SeekFrom::Start(entry.offset))?;
            }
            let frame = Frame::read(&mut input)?;
            if frame.kind != entry.kind
                || frame.records != entry.records
                || 24 + frame.stored as u64 != entry.length
            {
                return Err(invalid("frame header disagrees with the footer directory"));
            }
            let payload = self.payload(&mut input, &frame)?;
            position = entry.offset + entry.length;
            match frame.kind {
                1 => catalog.schemas(payload)?,
                2 => catalog.contexts(payload)?,
                3 => {
                    catalog.records(payload, frame.codec, frame.records, filter, &mut emit)?;
                    stats.records += u64::from(frame.records);
                    stats.blocks += 1;
                }
                _ => unreachable!(),
            }
        }
        Ok(stats)
    }

    fn payload(&mut self, input: &mut impl Read, frame: &Frame) -> Result<&[u8]> {
        self.stored.resize(frame.stored, 0);
        input.read_exact(&mut self.stored)?;
        if crc32fast::hash(&self.stored) != frame.crc {
            return Err(invalid("frame payload checksum mismatch"));
        }
        let data: &[u8] = if frame.encrypted {
            let opener = FRAME_OPENER.get().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the segment is encrypted and this program has no data key for it",
                )
            })?;
            opener(&frame.fields(), &self.stored, &mut self.opened)?;
            &self.opened
        } else {
            &self.stored
        };
        if frame.compression == 0 {
            if data.len() != frame.decoded {
                return Err(invalid("frame payload length mismatch"));
            }
            return Ok(data);
        }
        self.decoded.resize(frame.decoded + 1, 0);
        self.inflater.reset(false);
        let status = self
            .inflater
            .decompress(data, &mut self.decoded, InflateFlush::Finish)
            .map_err(|_| invalid("invalid raw deflate stream"))?;
        if status != Status::StreamEnd
            || self.inflater.total_in() != data.len() as u64
            || self.inflater.total_out() != frame.decoded as u64
        {
            return Err(invalid("deflate size mismatch"));
        }
        Ok(&self.decoded[..frame.decoded])
    }
}

/// Required feature bit 1 (format 0.5): frames may be encrypted (§3.7).
pub const ENCRYPTED_FRAMES: u32 = 2;

/// Required features this reader knows (format §2.1): bit 0, compact contexts `ingest` (format 0.4); bit 1, encrypted
/// frames (format 0.5), which need a data key at run time.
pub const SUPPORTED_REQUIRED: u32 = 1 | ENCRYPTED_FRAMES;

fn open_segment(path: &Path) -> Result<(BufReader<File>, u64, u64)> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    if length < 40 + 24 + 20 || length > i64::MAX as u64 {
        return Err(invalid("invalid sealed segment length"));
    }
    let mut header = [0; 40];
    file.read_exact(&mut header)?;
    if &header[..8] != b"LLOG\r\n\x1a\n" || !valid_crc(&header, 36) {
        return Err(invalid("invalid segment header"));
    }
    if header[8..10] != [0, 0] || le32(&header[12..16]) & !SUPPORTED_REQUIRED != 0 {
        return Err(invalid(
            "unsupported segment major version or required features",
        ));
    }
    let trailer_at = length - 20;
    file.seek(SeekFrom::Start(trailer_at))?;
    let mut trailer = [0; 20];
    file.read_exact(&mut trailer)?;
    if &trailer[12..16] != b"LFLT" || !valid_crc(&trailer, 16) {
        return Err(invalid("segment is unsealed or has a corrupt trailer"));
    }
    let footer_at = u64::from_le_bytes(trailer[..8].try_into().unwrap());
    if !(40..=trailer_at - 24).contains(&footer_at) {
        return Err(invalid("invalid footer offset"));
    }
    // Avoid reading the first body page just to inspect a segment that the index may rule out.
    Ok((
        BufReader::with_capacity(64 * 1024, file),
        footer_at,
        trailer_at,
    ))
}

struct Frame {
    kind: u8,
    codec: u8,
    compression: u8,
    /// The payload is sealed with a data key (format §3.7).
    encrypted: bool,
    stored: usize,
    decoded: usize,
    records: u32,
    crc: u32,
}

impl Frame {
    fn read(input: &mut impl Read) -> Result<Self> {
        let mut bytes = [0; 24];
        input.read_exact(&mut bytes)?;
        if !valid_crc(&bytes, 20) {
            return Err(invalid("frame header checksum mismatch"));
        }
        let frame = Self {
            kind: bytes[0],
            codec: bytes[1],
            compression: bytes[2],
            encrypted: bytes[3] == 1,
            stored: le32(&bytes[4..8]) as usize,
            decoded: le32(&bytes[8..12]) as usize,
            records: le32(&bytes[12..16]),
            crc: le32(&bytes[16..20]),
        };
        let overhead = if frame.encrypted {
            ENCRYPTION_OVERHEAD
        } else {
            0
        };
        if !matches!(frame.kind, 1..=3 | 15)
            || frame.codec > 2
            || frame.compression > 1
            || bytes[3] > 1
            || frame.stored > MAX_PAYLOAD + overhead
            || frame.stored < overhead
            || frame.decoded > MAX_PAYLOAD
            || frame.records > 1_000_000
            || (frame.compression == 0 && frame.stored != frame.decoded + overhead)
            || (frame.compression == 1
                && frame.decoded as u64 > (frame.stored - overhead) as u64 * 1100 + 64)
        {
            return Err(invalid("invalid frame fields or size"));
        }
        Ok(frame)
    }

    /// Kind, codec, compression, decoded length and record count: what an encrypted payload authenticates.
    fn fields(&self) -> [u8; 11] {
        let mut fields = [0; 11];
        fields[0] = self.kind;
        fields[1] = self.codec;
        fields[2] = self.compression;
        fields[3..7].copy_from_slice(&(self.decoded as u32).to_le_bytes());
        fields[7..11].copy_from_slice(&self.records.to_le_bytes());
        fields
    }
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

fn valid_crc(bytes: &[u8], crc_offset: usize) -> bool {
    crc32fast::hash(&bytes[..crc_offset]) == le32(&bytes[crc_offset..])
}

/// Timestamp, severity and order-sensitive digest for comparing projected query results.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Summary {
    pub scanned: u64,
    pub matched: u64,
    pub digest: u64,
    pub blocks_scanned: u64,
    pub blocks_pruned: u64,
    pub segments_pruned: u64,
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            scanned: 0,
            matched: 0,
            digest: 0xcbf2_9ce4_8422_2325,
            blocks_scanned: 0,
            blocks_pruned: 0,
            segments_pruned: 0,
        }
    }
}

impl Summary {
    pub fn add(&mut self, event: Event) {
        self.matched += 1;
        for value in [
            event.sequence,
            event.timestamp as u64,
            u64::from(event.severity),
        ] {
            self.digest = (self.digest ^ value).wrapping_mul(0x100_0000_01b3);
        }
    }
}
