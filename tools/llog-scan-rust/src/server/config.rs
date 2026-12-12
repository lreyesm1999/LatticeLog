//! The declarative configuration file of a server, `server.toml` in its data folder (or `--config <file>`).
//!
//! Every key is optional and has the same meaning as the command-line option of the same name; the command line and
//! the environment win over the file. Paths are relative to the data folder. Secrets never go in this file: a PFX
//! password or S3 keys come from the environment or from files named by `*_FILE` variables.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_anonymous: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_insecure_http: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_readers: Option<usize>,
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
    }
}
