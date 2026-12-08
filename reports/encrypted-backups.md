# Cost of encrypting backups

Date: 2026-12-08 · Branch: `enterprise/foundation` · ADR-0015

## Question
How much longer does a backup take when it is encrypted (`--encryption-key-file`), for a full backup and for an
incremental one?

## Method
- One release build (`--features server-pilot,encryption`) in the `llog-interop` Docker image, 2 CPUs
  (`--cpuset-cpus 0-1`), data, backups and keys on `/dev/shm` (tmpfs), so the numbers are CPU cost, not disk.
- Each trial: a fresh server; 4,000 batches × 500 records = 2,000,000 records (85.7 MB of segments) ingested; a
  restart to seal the active segment; then `POST /v1/admin/backup` twice (the first is full, the second finds every
  segment in the first and reuses it) and a verification of the first backup. The server's own `seconds` is reported.
- Plain and encrypted alternate, 5 trials each; medians.
- A first run with 200,000 records (8.6 MB) gave the same proportions.

## Results

| backups | full backup s | incremental s | bytes | records | trials |
|---|---|---|---|---|---|
| plain | 0.612 | 0.570 | 85,711,313 | 2,000,000 | 5 |
| encrypted | 0.773 | 0.090 | 85,731,970 | 2,000,000 | 5 |

## Reading
- **Full backup: +26 % (+0.16 s for 85.7 MB).** An encrypted full backup reads every segment to check it, encrypts
  it, and decrypts the result again to compare its SHA-256: roughly 0.5 GB/s of extra work per core on this machine.
- **Incremental backup: faster when encrypted (0.09 s against 0.57 s).** The two paths check a reused segment
  differently. The plain path reads every block of the hard-linked file and compares its footer; the encrypted path
  decrypts it, which authenticates every byte, and compares the plaintext SHA-256 with the one recorded when the
  segment was first backed up and checked block by block. Both prove the linked file is the one verified before; the
  encrypted one does it without decompressing.
- Encryption adds 35 bytes plus 16 bytes per 64 KiB chunk (21 KB here, 0.025 %).

## Found while measuring
The first plain run gave an incremental backup slower than a full one (1.08 s against 0.60 s): the plain path read
every reused segment twice. Fixed in the same change (the read that compares the footer is also the verification);
the table above is after the fix.

## Caveats
- tmpfs and a 2-CPU container: on a real disk, a full backup is dominated by I/O and the relative cost of encryption
  is smaller; on a CPU-bound machine without spare cores it can be larger.
- One machine (the unstable reference machine, see `ROADMAP.md`); not repeated on other hardware.
- Restore and verification with decryption were run but not timed separately.
