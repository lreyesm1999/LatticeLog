//! Segment bytes: header, frames, footer index, bloom filter and manifest lines.
use super::*;

/// Required feature bit 0 (format 0.4): context entries may be compact contexts `ingest`.
pub(super) const COMPACT_INGEST: u32 = 1;

/// Required feature bit 1 (format 0.5): frames may be encrypted.
pub(super) const ENCRYPTED: u32 = crate::ENCRYPTED_FRAMES;

/// A segment header. Writers set format_minor 5 with encrypted frames, 4 when they set another required feature of
/// 0.4, else 3.
pub(super) fn header(id: u64, created: i64, required: u32) -> [u8; 40] {
    let mut header = [0; 40];
    header[..8].copy_from_slice(b"LLOG\r\n\x1a\n");
    header[10] = if required & ENCRYPTED != 0 {
        5
    } else if required == 0 {
        3
    } else {
        4
    };
    header[12..16].copy_from_slice(&required.to_le_bytes());
    header[16] = 3;
    header[20..28].copy_from_slice(&id.to_le_bytes());
    header[28..36].copy_from_slice(&created.to_le_bytes());
    let crc = crc32fast::hash(&header[..36]);
    header[36..].copy_from_slice(&crc.to_le_bytes());
    header
}

/// DEFLATE level of blocks written on ingest and import (COMP-03). With `miniz_oxide`, level 2 stores 11 % less than
/// level 1 on Loghub-2.0 and on the synthetic workload, for about 6 % more import CPU; level 3 saves 16 % for about
/// 15 %. Compaction rewrites blocks at its policy's level.
pub(super) const HOT_LEVEL: u32 = 2;

pub(super) fn frame(
    kind: u8,
    codec: u8,
    count: u32,
    payload: &[u8],
    sealer: Option<&Sealer>,
) -> Result<Vec<u8>> {
    frame_with_level(
        kind,
        codec,
        count,
        payload,
        Compression::new(HOT_LEVEL),
        sealer,
    )
}

/// A frame: compressed when that saves space, then sealed with `sealer` when given (format §3.7).
pub(super) fn frame_with_level(
    kind: u8,
    codec: u8,
    count: u32,
    payload: &[u8],
    level: Compression,
    sealer: Option<&Sealer>,
) -> Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(invalid("frame is too large"));
    }
    let compressed = if kind != 15 && payload.len() > 64 {
        deflate(payload, level)
    } else {
        None
    };
    let data = compressed.as_deref().unwrap_or(payload);
    let compression = u8::from(compressed.is_some());
    let sealed;
    let data = match sealer {
        Some(sealer) => {
            let mut fields = [kind, codec, compression, 0, 0, 0, 0, 0, 0, 0, 0];
            fields[3..7].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            fields[7..11].copy_from_slice(&count.to_le_bytes());
            sealed = sealer.seal_frame(&fields, data)?;
            &sealed[..]
        }
        None => data,
    };
    let mut out = Vec::with_capacity(24 + data.len());
    out.extend([kind, codec, compression, u8::from(sealer.is_some())]);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(crc32fast::hash(data).to_le_bytes());
    out.extend(crc32fast::hash(&out).to_le_bytes());
    out.extend(data);
    Ok(out)
}

/// The data in raw DEFLATE, when that is smaller and within the format's expansion limit.
fn deflate(data: &[u8], level: Compression) -> Option<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), level);
    encoder.write_all(data).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < data.len() && data.len() <= compressed.len() * 1100 + 64)
        .then_some(compressed)
}

pub(super) fn append_footer(
    file: &mut File,
    segment: &mut Segment,
    keys: &HashSet<u64>,
    sealer: Option<&Sealer>,
) -> Result<()> {
    let footer = frame(15, 0, 0, &footer(segment, keys), sealer)?;
    segment.footer_crc = crate::le32(&footer[16..20]);
    let mut out = Vec::with_capacity(footer.len() + 20);
    out.extend_from_slice(&footer);
    out.extend(segment.length.to_le_bytes());
    out.extend([0; 4]);
    out.extend(b"LFLT");
    out.extend(crc32fast::hash(&out[footer.len()..]).to_le_bytes());
    file.write_all(&out)?;
    file.sync_all()?;
    sync_dir(segment.path.parent().unwrap())?;
    segment.sealed = true;
    Ok(())
}

pub(super) fn append_manifest(dir: &Path, segment: &Segment, length: u64) -> Result<()> {
    let mut blocks = segment.blocks.iter().filter(|block| block.kind == 3);
    let first = blocks.clone().next().map_or(0, |block| block.first);
    let last = blocks.next_back().map_or(0, |block| block.last);
    let records: u64 = segment
        .blocks
        .iter()
        .filter(|block| block.kind == 3)
        .map(|block| u64::from(block.count))
        .sum();
    append_history(
        dir,
        json!({ "op": "segment_sealed", "id": segment.id,
        "first_seq": first, "last_seq": last, "records": records, "bytes": length,
        "codec": "Contextual" }),
    )
}

pub(super) fn append_history(dir: &Path, mut entry: Value) -> Result<()> {
    entry["at"] = json!(time_text(now_nanos()));
    let data = serde_json::to_string(&entry)?;
    let mut manifest = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("MANIFEST.jsonl"))?;
    writeln!(manifest, "{:08x} {data}", crc32fast::hash(data.as_bytes()))?;
    manifest.sync_all()?;
    sync_dir(dir)
}

pub(super) fn footer(segment: &Segment, keys: &HashSet<u64>) -> Vec<u8> {
    use wire::{signed, string, var};
    let blocks: Vec<_> = segment
        .blocks
        .iter()
        .filter(|block| block.kind == 3)
        .collect();
    let mut events = BTreeMap::new();
    let mut services = BTreeSet::new();
    let mut levels = [0u64; 25];
    let own: Vec<_> = blocks
        .iter()
        .map(|block| match &block.names {
            BlockNames::Counted { events, services } => (events, services),
            _ => unreachable!("a footer is written from blocks counted by this writer"),
        })
        .collect();
    for (&block, (block_events, block_services)) in blocks.iter().zip(&own) {
        for (key, &count) in *block_events {
            *events.entry(key).or_insert(0u64) += u64::from(count);
        }
        services.extend(block_services.iter());
        for (total, count) in levels.iter_mut().zip(block.levels) {
            *total += u64::from(count);
        }
    }
    let mut out = Vec::new();
    var(&mut out, levels.iter().sum());
    signed(&mut out, blocks.iter().map(|b| b.min).min().unwrap_or(0));
    signed(&mut out, blocks.iter().map(|b| b.max).max().unwrap_or(0));
    var(&mut out, blocks.first().map_or(0, |b| b.first));
    var(&mut out, blocks.last().map_or(0, |b| b.last));
    var(&mut out, events.len() as u64);
    for ((id, name), &n) in &events {
        var(&mut out, u64::from(*id));
        string(&mut out, name);
        var(&mut out, n);
    }
    var(&mut out, levels.iter().filter(|&&n| n != 0).count() as u64);
    for (level, &n) in levels.iter().enumerate().filter(|(_, n)| **n != 0) {
        out.push(level as u8);
        var(&mut out, n);
    }
    var(&mut out, services.len() as u64);
    for name in &services {
        string(&mut out, name);
    }
    var(&mut out, segment.blocks.len() as u64);
    for block in segment.blocks.iter() {
        var(&mut out, block.offset);
        var(&mut out, block.length);
        out.push(block.kind);
        var(&mut out, u64::from(block.count));
        signed(&mut out, block.min);
        signed(&mut out, block.max);
        var(&mut out, block.first);
        var(&mut out, block.last);
    }
    write_bloom(&mut out, keys);
    let catalog = catalog_bytes(
        &segment.schemas,
        &segment.contexts,
        segment.required & COMPACT_INGEST != 0,
    );
    let compressed = if catalog.len() > 64 {
        deflate(&catalog, Compression::default())
    } else {
        None
    };
    let mut catalog_meta = vec![u8::from(compressed.is_some())];
    var(&mut catalog_meta, catalog.len() as u64);
    let catalog = compressed.unwrap_or(catalog);
    var(&mut out, (catalog_meta.len() + catalog.len()) as u64);
    out.extend(catalog_meta);
    out.extend(catalog);

    let mut summary = Vec::new();
    var(&mut summary, blocks.len() as u64);
    for (block, (block_events, block_services)) in blocks.into_iter().zip(own) {
        var(&mut summary, u64::from(block.mask()));
        write_set(
            &mut summary,
            events.keys().map(|key| block_events.contains_key(*key)),
        );
        write_set(
            &mut summary,
            services.iter().map(|name| block_services.contains(*name)),
        );
    }
    var(&mut out, 1);
    var(&mut out, summary.len() as u64);
    out.extend(summary);
    out
}

pub(super) fn write_bloom(out: &mut Vec<u8>, keys: &HashSet<u64>) {
    if keys.is_empty() {
        wire::var(out, 0);
        return;
    }
    let n = keys.len() as f64;
    let ln2 = std::f64::consts::LN_2;
    let bits = ((-n * 0.01f64.ln() / (ln2 * ln2)).ceil() as u32)
        .clamp(64, 64 * 1024 * 1024)
        .next_multiple_of(8);
    let count = ((f64::from(bits) / n * ln2).round() as u8).clamp(1, 16);
    wire::var(out, u64::from(bits));
    out.push(count);
    let start = out.len();
    out.resize(start + bits as usize / 8, 0);
    for &key in keys {
        let first = key as u32;
        let step = (key >> 32) as u32 | 1;
        for i in 0..u32::from(count) {
            let bit = first.wrapping_add(i.wrapping_mul(step)) % bits;
            out[start + (bit >> 3) as usize] |= 1 << (bit & 7);
        }
    }
}

pub(super) fn write_set(out: &mut Vec<u8>, present: impl Iterator<Item = bool>) {
    let entries: Vec<_> = present
        .enumerate()
        .filter_map(|(i, yes)| yes.then_some(i))
        .collect();
    wire::var(out, (entries.len() as u64) << 1);
    let mut next = 0;
    for entry in entries {
        wire::var(out, (entry - next) as u64);
        next = entry + 1;
    }
}

pub(super) fn write_schemas<'a>(
    out: &mut Vec<u8>,
    schemas: impl ExactSizeIterator<Item = &'a Schema>,
) {
    wire::var(out, schemas.len() as u64);
    for schema in schemas {
        out.extend_from_slice(&schema.encoded);
    }
}

/// The complete catalog of a segment as the footer stores it (format §7.3), before compression. With `compact`,
/// contexts `ingest` take their compact form.
pub(super) fn catalog_bytes(schemas: &Schemas, contexts: &Contexts, compact: bool) -> Vec<u8> {
    let mut catalog = Vec::new();
    write_schemas(&mut catalog, schemas.iter());
    wire::var(&mut catalog, contexts.len() as u64);
    let mut writer = wire::ContextWriter::new(compact);
    for reference in 1..=contexts.len() {
        writer.write(contexts, reference, &mut catalog);
    }
    catalog
}
