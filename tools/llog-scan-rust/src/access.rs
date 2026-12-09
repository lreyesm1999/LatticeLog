//! Remote access to the background service (specs/local-sources.md, "Remote access").
//!
//! This machine (loopback) is always allowed and authenticates with the endpoint token, as before. Other machines
//! connect only from an address in the allowlist, only over TLS and only with an access key; access keys are
//! read-only (console and MCP). While the allowlist is empty the service listens on loopback alone.
//!
//! The allowlist, the keys (SHA-256 hashes only) and the certificate live in the rendezvous folder beside the
//! endpoint file: `access.json`, `tls-cert.pem` and `tls-key.pem`, readable by this user only.
use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use llog_scan::server::local::{self, Error};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket},
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

const FORMAT: &str = "latticelog.access";
const KEY_PREFIX: &str = "llk_";
/// How often the last use of a key is written to disk (it is always current in memory).
const PERSIST_LAST_USE: Duration = Duration::from_secs(60);
const SELF_SIGNED_DAYS: i64 = 825;
const MAX_KEYS: usize = 200;
const MAX_ALLOW: usize = 200;
const MAX_NAME: usize = 80;

// ------------------------------------------------------------------ networks

/// An address or a network in CIDR notation (`10.0.0.5`, `10.0.0.0/24`, `fd00::/8`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net {
    address: IpAddr,
    prefix: u8,
}

impl Net {
    fn bits(&self) -> u8 {
        if self.address.is_ipv4() { 32 } else { 128 }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                mask(u32::from(net) as u128, self.prefix, 32)
                    == mask(u32::from(ip) as u128, self.prefix, 32)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                mask(u128::from(net), self.prefix, 128) == mask(u128::from(ip), self.prefix, 128)
            }
            _ => false,
        }
    }
}

fn mask(value: u128, prefix: u8, bits: u8) -> u128 {
    if prefix == 0 {
        return 0;
    }
    let shift = u32::from(bits - prefix);
    (value >> shift) << shift
}

impl FromStr for Net {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let (address, prefix) = text
            .split_once('/')
            .map_or((text, None), |(a, p)| (a, Some(p)));
        let address: IpAddr = address
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse()
            .map_err(|_| {
                format!("'{text}' is not an IP address or a network such as 10.0.0.0/24")
            })?;
        let address = address.to_canonical();
        let bits = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => bits,
            Some(prefix) => prefix
                .parse::<u8>()
                .ok()
                .filter(|prefix| *prefix <= bits)
                .ok_or_else(|| format!("'{text}': the prefix length must be 0 to {bits}"))?,
        };
        if address.is_loopback() {
            return Err(
                "this machine (127.0.0.1, ::1) is always allowed and needs no entry".into(),
            );
        }
        // The network address itself, so 10.0.0.7/24 and 10.0.0.0/24 are the same entry.
        let address = match address {
            IpAddr::V4(v4) => IpAddr::V4(Ipv4Addr::from(
                mask(u32::from(v4) as u128, prefix, 32) as u32
            )),
            IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(mask(u128::from(v6), prefix, 128))),
        };
        Ok(Self { address, prefix })
    }
}

impl fmt::Display for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.prefix == self.bits() {
            write!(f, "{}", self.address)
        } else {
            write!(f, "{}/{}", self.address, self.prefix)
        }
    }
}

// ------------------------------------------------------------------ keys

#[derive(Clone, Debug)]
pub struct Key {
    pub id: String,
    pub name: String,
    /// SHA-256 of the whole secret, lowercase hex.
    hash: String,
    /// The start of the secret, to tell keys apart (`llk_1a2b3c4d`).
    pub hint: String,
    pub created: String,
    pub last_used: Option<String>,
    pub last_address: Option<String>,
}

impl Key {
    fn document(&self) -> Value {
        json!({"id": self.id, "name": self.name, "sha256": self.hash, "hint": self.hint, "created": self.created,
            "last_used": self.last_used, "last_address": self.last_address})
    }

    fn describe(&self) -> Value {
        json!({"id": self.id, "name": self.name, "hint": self.hint, "created": self.created,
            "last_used": self.last_used, "last_address": self.last_address})
    }

    fn load(value: &Value) -> Option<Self> {
        let hash = value["sha256"].as_str()?;
        (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self {
            id: value["id"].as_str().unwrap_or_default().to_owned(),
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            hash: hash.to_ascii_lowercase(),
            hint: value["hint"].as_str().unwrap_or_default().to_owned(),
            created: value["created"].as_str().unwrap_or_default().to_owned(),
            last_used: value["last_used"].as_str().map(str::to_owned),
            last_address: value["last_address"].as_str().map(str::to_owned),
        })
    }
}

/// Who a request comes from, once authenticated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    /// This machine's user, with the endpoint token: everything, including managing access.
    Local,
    /// An access key: reads only (console, read API and MCP without migration).
    Key { id: String, name: String },
}

impl Caller {
    pub fn manages(&self) -> bool {
        *self == Self::Local
    }

    pub fn label(&self) -> String {
        match self {
            Self::Local => "local".into(),
            Self::Key { name, .. } => format!("key '{name}'"),
        }
    }
}

// ------------------------------------------------------------------ certificate

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateKind {
    SelfSigned,
    Custom,
}

impl CertificateKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::SelfSigned => "self-signed",
            Self::Custom => "custom",
        }
    }
}

/// The certificate remote clients see, loaded into a TLS configuration.
pub struct Tls {
    pub config: Arc<rustls::ServerConfig>,
    /// SHA-256 of the leaf certificate (DER), uppercase hex pairs joined by colons.
    pub fingerprint: String,
    pub names: Vec<String>,
    pub subject: String,
    pub not_after: Option<String>,
    pub pem: String,
}

/// *ring*: it builds everywhere this crate does (aws-lc-rs needs CMake and NASM on Windows). Its lack of
/// post-quantum key exchange is why rustls marks it deprecated.
#[allow(deprecated)]
pub(crate) fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn utc_now() -> DateTime<Utc> {
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    DateTime::from_timestamp(elapsed.as_secs() as i64, elapsed.subsec_nanos()).unwrap_or_default()
}

fn tls_error(error: impl fmt::Display) -> Error {
    Error::usage(format!("certificate: {error}"))
}

fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Normalizes a fingerprint as users paste it (with or without colons, any case, optional `sha256:`).
pub fn normalize_fingerprint(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text
        .strip_prefix("sha256:")
        .or_else(|| text.strip_prefix("SHA256:"))
        .unwrap_or(text);
    let hex: String = text
        .chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .collect();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| {
        hex.to_ascii_uppercase()
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).unwrap().to_owned())
            .collect::<Vec<_>>()
            .join(":")
    })
}

pub fn der_fingerprint(der: &[u8]) -> String {
    fingerprint(der)
}

impl Tls {
    fn load(cert_pem: &str, key_pem: &str) -> Result<Self, Error> {
        let chain: Vec<CertificateDer<'static>> =
            CertificateDer::pem_slice_iter(cert_pem.as_bytes())
                .collect::<Result<_, _>>()
                .map_err(tls_error)?;
        let leaf = chain
            .first()
            .ok_or_else(|| tls_error("no certificate in the file"))?;
        let (subject, names, not_after) = describe_certificate(leaf.as_ref());
        let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).map_err(tls_error)?;
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(tls_error)?
            .with_no_client_auth()
            .with_single_cert(chain.clone(), key)
            .map_err(tls_error)?;
        Ok(Self {
            config: Arc::new(config),
            fingerprint: fingerprint(leaf.as_ref()),
            names,
            subject,
            not_after,
            pem: chain
                .iter()
                .map(|der| pem_encode("CERTIFICATE", der.as_ref()))
                .collect(),
        })
    }
}

fn pem_encode(label: &str, der: &[u8]) -> String {
    use base64::Engine;
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let mut pem = format!("-----BEGIN {label}-----\n");
    for line in text.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap());
        pem.push('\n');
    }
    pem.push_str(&format!("-----END {label}-----\n"));
    pem
}

/// Subject, DNS and IP names, and the end of validity of a certificate, for display only.
fn describe_certificate(der: &[u8]) -> (String, Vec<String>, Option<String>) {
    use x509_parser::prelude::*;
    let Ok((_, cert)) = X509Certificate::from_der(der) else {
        return (String::new(), Vec::new(), None);
    };
    let mut names = Vec::new();
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for name in &san.value.general_names {
            match name {
                GeneralName::DNSName(dns) => names.push((*dns).to_owned()),
                GeneralName::IPAddress(bytes) => match bytes.len() {
                    4 => {
                        names.push(Ipv4Addr::from(<[u8; 4]>::try_from(*bytes).unwrap()).to_string())
                    }
                    16 => names
                        .push(Ipv6Addr::from(<[u8; 16]>::try_from(*bytes).unwrap()).to_string()),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    let not_after = DateTime::from_timestamp(cert.validity().not_after.timestamp(), 0)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true));
    (cert.subject().to_string(), names, not_after)
}

/// The names a self-signed certificate covers: this machine's host name, its primary addresses and loopback.
fn local_names() -> Vec<String> {
    let mut names = Vec::new();
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty() && name.len() < 254);
    if let Some(host) = host {
        names.push(host);
    }
    names.push("localhost".into());
    // Connecting a UDP socket sends nothing; it only asks the OS which address would route to these documentation
    // addresses (RFC 5737, RFC 3849), which is this machine's primary address.
    for (bind, probe) in [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")] {
        if let Ok(socket) = UdpSocket::bind(bind)
            && socket.connect(probe).is_ok()
            && let Ok(address) = socket.local_addr()
            && !address.ip().is_unspecified()
            && !address.ip().is_loopback()
        {
            names.push(address.ip().to_string());
        }
    }
    names.push("127.0.0.1".into());
    names.push("::1".into());
    names.dedup();
    names
}

fn generate_self_signed() -> Result<(String, String), Error> {
    let names = local_names();
    let mut params = rcgen::CertificateParams::new(names.clone()).map_err(tls_error)?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(
        rcgen::DnType::CommonName,
        format!(
            "LatticeLog service on {}",
            names.first().cloned().unwrap_or_default()
        ),
    );
    let now = utc_now();
    let start = now - chrono::Duration::days(1);
    let end = now + chrono::Duration::days(SELF_SIGNED_DAYS);
    params.not_before = rcgen::date_time_ymd(start.year(), start.month() as u8, start.day() as u8);
    params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);
    let key = rcgen::KeyPair::generate().map_err(tls_error)?;
    let cert = params.self_signed(&key).map_err(tls_error)?;
    Ok((cert.pem(), key.serialize_pem()))
}

/// The leaf certificate, its chain and its key from a PKCS #12 file (PFX), as PEM.
fn from_pkcs12(pfx: &[u8], password: &str) -> Result<(String, String), Error> {
    let store = p12_keystore::KeyStore::from_pkcs12(
        pfx,
        password,
        p12_keystore::Pkcs12ImportPolicy::Strict,
    )
    .map_err(|error| {
        tls_error(format!(
            "cannot read the PFX file ({error}); check the password"
        ))
    })?;
    let Some((_, chain)) = store.private_key_chain() else {
        return Err(tls_error(
            "the PFX file holds no private key with its certificate",
        ));
    };
    let certificates: String = chain
        .certs()
        .iter()
        .map(|cert| pem_encode("CERTIFICATE", cert.as_der()))
        .collect();
    if certificates.is_empty() {
        return Err(tls_error(
            "the PFX file holds a key without its certificate",
        ));
    }
    Ok((
        certificates,
        pem_encode("PRIVATE KEY", chain.key().as_der()),
    ))
}

// ------------------------------------------------------------------ settings

struct Settings {
    allow: Vec<Net>,
    keys: Vec<Key>,
    certificate: CertificateKind,
    last_persisted: Option<SystemTime>,
}

impl Settings {
    fn document(&self) -> Value {
        json!({"format": FORMAT, "version": 1,
            "allow": self.allow.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "certificate": self.certificate.as_str(),
            "keys": self.keys.iter().map(Key::document).collect::<Vec<_>>()})
    }
}

/// The allowlist, the keys and the certificate of one service.
pub struct Access {
    dir: PathBuf,
    settings: Mutex<Settings>,
    tls: Mutex<Option<Arc<Tls>>>,
}

fn now() -> String {
    utc_now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(buffer.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Writes a file only this user can read (0600 on Unix; the rendezvous folder carries a user-only ACL on Windows).
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let staging = path.with_extension(format!("{}.tmp", random_hex(6)?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&staging)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staging);
    }
    result
}

impl Access {
    pub fn file(dir: &Path) -> PathBuf {
        dir.join("access.json")
    }

    /// Reads `access.json` from the rendezvous folder (missing: loopback only, no keys).
    pub fn load(dir: &Path) -> Result<Self, Error> {
        let value = crate::catalog::read_json(&Self::file(dir))?.unwrap_or(Value::Null);
        let mut settings = Settings {
            allow: Vec::new(),
            keys: Vec::new(),
            certificate: CertificateKind::SelfSigned,
            last_persisted: None,
        };
        if !value.is_null() {
            if value["format"] != FORMAT {
                return Err(Error::usage(format!(
                    "{} is not a LatticeLog access file",
                    Self::file(dir).display()
                )));
            }
            for entry in value["allow"].as_array().into_iter().flatten() {
                if let Some(net) = entry.as_str().and_then(|text| text.parse::<Net>().ok())
                    && !settings.allow.contains(&net)
                {
                    settings.allow.push(net);
                }
            }
            settings.keys = value["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Key::load)
                .collect();
            if value["certificate"] == "custom" {
                settings.certificate = CertificateKind::Custom;
            }
        }
        Ok(Self {
            dir: dir.to_owned(),
            settings: Mutex::new(settings),
            tls: Mutex::new(None),
        })
    }

    fn save(&self, settings: &mut Settings) -> Result<(), Error> {
        fs::create_dir_all(&self.dir)?;
        local::atomic_json(&Self::file(&self.dir), &settings.document(), true)?;
        settings.last_persisted = Some(SystemTime::now());
        Ok(())
    }

    /// Whether `ip` may connect at all: loopback always, others when the allowlist covers them.
    pub fn allows(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_loopback()
            || self
                .settings
                .lock()
                .unwrap()
                .allow
                .iter()
                .any(|net| net.contains(ip))
    }

    /// Whether the service should listen beyond loopback.
    pub fn remote(&self) -> bool {
        !self.settings.lock().unwrap().allow.is_empty()
    }

    pub fn allow(&self, action: &str, text: &str) -> Result<bool, Error> {
        let net: Net = text.parse().map_err(Error::usage)?;
        let mut settings = self.settings.lock().unwrap();
        let changed = match action {
            "add" if settings.allow.contains(&net) => false,
            "add" => {
                if settings.allow.len() >= MAX_ALLOW {
                    return Err(Error::usage(format!(
                        "the allowlist holds at most {MAX_ALLOW} entries"
                    )));
                }
                settings.allow.push(net);
                true
            }
            "remove" => {
                let before = settings.allow.len();
                settings.allow.retain(|entry| *entry != net);
                before != settings.allow.len()
            }
            _ => {
                return Err(Error::usage(
                    "expected allow add|remove <address or network>",
                ));
            }
        };
        if changed {
            self.save(&mut settings)?;
        }
        Ok(changed)
    }

    /// Creates a key; the secret is returned once and only its hash is kept.
    pub fn create_key(&self, name: &str) -> Result<(Key, String), Error> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return Err(Error::usage(format!(
                "a key needs a name of 1 to {MAX_NAME} characters (who or what uses it)"
            )));
        }
        let mut settings = self.settings.lock().unwrap();
        if settings.keys.len() >= MAX_KEYS {
            return Err(Error::usage(format!(
                "at most {MAX_KEYS} keys; revoke unused ones first"
            )));
        }
        if settings
            .keys
            .iter()
            .any(|key| key.name.eq_ignore_ascii_case(name))
        {
            return Err(Error::usage(format!("a key named '{name}' already exists")));
        }
        let secret = format!("{KEY_PREFIX}{}", random_hex(32)?);
        let key = Key {
            id: random_hex(6)?,
            name: name.to_owned(),
            hash: sha256_hex(secret.as_bytes()),
            hint: secret[..KEY_PREFIX.len() + 8].to_owned(),
            created: now(),
            last_used: None,
            last_address: None,
        };
        settings.keys.push(key.clone());
        self.save(&mut settings)?;
        Ok((key, secret))
    }

    pub fn revoke_key(&self, id: &str) -> Result<Key, Error> {
        let mut settings = self.settings.lock().unwrap();
        let position = settings
            .keys
            .iter()
            .position(|key| key.id == id || key.name.eq_ignore_ascii_case(id))
            .ok_or_else(|| Error::not_found(&format!("no key '{id}'")))?;
        let key = settings.keys.remove(position);
        self.save(&mut settings)?;
        Ok(key)
    }

    /// The key a bearer secret belongs to; records its use. Compared by hash, in constant time.
    pub fn verify(&self, presented: Option<&str>, from: IpAddr) -> Option<Caller> {
        let presented =
            presented.filter(|secret| secret.starts_with(KEY_PREFIX) && secret.len() < 256)?;
        let hash = sha256_hex(presented.as_bytes());
        let mut settings = self.settings.lock().unwrap();
        let mut found = None;
        for (index, key) in settings.keys.iter().enumerate() {
            if crate::service::token_equals(Some(&hash), &key.hash) {
                found = Some(index);
            }
        }
        let index = found?;
        let key = &mut settings.keys[index];
        key.last_used = Some(now());
        key.last_address = Some(from.to_canonical().to_string());
        let caller = Caller::Key {
            id: key.id.clone(),
            name: key.name.clone(),
        };
        let due = settings.last_persisted.is_none_or(|time| {
            time.elapsed()
                .is_ok_and(|elapsed| elapsed >= PERSIST_LAST_USE)
        });
        if due {
            let _ = self.save(&mut settings);
        }
        Some(caller)
    }

    // -------------------------------------------------------------- certificate

    fn cert_file(&self) -> PathBuf {
        self.dir.join("tls-cert.pem")
    }

    fn key_file(&self) -> PathBuf {
        self.dir.join("tls-key.pem")
    }

    /// The TLS configuration for remote clients: the certificate on disk, or a new self-signed one.
    pub fn tls(&self) -> Result<Arc<Tls>, Error> {
        let mut tls = self.tls.lock().unwrap();
        if let Some(tls) = tls.as_ref() {
            return Ok(Arc::clone(tls));
        }
        let loaded = match (
            fs::read_to_string(self.cert_file()),
            fs::read_to_string(self.key_file()),
        ) {
            (Ok(cert), Ok(key)) => Tls::load(&cert, &key)?,
            _ => {
                let (cert, key) = generate_self_signed()?;
                self.install(&cert, &key, CertificateKind::SelfSigned)?
            }
        };
        let loaded = Arc::new(loaded);
        *tls = Some(Arc::clone(&loaded));
        Ok(loaded)
    }

    fn install(&self, cert: &str, key: &str, kind: CertificateKind) -> Result<Tls, Error> {
        let tls = Tls::load(cert, key)?;
        fs::create_dir_all(&self.dir)?;
        write_private(&self.key_file(), key)?;
        write_private(&self.cert_file(), cert)?;
        let mut settings = self.settings.lock().unwrap();
        settings.certificate = kind;
        self.save(&mut settings)?;
        Ok(tls)
    }

    /// Replaces the certificate with a new self-signed one.
    pub fn renew_self_signed(&self) -> Result<Arc<Tls>, Error> {
        let (cert, key) = generate_self_signed()?;
        let tls = Arc::new(self.install(&cert, &key, CertificateKind::SelfSigned)?);
        *self.tls.lock().unwrap() = Some(Arc::clone(&tls));
        Ok(tls)
    }

    /// Uses the certificate and key of a PFX file. The password is used once and never stored.
    pub fn use_pfx(&self, pfx: &[u8], password: &str) -> Result<Arc<Tls>, Error> {
        let (cert, key) = from_pkcs12(pfx, password)?;
        let tls = Arc::new(self.install(&cert, &key, CertificateKind::Custom)?);
        *self.tls.lock().unwrap() = Some(Arc::clone(&tls));
        Ok(tls)
    }

    /// What the console and `latticelog access` show (no hashes, no key material).
    pub fn describe(&self) -> Value {
        let settings = self.settings.lock().unwrap();
        let mut value = json!({
            "allow": settings.allow.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "keys": settings.keys.iter().map(Key::describe).collect::<Vec<_>>(),
            "certificate": {"kind": settings.certificate.as_str()},
            "file": Self::file(&self.dir),
        });
        drop(settings);
        if let Some(tls) = self.tls.lock().unwrap().as_ref() {
            value["certificate"]["fingerprint"] = json!(tls.fingerprint);
            value["certificate"]["names"] = json!(tls.names);
            value["certificate"]["subject"] = json!(tls.subject);
            value["certificate"]["not_after"] = json!(tls.not_after);
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "latticelog-access-{name}-{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn networks_parse_normalize_and_match() {
        let net: Net = "10.1.2.7/24".parse().unwrap();
        assert_eq!(net.to_string(), "10.1.2.0/24");
        assert!(net.contains("10.1.2.200".parse().unwrap()));
        assert!(!net.contains("10.1.3.1".parse().unwrap()));
        // IPv4 clients reach a dual-stack socket as IPv4-mapped IPv6 addresses.
        assert!(net.contains("::ffff:10.1.2.9".parse().unwrap()));
        let host: Net = "192.168.1.20".parse().unwrap();
        assert_eq!(host.to_string(), "192.168.1.20");
        assert!(host.contains("192.168.1.20".parse().unwrap()));
        assert!(!host.contains("192.168.1.21".parse().unwrap()));
        let v6: Net = "fd00:1::/32".parse().unwrap();
        assert!(v6.contains("fd00:1::5".parse().unwrap()));
        assert!(!v6.contains("10.1.2.9".parse().unwrap()));
        let any: Net = "0.0.0.0/0".parse().unwrap();
        assert!(any.contains("8.8.8.8".parse().unwrap()));
        assert!("127.0.0.1".parse::<Net>().is_err());
        assert!("10.0.0.0/33".parse::<Net>().is_err());
        assert!("not-an-ip".parse::<Net>().is_err());
    }

    #[test]
    fn allowlist_and_keys_survive_a_reload_and_keys_are_hashed() {
        let dir = temp_dir("keys");
        let access = Access::load(&dir).unwrap();
        assert!(!access.remote());
        assert!(access.allows("127.0.0.1".parse().unwrap()));
        assert!(access.allows("::1".parse().unwrap()));
        assert!(!access.allows("10.0.0.5".parse().unwrap()));
        assert!(access.allow("add", "10.0.0.0/24").unwrap());
        assert!(!access.allow("add", "10.0.0.9/24").unwrap());
        let (key, secret) = access.create_key("laptop").unwrap();
        assert!(secret.starts_with("llk_") && secret.len() == 68);
        assert!(access.create_key("Laptop").is_err());
        let text = fs::read_to_string(Access::file(&dir)).unwrap();
        assert!(!text.contains(&secret), "the secret must not be stored");

        let reloaded = Access::load(&dir).unwrap();
        assert!(reloaded.remote());
        assert!(reloaded.allows("10.0.0.5".parse().unwrap()));
        let from: IpAddr = "10.0.0.5".parse().unwrap();
        assert_eq!(
            reloaded.verify(Some(&secret), from),
            Some(Caller::Key {
                id: key.id.clone(),
                name: "laptop".into()
            })
        );
        assert_eq!(reloaded.verify(Some("llk_0000"), from), None);
        assert_eq!(reloaded.verify(None, from), None);
        assert_eq!(reloaded.describe()["keys"][0]["last_address"], "10.0.0.5");
        reloaded.revoke_key(&key.id).unwrap();
        assert_eq!(reloaded.verify(Some(&secret), from), None);
        assert!(reloaded.allow("remove", "10.0.0.0/24").unwrap());
        assert!(!reloaded.remote());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_self_signed_certificate_is_made_once_and_kept() {
        let dir = temp_dir("tls");
        let access = Access::load(&dir).unwrap();
        let first = access.tls().unwrap();
        assert_eq!(first.fingerprint.len(), 95);
        assert!(first.names.iter().any(|name| name == "127.0.0.1"));
        let again = Access::load(&dir).unwrap().tls().unwrap();
        assert_eq!(first.fingerprint, again.fingerprint);
        let renewed = access.renew_self_signed().unwrap();
        assert_ne!(first.fingerprint, renewed.fingerprint);
        assert_eq!(access.describe()["certificate"]["kind"], "self-signed");
        assert_eq!(
            normalize_fingerprint(&renewed.fingerprint.replace(':', "").to_lowercase()).as_deref(),
            Some(renewed.fingerprint.as_str())
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
