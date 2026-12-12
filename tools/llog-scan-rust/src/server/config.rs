//! The declarative configuration file of a server, `server.toml` in its data folder (or `--config <file>`).
//!
//! Every key is optional and has the same meaning as the command-line option of the same name; the command line and
//! the environment win over the file. Paths are relative to the data folder. Secrets never go in this file: a PFX
//! password, S3 keys or the replica token come from the environment, from files named by `*_FILE` variables, or
//! from the server's own secret store (`secrets.rs`, ADR-0018). The console's Configuration page rewrites the keys
//! it manages (`server_config.rs`) and keeps the others.
//!
//! ```toml
//! listen = "https://0.0.0.0:7400"
//! [tls]
//! mode = "self-signed"          # self-signed | pem | pfx | off
//! names = ["logs.internal", "10.0.0.5"]
//! ```
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const FILE: &str = "server.toml";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// Optional tokens file (`specs/server-api.md` §2), next to the managed tokens of the control plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<TlsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption_key_file: Option<PathBuf>,
    /// Encrypt live segments (ADR-0015): needs a key provider (`encryption_key_file`, `key_command` or `kms`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt_data: Option<bool>,
    /// A command that prints the key-encryption keys, one base64 key per line (an operating system's secret store).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_command: Option<String>,
    /// A key management service holding the key-encryption key: `vault-transit://<mount>/<key>` (address and token
    /// from `VAULT_ADDR` and `VAULT_TOKEN`) or `aws-kms://<key id or ARN>` (region and credentials as for S3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kms: Option<String>,
    /// `s3://bucket/prefix` for warm and cold segments (ADR-0016); endpoint and credentials as for `remote_backup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_storage: Option<String>,
    /// Megabytes of remote blocks cached on local disk (default 1024).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_cache_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_backup: Option<String>,
    /// Where `remote_backup` and `tier_storage` live (the keys are secrets, never here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s3: Option<S3Config>,
    /// Sends every namespace to this replica (`--replicate-to`); its token is a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicate_to: Option<String>,
    /// Receives replication from a primary (`--replica`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica: Option<bool>,
    /// How long `LatticeLog-Ack: replicated` waits for the replica (`--replicated-ack-timeout`, such as `10s`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicated_ack_timeout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_anonymous: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_insecure_http: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_readers: Option<usize>,
}

/// The S3-compatible service of `remote_backup` and `tier_storage`: what `LATTICELOG_S3_ENDPOINT`,
/// `LATTICELOG_S3_REGION` and `LATTICELOG_S3_PATH_STYLE` say, which win over it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct S3Config {
    /// `https://host[:port]`; AWS when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Path-style addressing (`https://host/bucket/key`); the default for any endpoint but AWS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_style: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TlsMode {
    /// A certificate the server makes once in `tls/` of its data folder.
    #[default]
    SelfSigned,
    Pem,
    Pfx,
    /// Plain HTTP: loopback only, or behind a reverse proxy with `allow_insecure_http`.
    Off,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TlsConfig {
    #[serde(default)]
    pub mode: TlsMode,
    /// Extra names (DNS or IP) for the self-signed certificate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pfx: Option<PathBuf>,
    /// File holding the PFX password (the password itself is never written in this file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_file: Option<PathBuf>,
}

impl TlsMode {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "self-signed" => Self::SelfSigned,
            "pem" => Self::Pem,
            "pfx" => Self::Pfx,
            "off" | "none" => Self::Off,
            _ => return None,
        })
    }
}

/// Reads `path`; `Ok(None)` when it does not exist.
pub fn load(path: &Path) -> io::Result<Option<FileConfig>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let config: FileConfig = toml::from_str(&text).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })?;
    config.check()?;
    Ok(Some(config))
}

impl FileConfig {
    /// Checks what can be checked without the files it names.
    pub fn check(&self) -> io::Result<()> {
        let fail = |message: &str| {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                message.to_owned(),
            ))
        };
        if let Some(listen) = &self.listen
            && !(listen.starts_with("http://") || listen.starts_with("https://"))
        {
            return fail("listen must start with http:// or https://");
        }
        if let Some(readers) = self.max_readers
            && !(1..=64).contains(&readers)
        {
            return fail("max_readers must be between 1 and 64");
        }
        if self.replica == Some(true) && self.replicate_to.is_some() {
            return fail(
                "a server is a primary (replicate_to) or a replica (replica = true), not both",
            );
        }
        if let Some(text) = &self.replicated_ack_timeout
            && duration(text).is_none()
        {
            return fail("replicated_ack_timeout is a duration such as 10s, 500ms or 2m");
        }
        if let Some(tls) = &self.tls {
            match tls.mode {
                TlsMode::Pem if tls.cert.is_none() || tls.key.is_none() => {
                    return fail("tls mode \"pem\" needs cert and key");
                }
                TlsMode::Pfx if tls.pfx.is_none() => return fail("tls mode \"pfx\" needs pfx"),
                _ => {}
            }
            if let Some(listen) = &self.listen
                && listen.starts_with("https://")
                && tls.mode == TlsMode::Off
            {
                return fail("listen is https:// but tls mode is \"off\"");
            }
        }
        Ok(())
    }

    pub fn to_toml(&self) -> io::Result<String> {
        toml::to_string(self).map_err(io::Error::other)
    }
}

/// `10s`, `500ms` or `2m` (a number alone is seconds); `None` for zero or anything else.
pub fn duration(text: &str) -> Option<std::time::Duration> {
    let (number, unit) = text
        .find(|c: char| !c.is_ascii_digit())
        .map_or((text, "s"), |at| text.split_at(at));
    let value: u64 = number.parse().ok()?;
    let millis = match unit {
        "ms" => value,
        "s" => value.checked_mul(1000)?,
        "m" => value.checked_mul(60_000)?,
        _ => return None,
    };
    (millis > 0).then(|| std::time::Duration::from_millis(millis))
}

/// Replaces `path` with `bytes` so that a reader sees the old file or the new one, never a part: a temporary file
/// next to it, flushed, then renamed over it. `private` makes the file readable by its owner only (Unix; on Windows
/// the folder's permissions apply).
pub fn write_atomic(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?;
    let mut suffix = [0u8; 6];
    getrandom::fill(&mut suffix).map_err(|error| io::Error::other(error.to_string()))?;
    let temporary = dir.join(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        suffix
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// A path of the file, relative to the data folder unless absolute.
pub fn resolve(data: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        data.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_keys_and_contradictions_are_refused() {
        assert!(toml::from_str::<FileConfig>("lisen = \"x\"").is_err());
        let config: FileConfig =
            toml::from_str("listen = \"https://0.0.0.0:7400\"\n[tls]\nmode = \"off\"").unwrap();
        assert!(config.check().is_err());
        let config: FileConfig = toml::from_str("[tls]\nmode = \"pem\"\ncert = \"c.pem\"").unwrap();
        assert!(config.check().is_err());
        let config: FileConfig =
            toml::from_str("listen = \"https://0.0.0.0:7400\"\n[tls]\nmode = \"self-signed\"")
                .unwrap();
        config.check().unwrap();
        assert_eq!(
            toml::from_str::<FileConfig>(&config.to_toml().unwrap()).unwrap(),
            config
        );
        let both: FileConfig =
            toml::from_str("replicate_to = \"https://replica:7400\"\nreplica = true").unwrap();
        assert!(both.check().is_err());
        let slow: FileConfig = toml::from_str("replicated_ack_timeout = \"ten\"").unwrap();
        assert!(slow.check().is_err());
        assert!(toml::from_str::<FileConfig>("[s3]\nsecret_key = \"x\"").is_err());
    }

    #[test]
    fn durations_and_atomic_writes() {
        use std::time::Duration;
        assert_eq!(duration("10s"), Some(Duration::from_secs(10)));
        assert_eq!(duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(duration("2m"), Some(Duration::from_secs(120)));
        assert_eq!(duration("7"), Some(Duration::from_secs(7)));
        assert_eq!(duration("0s"), None);
        assert_eq!(duration("1h"), None);
        let dir = std::env::temp_dir().join(format!("llog-atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("server.toml");
        write_atomic(&path, b"one", true).unwrap();
        write_atomic(&path, b"two", true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "no temporary file is left"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
