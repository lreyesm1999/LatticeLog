# Block index (`.lidx`) — version 1

An optional file per **sealed** segment that lets a reader skip Records blocks by exact id, exception type, attribute
value, attribute name and numeric range. It is derived data: it can be deleted and rebuilt at any time
(`latticelog index <dir> [--rebuild | --check]`), it is not part of the `.llog` format, and backups do not include it.

**It never changes a result.** The complete predicate is evaluated on every record of every block that is read. A file
that is missing, damaged, of another version or of another segment is ignored. `tools/llog-scan-rust/tests/block_index.rs`
compares indexed queries with exhaustive scans over fresh, compacted, missing, damaged and foreign index files.

Location: `<store>/index/seg-<id:10 digits>.lidx`. Writers create it when they seal, recover or compact a segment,
through a temporary file and a rename, without fsync (a torn file fails its checksum). It is deleted with its segment;
opening a store for writing removes files without a segment. Conventions (`varint`, `string`, little-endian, CRC-32) are
those of `llog-format-v0.md`.

## Header (52 bytes)

| offset | size | field |
|---:|---:|---|
| 0 | 8 | magic `4C 4C 49 58 0D 0A 1A 0A` ("LLIX\r\n\x1a\n") |
| 8 | 2 | version = 1 |
| 10 | 1 | hash_count (1..16; writers use 7) |
| 11 | 1 | 0 |
| 12 | 8 | segment_id |
| 20 | 8 | footer_offset of the segment |
| 28 | 8 | created_unix_nanos of the segment |
| 36 | 4 | payload_crc of the segment's Footer frame |
| 40 | 4 | body length |
| 44 | 4 | crc32(body) |
| 48 | 4 | crc32(bytes 0..47) |

The segment id, its creation time, the footer offset and the footer checksum bind the file to one segment. The footer
alone does not: segments with different values and the same counts, times and lengths have identical footers.

## Body

```
varint n_names; n_names × string                  ; attribute names
varint n_blocks                                   ; Records blocks of the segment, in order
n_blocks × ( varint offset_delta                  ; from the previous block's offset (0 before the first)
             u8 flags                             ; bit 0: ids are in the filter; bit 1: attribute directory present
             varint filter_bytes; filter
             [ varint n_attributes; n_attributes × ( varint name; u8 kinds; [f64 min; f64 max] ) ] )   ; bit 1
```

`kinds`: 1 int64/uint64, 2 float64, 4 UTF-8 string, 8 uuid, 16 null or bool, 32 any other kind (decimal, timestamp,
duration, bytes, array, map, UTF-16 string, or a NaN), 64 the values are in the filter, 128 min and max follow.

- **Directory.** When present it lists every attribute name of the block (at most 256; a block with more has none), so an
  absent name means no record of the block has that attribute.
- **Range.** Written when the attribute has only numbers (and nulls or bools): the smallest and largest value as f64.
  Rounding to f64 keeps order, so comparisons that include the bounds never exclude an exact match.
- **Filter.** A Bloom filter of `10 × keys` bits rounded up to bytes. Bit *i* of a key with hash *h* is
  `(low32(h) + i × (high32(h) | 1)) mod 2^32 mod bits`. No bytes means no keys.

Key bytes are `tag name 00 value`, with an empty name for ids:

| tag | key |
|---|---|
| `t` `o` `c` | trace id (lowercase hex), operation id, correlation id |
| `e` | type of the record's exception (not of its inner exceptions) |
| `s` | string attribute: UTF-8 value |
| `n` | integer attribute: its f64 value (with −0 as 0), 8 bytes |
| `u` | uuid attribute: 16 bytes |

Hash: `s = 0x9E3779B97F4A7C15 xor length`; for each 8-byte little-endian word (the last one zero padded)
`s = (s xor word) × 0xD6E8FEB86659FD93; s = s xor (s >> 32)`; then the splitmix64 finisher (shifts 30, 27, 31;
multipliers `0xBF58476D1CE4E5B9`, `0x94D049BB133111EB`).

## What is indexed (planner v1)

Deterministic and local to the block; it uses no query history. A filter may take up to 1/16 of the block's stored bytes
(at least 64 bytes). Ids and exception types go first. Attributes follow from the fewest to the most distinct values
while they fit, so the attributes that do not fit are the ones that would cost the most. Floating-point values are never
keyed, only ranged. Names and ranges are always kept.

## How a query uses it

| condition | blocks skipped when |
|---|---|
| `trace_id` / `operation_id` / `correlation_id` `=` or `IN` | the segment's footer filter excludes the id, or the block's filter does |
| `exception.type =` or `IN` | the block's filter excludes it |
| `attr.x = literal` or `IN` | no such attribute, no kind that could equal the literal, outside the range, or the filter excludes it |
| `attr.x < <= > >= number` | no such attribute, or the range does not reach the number |
| `attr.x !=`, `EXISTS`, `CONTAINS`, `STARTSWITH` | no such attribute |

`AND` skips a block when one side does, `OR` and `IN` when all do, and a negated condition never does. A numeric literal
is also looked up as text, because the query language compares it with strings by the way it was written.
`stats.pruned_by` in a query reply counts the skipped blocks per reason, and `--explain` lists the index of each condition.

## Limits

The active segment has no file. Its writer builds the same entries in memory, and a server reads them from there until
the segment is sealed and the file written; nothing of it is persisted before. There is no index for text search,
`ctx.*`, spans or parent operations. The filter holds hashes of attribute values, so the `index` folder needs the same access control as the segments.
