//! Where the server's TLS identity comes from: a PFX (PKCS#12) with its password, a PEM certificate chain with its
//! PKCS#8 key, or a self-signed certificate that the server generates once in its data folder.
//!
//! Nothing here implements cryptography: certificates are made by `rcgen` and served by the platform's TLS library
//! (`native-tls`: OpenSSL on Linux, Secure Transport on macOS, SChannel on Windows).
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// A TLS identity to serve with.
#[derive(Clone, Debug)]
pub enum Source {
    Pfx { path: PathBuf, password: String },
    Pem { cert: PathBuf, key: PathBuf },
}

impl Source {
    pub fn acceptor(&self) -> io::Result<tokio_native_tls::TlsAcceptor> {
        let identity = self.identity()?;
        let acceptor = native_tls::TlsAcceptor::builder(identity)
            .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
            .build()
            .map_err(io::Error::other)?;
        Ok(tokio_native_tls::TlsAcceptor::from(acceptor))
    }

    /// Loads the identity, with the file named in the error.
    pub fn identity(&self) -> io::Result<native_tls::Identity> {
        match self {
            Source::Pfx { path, password } => {
                let bytes = read(path)?;
                native_tls::Identity::from_pkcs12(&bytes, password).map_err(|error| {
                    invalid_data(format!(
                        "{}: not a PFX this password opens ({error})",
                        path.display()
                    ))
                })
            }
            Source::Pem { cert, key } => {
                let (chain, private) = (read(cert)?, read(key)?);
                native_tls::Identity::from_pkcs8(&chain, &private).map_err(|error| {
                    invalid_data(format!(
                        "{} and {}: not a PEM certificate chain and its PKCS#8 key ({error})",
                        cert.display(),
                        key.display()
                    ))
                })
            }
        }
    }
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    fs::read(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}

fn invalid_data(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Days a generated self-signed certificate is valid (the 397-day limit browsers apply to public certificates).
pub const SELF_SIGNED_DAYS: i64 = 397;

/// The self-signed certificate of a data folder: `tls/cert.pem` and `tls/key.pem` (owner-only on Unix).
pub fn self_signed_paths(data: &Path) -> (PathBuf, PathBuf) {
    let dir = data.join("tls");
    (dir.join("cert.pem"), dir.join("key.pem"))
}

/// Makes the self-signed certificate unless both files already exist (then they are kept, whatever names they
/// cover). `names` are DNS names or IP addresses; `localhost`, `127.0.0.1` and `::1` are always included.
/// Returns the description of the certificate and whether it was created now.
pub fn ensure_self_signed(data: &Path, names: &[String]) -> io::Result<(Value, bool)> {
    let (cert_path, key_path) = self_signed_paths(data);
    if cert_path.exists() && key_path.exists() {
        return Ok((describe(&fs::read(&cert_path)?)?, false));
    }
    let mut all: Vec<String> = vec!["localhost".into(), "127.0.0.1".into(), "::1".into()];
    for name in names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
    {
        if !all.iter().any(|known| known.eq_ignore_ascii_case(name)) {
            all.push(name.to_owned());
        }
    }
    let mut params = rcgen::CertificateParams::new(all.clone()).map_err(io::Error::other)?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "LatticeLog server (self-signed)");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let today = chrono::DateTime::from_timestamp(now.as_secs() as i64, 0)
        .ok_or_else(|| io::Error::other("clock out of range"))?
        .date_naive();
    let until = today + chrono::Duration::days(SELF_SIGNED_DAYS);
    use chrono::Datelike;
    params.not_before = rcgen::date_time_ymd(today.year(), today.month() as u8, today.day() as u8);
    params.not_after = rcgen::date_time_ymd(until.year(), until.month() as u8, until.day() as u8);
    params.is_ca = rcgen::IsCa::ExplicitNoCa;
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    // SChannel (Windows) cannot load an ECDSA key given as PKCS#8: there the key is RSA 2048, made by the `rsa`
    // crate and signed with by rcgen. Elsewhere ECDSA P-256.
    #[cfg(windows)]
    let key = {
        use rsa::pkcs8::{EncodePrivateKey, LineEnding};
        let private =
            rsa::RsaPrivateKey::new(&mut rand_core06::OsRng, 2048).map_err(io::Error::other)?;
        let pem = private
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(io::Error::other)?;
        rcgen::KeyPair::from_pem_and_sign_algo(&pem, &rcgen::PKCS_RSA_SHA256)
            .map_err(io::Error::other)?
    };
    #[cfg(not(windows))]
    let key = rcgen::KeyPair::generate().map_err(io::Error::other)?;
    let cert = params.self_signed(&key).map_err(io::Error::other)?;
    let dir = cert_path.parent().expect("tls folder");
    fs::create_dir_all(dir)?;
    write_new(&key_path, key.serialize_pem().as_bytes(), true)?;
    write_new(&cert_path, cert.pem().as_bytes(), false)?;
    let mut description = describe(cert.pem().as_bytes())?;
    description["names"] = json!(all);
    description["not_after"] = json!(until.to_string());
    Ok((description, true))
}

/// Writes through a temporary file and a rename, so an interrupted run never leaves half a key.
fn write_new(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let staging = path.with_extension("tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if private { 0o600 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options.open(&staging)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&staging, path)?;
    super::control::sync_parent(path)
}

/// The SHA-256 fingerprint of the first certificate of a PEM chain (what a client pins or compares), as uppercase
/// hexadecimal pairs separated by colons.
pub fn describe(pem: &[u8]) -> io::Result<Value> {
    let der = first_der(pem).ok_or_else(|| invalid_data("no PEM certificate found".into()))?;
    let digest = Sha256::digest(&der);
    let fingerprint: Vec<String> = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    Ok(json!({ "sha256_fingerprint": fingerprint.join(":") }))
}

fn first_der(pem: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(pem).ok()?;
    let begin = "-----BEGIN CERTIFICATE-----";
    let start = text.find(begin)? + begin.len();
    let end = start + text[start..].find("-----END CERTIFICATE-----")?;
    let body: String = text[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    STANDARD.decode(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_self_signed_certificate_is_made_once_and_loads() {
        let dir = std::env::temp_dir().join(format!("llog-tls-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (first, created) = ensure_self_signed(&dir, &["logs.example".into()]).unwrap();
        assert!(created);
        let (again, created) = ensure_self_signed(&dir, &[]).unwrap();
        assert!(!created);
        assert_eq!(first["sha256_fingerprint"], again["sha256_fingerprint"]);
        let (cert, key) = self_signed_paths(&dir);
        Source::Pem { cert, key }.acceptor().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(self_signed_paths(&dir).1)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "the key is readable by others");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_pem_is_named_in_the_error() {
        let dir = std::env::temp_dir().join(format!("llog-tls-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("c.pem"), "not a certificate").unwrap();
        fs::write(dir.join("k.pem"), "not a key").unwrap();
        let error = Source::Pem {
            cert: dir.join("c.pem"),
            key: dir.join("k.pem"),
        }
        .identity()
        .err()
        .unwrap();
        assert!(error.to_string().contains("c.pem"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
