//! Encryption of live segments, frame by frame (ADR-0015, `specs/llog-format-v0.md` §3.7).
//!
//! An encrypted frame's payload is `key ID (8) ‖ nonce (24) ‖ ciphertext ‖ tag (16)`: XChaCha20-Poly1305 over the
//! payload as it would be stored without encryption (so compression comes first), with the associated data
//! `"latticelog.frame.v1\0" ‖ kind ‖ codec ‖ compression ‖ decoded length ‖ record count ‖ key ID`. The frame header's
//! fourth byte is 1 and the segment header sets required feature bit 1, which earlier releases refuse. Nonces are
//! random (192 bits), so one data key can seal any number of frames. The frame checksum covers the sealed bytes, so
//! recovery still finds torn frames without the key.
//!
//! Data keys are registered here once unwrapped (`datakeys`); every reader of the process (`Scanner`) then opens the
//! frames of any segment whose key is registered. The same construction seals whole small files (block indexes).
use std::{
    collections::HashMap,
    io,
    sync::{OnceLock, RwLock},
};

const FRAME_AAD: &[u8] = b"latticelog.frame.v1\0";
/// Header of a whole file sealed with a data key: magic, key ID, nonce; then ciphertext and tag.
const FILE_MAGIC: &[u8; 8] = b"LLSEAL\x00\x01";
const NONCE: usize = 24;
const TAG: usize = 16;

static KEYS: OnceLock<RwLock<HashMap<[u8; 8], [u8; 32]>>> = OnceLock::new();

fn keys() -> &'static RwLock<HashMap<[u8; 8], [u8; 32]>> {
    KEYS.get_or_init(Default::default)
}

/// Makes a data key available to every reader of this process.
pub fn register(id: [u8; 8], key: [u8; 32]) {
    keys().write().expect("data keys").insert(id, key);
    crate::install_frame_opener(open_frame);
}

fn key(id: &[u8]) -> io::Result<[u8; 32]> {
    let id: [u8; 8] = id
        .try_into()
        .map_err(|_| invalid("sealed data too short"))?;
    keys()
        .read()
        .expect("data keys")
        .get(&id)
        .copied()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "data key {} is not available (wrong or missing key-encryption key)",
                    super::hex(&id)
                ),
            )
        })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

/// The data key that seals what a writer writes.
pub struct Sealer {
    id: [u8; 8],
    key: [u8; 32],
}

impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sealer({})", super::hex(&self.id))
    }
}

impl Sealer {
    /// A sealer for a registered key.
    pub fn new(id: [u8; 8], key: [u8; 32]) -> Self {
        register(id, key);
        Self { id, key }
    }

    pub fn id(&self) -> [u8; 8] {
        self.id
    }

    /// The stored payload of a frame whose unencrypted stored bytes are `data`.
    pub fn seal_frame(&self, fields: &[u8; 11], data: &[u8]) -> io::Result<Vec<u8>> {
        let mut aad = Vec::with_capacity(FRAME_AAD.len() + 19);
        aad.extend_from_slice(FRAME_AAD);
        aad.extend_from_slice(fields);
        aad.extend_from_slice(&self.id);
        let mut out = Vec::with_capacity(8 + NONCE + data.len() + TAG);
        out.extend_from_slice(&self.id);
        seal(&self.key, &aad, data, &mut out)?;
        Ok(out)
    }

    /// A whole small file sealed for `purpose` (which the opener must name again).
    pub fn seal_file(&self, purpose: &str, data: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(16 + NONCE + data.len() + TAG);
        out.extend_from_slice(FILE_MAGIC);
        out.extend_from_slice(&self.id);
        let aad = file_aad(purpose, &self.id);
        seal(&self.key, &aad, data, &mut out)?;
        Ok(out)
    }
}

fn file_aad(purpose: &str, id: &[u8]) -> Vec<u8> {
    let mut aad = b"latticelog.sealed-file.v1\0".to_vec();
    aad.extend_from_slice(purpose.as_bytes());
    aad.push(0);
    aad.extend_from_slice(id);
    aad
}

/// A sealer with the data key of the first encrypted frame of the segment at `path`, for completing that segment
/// (recovery seals it, an index rebuild indexes it). `None` when its frames are not encrypted.
pub fn sealer_for_segment(path: &std::path::Path) -> io::Result<Option<Sealer>> {
    use std::io::Read;
    let mut head = [0; 40 + 24 + 8];
    let mut file = std::fs::File::open(path)?;
    let read = file.read(&mut head)?;
    let read = read + file.read(&mut head[read..]).unwrap_or(0);
    if read < 40 || crate::le32(&head[12..16]) & crate::ENCRYPTED_FRAMES == 0 {
        return Ok(None);
    }
    if read < head.len() || head[43] != 1 {
        // An encrypted segment without a complete first frame holds nothing to protect yet.
        return Ok(None);
    }
    let id: [u8; 8] = head[64..72].try_into().expect("key id");
    Ok(Some(Sealer { id, key: key(&id)? }))
}

/// Whether `data` is a file sealed by [`Sealer::seal_file`].
pub fn is_sealed_file(data: &[u8]) -> bool {
    data.starts_with(FILE_MAGIC)
}

/// The content of a sealed file, or an error when the key is missing or the file was changed.
pub fn open_file(purpose: &str, data: &[u8]) -> io::Result<Vec<u8>> {
    if !is_sealed_file(data) || data.len() < 16 + NONCE + TAG {
        return Err(invalid("not a sealed file"));
    }
    let id = &data[8..16];
    let key = key(id)?;
    let mut plain = Vec::new();
    open(&key, &file_aad(purpose, id), &data[16..], &mut plain)?;
    Ok(plain)
}

/// Opens an encrypted frame's payload (installed into the core reader).
fn open_frame(fields: &[u8; 11], stored: &[u8], plain: &mut Vec<u8>) -> io::Result<()> {
    if stored.len() < 8 + NONCE + TAG {
        return Err(invalid("encrypted frame too short"));
    }
    let key = key(&stored[..8])?;
    let mut aad = Vec::with_capacity(FRAME_AAD.len() + 19);
    aad.extend_from_slice(FRAME_AAD);
    aad.extend_from_slice(fields);
    aad.extend_from_slice(&stored[..8]);
    open(&key, &aad, &stored[8..], plain)
}

#[cfg(feature = "encryption")]
pub(super) fn seal(key: &[u8; 32], aad: &[u8], data: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305};
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    out.extend_from_slice(&nonce);
    let start = out.len();
    out.extend_from_slice(data);
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    let tag = cipher
        .encrypt_inout_detached(&nonce.into(), aad, (&mut out[start..]).into())
        .map_err(|_| io::Error::other("encryption failed"))?;
    out.extend_from_slice(&tag);
    Ok(())
}

#[cfg(feature = "encryption")]
pub(super) fn open(
    key: &[u8; 32],
    aad: &[u8],
    sealed: &[u8],
    plain: &mut Vec<u8>,
) -> io::Result<()> {
    use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305};
    let (nonce, rest) = sealed.split_at(NONCE);
    let (ciphertext, tag) = rest.split_at(rest.len() - TAG);
    let nonce: [u8; NONCE] = nonce.try_into().expect("nonce");
    let tag: [u8; TAG] = tag.try_into().expect("tag");
    plain.clear();
    plain.extend_from_slice(ciphertext);
    XChaCha20Poly1305::new(&(*key).into())
        .decrypt_inout_detached(&nonce.into(), aad, plain.as_mut_slice().into(), &tag.into())
        .map_err(|_| {
            invalid("encrypted data failed authentication (changed, truncated or wrong key)")
        })
}

#[cfg(not(feature = "encryption"))]
pub(super) fn seal(_: &[u8; 32], _: &[u8], _: &[u8], _: &mut Vec<u8>) -> io::Result<()> {
    Err(unsupported())
}

#[cfg(not(feature = "encryption"))]
pub(super) fn open(_: &[u8; 32], _: &[u8], _: &[u8], _: &mut Vec<u8>) -> io::Result<()> {
    Err(unsupported())
}

#[cfg(not(feature = "encryption"))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "this build has no encryption support (cargo feature `encryption`)",
    )
}

#[cfg(all(test, feature = "encryption"))]
mod tests {
    use super::*;

    fn fields() -> [u8; 11] {
        [3, 1, 1, 10, 0, 0, 0, 2, 0, 0, 0]
    }

    /// A fresh key for each test: no key is written in the source.
    fn random_key() -> [u8; 32] {
        let mut key = [0; 32];
        getrandom::fill(&mut key).unwrap();
        key
    }

    #[test]
    fn a_sealed_frame_opens_only_unchanged_and_with_its_key() {
        let sealer = Sealer::new([7; 8], random_key());
        let sealed = sealer.seal_frame(&fields(), b"0123456789").unwrap();
        assert_eq!(sealed.len(), 10 + crate::ENCRYPTION_OVERHEAD);
        assert!(
            !sealed.windows(10).any(|w| w == b"0123456789"),
            "no plaintext in the frame"
        );
        let mut plain = Vec::new();
        open_frame(&fields(), &sealed, &mut plain).unwrap();
        assert_eq!(plain, b"0123456789");
        // Another nonce each time.
        assert_ne!(sealer.seal_frame(&fields(), b"0123456789").unwrap(), sealed);
        // Any changed byte, a changed authenticated field, or a truncated payload fails.
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(
                open_frame(&fields(), &changed, &mut plain).is_err(),
                "byte {at}"
            );
        }
        let mut other = fields();
        other[10] = 1;
        assert!(open_frame(&other, &sealed, &mut plain).is_err());
        assert!(open_frame(&fields(), &sealed[..sealed.len() - 1], &mut plain).is_err());
        // An unknown key ID is refused with a clear error.
        let mut unknown = sealed.clone();
        unknown[..8].copy_from_slice(&[1; 8]);
        let error = open_frame(&fields(), &unknown, &mut plain).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn sealed_files_name_their_purpose() {
        let sealer = Sealer::new([8; 8], random_key());
        let sealed = sealer.seal_file("block-index", b"index body").unwrap();
        assert!(is_sealed_file(&sealed));
        assert_eq!(open_file("block-index", &sealed).unwrap(), b"index body");
        assert!(open_file("keys", &sealed).is_err());
    }
}
