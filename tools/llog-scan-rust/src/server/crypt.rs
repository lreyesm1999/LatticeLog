//! Encryption of backups and retention archives (ADR-0015).
//!
//! Files are encrypted with XChaCha20-Poly1305 in the STREAM construction (`aead-stream`, big-endian 32-bit counter
//! and last-chunk flag): plaintext is cut into 64 KiB chunks, each sealed with its own nonce, so files of any size
//! are processed without holding them in memory, and truncation, reordering or appended data fail authentication.
//!
//! An encrypted file is a 35-byte header (`LLENC\0\x01\0`, the 8-byte key ID, the 19-byte random nonce prefix)
//! followed by the chunks (64 KiB + 16-byte tag; the last one may be shorter). The header is the associated data of
//! every chunk. Live segments are not encrypted: use disk encryption for the data directory.
//!
//! A key file holds one or more base64 keys of 32 bytes, one per line (`#` starts a comment). The first key encrypts;
//! all of them decrypt, so rotating means putting a new key first (`latticelog-server keygen --rotate`).
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};

/// Suffix of encrypted files in backups and archives.
pub const SUFFIX: &str = ".enc";
pub const ALGORITHM: &str = "xchacha20poly1305-stream-be32-64k";
const MAGIC: &[u8; 8] = b"LLENC\x00\x01\x00";
#[cfg_attr(not(feature = "encryption"), allow(dead_code))]
const CHUNK: usize = 64 * 1024;
#[cfg_attr(not(feature = "encryption"), allow(dead_code))]
const TAG: usize = 16;
const NONCE: usize = 19;
const HEADER: usize = MAGIC.len() + 8 + NONCE;

pub struct Keyring {
    /// The first key encrypts; every key decrypts.
    keys: Vec<([u8; 8], [u8; 32])>,
}

/// Length and SHA-256 of the plaintext that went through an encryption or a decryption.
#[derive(Debug, PartialEq, Eq)]
pub struct Digest {
    pub bytes: u64,
    pub sha256: String,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn key_id(key: &[u8; 32]) -> [u8; 8] {
    use sha2::{Digest as _, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"latticelog.key-id.v1\0");
    hash.update(key);
    hash.finalize()[..8].try_into().expect("8 bytes")
}

impl Keyring {
    /// Reads a key file. On Unix the file must not be readable by group or others, as with SSH keys.
    pub fn load(path: &Path) -> io::Result<Self> {
        imp::available()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
                return Err(invalid(format!(
                    "{} must be readable by its owner only (chmod 600)",
                    path.display()
                )));
            }
        }
        Self::parse(&fs::read_to_string(path)?)
    }

    pub(super) fn parse(text: &str) -> io::Result<Self> {
        use base64::Engine;
        let mut keys = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let key: [u8; 32] = base64::engine::general_purpose::STANDARD
                .decode(line)
                .ok()
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or_else(|| {
                    invalid(format!(
                        "line {} of the key file is not a base64 key of 32 bytes",
                        number + 1
                    ))
                })?;
            keys.push((key_id(&key), key));
        }
        if keys.is_empty() {
            return Err(invalid("the key file holds no key"));
        }
        Ok(Self { keys })
    }

    /// Fails when this build cannot encrypt (cargo feature `encryption`).
    pub fn available() -> io::Result<()> {
        imp::available()
    }

    /// Hex ID of the key that encrypts (not secret: derived from the key with a one-way hash).
    pub fn active_id(&self) -> String {
        super::hex(&self.keys[0].0)
    }

    pub fn ids(&self) -> Vec<String> {
        self.keys.iter().map(|(id, _)| super::hex(id)).collect()
    }

    /// The key that encrypts, with its ID (key-encryption key of live data, `datakeys`).
    pub(super) fn active_key(&self) -> ([u8; 8], [u8; 32]) {
        self.keys[0]
    }

    /// A key by its hex ID.
    pub(super) fn key(&self, id: &str) -> Option<[u8; 32]> {
        self.keys
            .iter()
            .find(|(key, _)| super::hex(key) == id)
            .map(|(_, key)| *key)
    }

    pub fn has(&self, id: &str) -> bool {
        self.keys.iter().any(|(key, _)| super::hex(key) == id)
    }

    /// Encrypts `input` into `output` with the active key.
    pub fn encrypt(&self, input: &mut dyn Read, output: &mut dyn Write) -> io::Result<Digest> {
        let (id, key) = &self.keys[0];
        let mut header = [0; HEADER];
        header[..8].copy_from_slice(MAGIC);
        header[8..16].copy_from_slice(id);
        getrandom::fill(&mut header[16..]).map_err(|error| io::Error::other(error.to_string()))?;
        output.write_all(&header)?;
        imp::encrypt(key, &header, input, output)
    }

    /// Decrypts `input` into `output`, authenticating every chunk. Output written before a failure must be discarded.
    pub fn decrypt(&self, input: &mut dyn Read, output: &mut dyn Write) -> io::Result<Digest> {
        let mut header = [0; HEADER];
        input.read_exact(&mut header).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                invalid("not an encrypted LatticeLog file (too short)")
            } else {
                error
            }
        })?;
        if &header[..8] != MAGIC {
            return Err(invalid("not an encrypted LatticeLog file"));
        }
        let key = self
            .keys
            .iter()
            .find(|(id, _)| id[..] == header[8..16])
            .map(|(_, key)| key)
            .ok_or_else(|| {
                invalid(format!(
                    "encrypted with key {}, which is not in the key file",
                    super::hex(&header[8..16])
                ))
            })?;
        imp::decrypt(key, &header, input, output)
    }

    pub fn encrypt_file(&self, from: &Path, to: &Path) -> io::Result<Digest> {
        let mut output = BufWriter::new(OpenOptions::new().write(true).create_new(true).open(to)?);
        let digest = self.encrypt(&mut BufReader::new(File::open(from)?), &mut output)?;
        output
            .into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        Ok(digest)
    }

    pub fn encrypt_bytes_to(&self, bytes: &[u8], to: &Path) -> io::Result<Digest> {
        let mut output = BufWriter::new(OpenOptions::new().write(true).create_new(true).open(to)?);
        let digest = self.encrypt(&mut &bytes[..], &mut output)?;
        output
            .into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        Ok(digest)
    }

    pub fn decrypt_file(&self, from: &Path, to: &Path) -> io::Result<Digest> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600); // decrypted log data: readable by this user only
        }
        let mut output = BufWriter::new(options.open(to)?);
        let result = self.decrypt(&mut BufReader::new(File::open(from)?), &mut output);
        match result {
            Ok(digest) => {
                output
                    .into_inner()
                    .map_err(|error| error.into_error())?
                    .sync_all()?;
                Ok(digest)
            }
            Err(error) => {
                drop(output);
                let _ = fs::remove_file(to);
                Err(error)
            }
        }
    }

    /// Authenticates a whole encrypted file without writing the plaintext anywhere.
    pub fn check_file(&self, path: &Path) -> io::Result<Digest> {
        self.decrypt(&mut BufReader::new(File::open(path)?), &mut io::sink())
    }
}

/// Key ID in an encrypted file's header, without decrypting it.
pub fn file_key_id(path: &Path) -> io::Result<String> {
    let mut header = [0; HEADER];
    File::open(path)?.read_exact(&mut header)?;
    if &header[..8] != MAGIC {
        return Err(invalid("not an encrypted LatticeLog file"));
    }
    Ok(super::hex(&header[8..16]))
}

/// Creates a key file with one new key, or (`rotate`) puts a new key first in an existing one, keeping the old keys
/// for decryption. The file is replaced atomically and, on Unix, readable by its owner only. Returns the new key's ID.
pub fn generate(path: &Path, rotate: bool) -> io::Result<String> {
    use base64::Engine;
    imp::available()?;
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|error| io::Error::other(error.to_string()))?;
    let id = super::hex(&key_id(&key));
    let mut text = format!(
        "# LatticeLog encryption key {id}, created {}. The first key encrypts; keep the others to read older files.\n{}\n",
        super::time_text(super::now_nanos()),
        base64::engine::general_purpose::STANDARD.encode(key)
    );
    if rotate {
        let existing = fs::read_to_string(path)?;
        Keyring::parse(&existing)?;
        text.push_str(&existing);
    } else if path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the key file exists; use --rotate to add a key to it",
        ));
    }
    let staging = path.with_extension("tmp");
    let _ = fs::remove_file(&staging);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&staging)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&staging, path)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        super::store::sync_dir(parent)?;
    }
    Ok(id)
}

/// Reads until `buffer` is full or the input ends; returns how much was read.
#[cfg_attr(not(feature = "encryption"), allow(dead_code))]
fn fill(input: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

#[cfg(feature = "encryption")]
mod imp {
    use super::{CHUNK, Digest, TAG, fill, invalid};
    use aead_stream::{DecryptorBE32, EncryptorBE32};
    use chacha20poly1305::XChaCha20Poly1305;
    use sha2::{Digest as _, Sha256};
    use std::io::{self, Read, Write};

    pub fn available() -> io::Result<()> {
        Ok(())
    }

    fn nonce(header: &[u8]) -> [u8; super::NONCE] {
        header[16..].try_into().expect("nonce prefix")
    }

    pub fn encrypt(
        key: &[u8; 32],
        header: &[u8],
        input: &mut dyn Read,
        output: &mut dyn Write,
    ) -> io::Result<Digest> {
        let mut stream =
            EncryptorBE32::<XChaCha20Poly1305>::new(&(*key).into(), &nonce(header).into());
        let mut hash = Sha256::new();
        let mut bytes = 0u64;
        let mut current = vec![0; CHUNK];
        let read = fill(input, &mut current)?;
        current.truncate(read);
        loop {
            let mut next = vec![0; CHUNK];
            let read = fill(input, &mut next)?;
            next.truncate(read);
            hash.update(&current);
            bytes += current.len() as u64;
            if next.is_empty() {
                stream
                    .encrypt_last_in_place(header, &mut current)
                    .map_err(|_| io::Error::other("encryption failed"))?;
                output.write_all(&current)?;
                break;
            }
            current.reserve(TAG);
            stream
                .encrypt_next_in_place(header, &mut current)
                .map_err(|_| io::Error::other("encryption failed: file too large"))?;
            output.write_all(&current)?;
            current = next;
        }
        output.flush()?;
        Ok(Digest {
            bytes,
            sha256: super::super::hex(&hash.finalize()),
        })
    }

    pub fn decrypt(
        key: &[u8; 32],
        header: &[u8],
        input: &mut dyn Read,
        output: &mut dyn Write,
    ) -> io::Result<Digest> {
        let failed = || {
            invalid(
                "authentication failed: the file was modified or truncated, or the key is wrong",
            )
        };
        let mut stream =
            DecryptorBE32::<XChaCha20Poly1305>::new(&(*key).into(), &nonce(header).into());
        let mut hash = Sha256::new();
        let mut bytes = 0u64;
        let mut current = vec![0; CHUNK + TAG];
        let read = fill(input, &mut current)?;
        current.truncate(read);
        loop {
            if current.len() < TAG {
                return Err(failed());
            }
            let mut next = vec![0; CHUNK + TAG];
            let read = fill(input, &mut next)?;
            next.truncate(read);
            if next.is_empty() {
                stream
                    .decrypt_last_in_place(header, &mut current)
                    .map_err(|_| failed())?;
                hash.update(&current);
                bytes += current.len() as u64;
                output.write_all(&current)?;
                break;
            }
            stream
                .decrypt_next_in_place(header, &mut current)
                .map_err(|_| failed())?;
            hash.update(&current);
            bytes += current.len() as u64;
            output.write_all(&current)?;
            current = next;
        }
        output.flush()?;
        Ok(Digest {
            bytes,
            sha256: super::super::hex(&hash.finalize()),
        })
    }
}

#[cfg(not(feature = "encryption"))]
mod imp {
    use super::Digest;
    use std::io::{self, Read, Write};

    pub fn available() -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this build has no encryption support (cargo feature `encryption`)",
        ))
    }

    pub fn encrypt(
        _: &[u8; 32],
        _: &[u8],
        _: &mut dyn Read,
        _: &mut dyn Write,
    ) -> io::Result<Digest> {
        available().map(|()| unreachable!())
    }

    pub fn decrypt(
        _: &[u8; 32],
        _: &[u8],
        _: &mut dyn Read,
        _: &mut dyn Write,
    ) -> io::Result<Digest> {
        available().map(|()| unreachable!())
    }
}

#[cfg(all(test, feature = "encryption"))]
mod tests {
    use super::*;

    fn ring(lines: &[[u8; 32]]) -> Keyring {
        use base64::Engine;
        let text: String = lines
            .iter()
            .map(|key| base64::engine::general_purpose::STANDARD.encode(key) + "\n")
            .collect();
        Keyring::parse(&format!("# comment\n\n{text}")).unwrap()
    }

    fn seal(keys: &Keyring, plain: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        keys.encrypt(&mut &plain[..], &mut out).unwrap();
        out
    }

    fn open(keys: &Keyring, sealed: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        keys.decrypt(&mut &sealed[..], &mut out).map(|_| out)
    }

    #[test]
    fn round_trips_every_chunk_boundary() {
        let keys = ring(&[[7; 32]]);
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK, 3 * CHUNK + 5] {
            let plain: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let sealed = seal(&keys, &plain);
            let chunks = size.div_ceil(CHUNK).max(1);
            assert_eq!(sealed.len(), HEADER + size + chunks * TAG, "size {size}");
            assert_eq!(open(&keys, &sealed).unwrap(), plain, "size {size}");
            // Two encryptions of the same data differ (random nonce).
            assert_ne!(seal(&keys, &plain), sealed);
        }
    }

    #[test]
    fn any_change_truncation_or_extension_is_detected() {
        let keys = ring(&[[7; 32]]);
        let plain = vec![42; 2 * CHUNK + 100];
        let sealed = seal(&keys, &plain);
        for position in [0, 9, 20, HEADER, HEADER + CHUNK, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[position] ^= 1;
            assert!(open(&keys, &bad).is_err(), "flip at {position}");
        }
        // Cut exactly after a full chunk: the remaining last chunk was not sealed as the last one.
        assert!(open(&keys, &sealed[..HEADER + CHUNK + TAG]).is_err());
        assert!(open(&keys, &sealed[..sealed.len() - 1]).is_err());
        let mut longer = sealed.clone();
        longer.extend_from_slice(&[0; 20]);
        assert!(open(&keys, &longer).is_err());
        // Chunks swapped.
        let mut swapped = sealed.clone();
        let (a, b) = (HEADER, HEADER + CHUNK + TAG);
        let first = sealed[a..b].to_vec();
        swapped[a..b].copy_from_slice(&sealed[b..b + CHUNK + TAG]);
        swapped[b..b + CHUNK + TAG].copy_from_slice(&first);
        assert!(open(&keys, &swapped).is_err());
    }

    #[test]
    fn rotation_keeps_old_keys_for_reading_only() {
        let old = ring(&[[1; 32]]);
        let sealed_old = seal(&old, b"old");
        let rotated = ring(&[[2; 32], [1; 32]]);
        assert_eq!(open(&rotated, &sealed_old).unwrap(), b"old");
        let sealed_new = seal(&rotated, b"new");
        assert_eq!(sealed_new[8..16], key_id(&[2; 32]));
        let error = open(&old, &sealed_new).unwrap_err();
        assert!(error.to_string().contains("not in the key file"), "{error}");
        // A key with the right ID but different bytes cannot exist; a wrong key under a forged ID fails the tag.
        let mut forged = sealed_new.clone();
        forged[8..16].copy_from_slice(&key_id(&[1; 32]));
        assert!(open(&rotated, &forged).is_err());
    }

    #[test]
    fn key_files() {
        assert!(Keyring::parse("").is_err());
        assert!(Keyring::parse("bm90IDMyIGJ5dGVz\n").is_err());
        let dir = std::env::temp_dir().join(format!("llog-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("backup.key");
        let first = generate(&path, false).unwrap();
        assert!(generate(&path, false).is_err());
        let second = generate(&path, true).unwrap();
        let keys = Keyring::load(&path).unwrap();
        assert_eq!(keys.ids(), vec![second.clone(), first]);
        assert_eq!(keys.active_id(), second);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(Keyring::load(&path).is_err());
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
