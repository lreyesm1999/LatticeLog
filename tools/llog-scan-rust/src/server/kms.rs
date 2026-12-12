//! Key-encryption keys held by a key management service (`--kms`), for the data keys of encrypted live data.
//!
//! - `vault-transit://<mount>/<key>`: HashiCorp Vault's transit engine. Address and token from `VAULT_ADDR` and
//!   `VAULT_TOKEN` (or `VAULT_TOKEN_FILE`); `VAULT_NAMESPACE` when set. The key never leaves Vault; rotating it in Vault
//!   and calling the rewrap operation moves the wrapped data keys to the new version.
//! - `aws-kms://<key id, ARN or alias>`: AWS KMS `Encrypt`/`Decrypt` over HTTPS, signed with Signature Version 4 like
//!   the S3 client (credentials `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`; region
//!   `LATTICELOG_KMS_REGION` or `AWS_REGION`; endpoint `LATTICELOG_KMS_ENDPOINT` for compatible services).
//!
//! Both are plain HTTP clients over the existing `ureq`: no SDK. The wrapped value is bound to its store and key ID:
//! a 16-byte digest of that context is wrapped with the key and checked when it is unwrapped (and KMS also receives it
//! as its encryption context).
use super::{datakeys::KeyProvider, s3};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{env, fs, io, sync::Arc, time::Duration};

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

/// A secret from `NAME` or from the file named by `NAME_FILE`.
fn secret(name: &str) -> io::Result<Option<String>> {
    if let Some(value) = var(name) {
        return Ok(Some(value));
    }
    match var(&format!("{name}_FILE")) {
        Some(path) => Ok(Some(fs::read_to_string(path)?.trim().to_owned())),
        None => Ok(None),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn bound(context: &[u8]) -> [u8; 16] {
    let mut hash = Sha256::new();
    hash.update(b"latticelog.kms-binding.v1\0");
    hash.update(context);
    hash.finalize()[..16].try_into().expect("16 bytes")
}

/// The key followed by the digest of its context: what the service wraps.
fn envelope(key: &[u8; 32], context: &[u8]) -> Vec<u8> {
    let mut plain = key.to_vec();
    plain.extend_from_slice(&bound(context));
    plain
}

fn unenvelope(plain: &[u8], context: &[u8]) -> io::Result<[u8; 32]> {
    if plain.len() != 48 || plain[32..] != bound(context) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the unwrapped data key belongs to another store or key",
        ));
    }
    Ok(plain[..32].try_into().expect("32 bytes"))
}

pub fn provider(uri: &str) -> io::Result<Arc<dyn KeyProvider>> {
    if let Some(rest) = uri.strip_prefix("vault-transit://") {
        let (mount, key) = rest.rsplit_once('/').ok_or_else(|| {
            io::Error::other(
                "--kms vault-transit://<mount>/<key>, e.g. vault-transit://transit/latticelog",
            )
        })?;
        let address = var("VAULT_ADDR").ok_or_else(|| io::Error::other("VAULT_ADDR is not set"))?;
        let token =
            secret("VAULT_TOKEN")?.ok_or_else(|| io::Error::other("VAULT_TOKEN is not set"))?;
        return Ok(Arc::new(Vault {
            address: address.trim_end_matches('/').to_owned(),
            mount: mount.trim_matches('/').to_owned(),
            key: key.to_owned(),
            token,
            namespace: var("VAULT_NAMESPACE"),
            agent: agent(),
        }));
    }
    if let Some(key) = uri.strip_prefix("aws-kms://") {
        let region = var("LATTICELOG_KMS_REGION")
            .or_else(|| var("AWS_REGION"))
            .unwrap_or_else(|| "us-east-1".into());
        let endpoint = var("LATTICELOG_KMS_ENDPOINT")
            .unwrap_or_else(|| format!("https://kms.{region}.amazonaws.com"));
        let (scheme, host) = endpoint
            .trim_end_matches('/')
            .split_once("://")
            .filter(|(scheme, host)| matches!(*scheme, "http" | "https") && !host.contains('/'))
            .map(|(scheme, host)| (scheme.to_owned(), host.to_owned()))
            .ok_or_else(|| {
                io::Error::other("LATTICELOG_KMS_ENDPOINT must look like https://host[:port]")
            })?;
        let credentials = s3::Credentials {
            access_key: var("AWS_ACCESS_KEY_ID").unwrap_or_default(),
            secret_key: secret("AWS_SECRET_ACCESS_KEY")?.unwrap_or_default(),
            session_token: var("AWS_SESSION_TOKEN"),
        };
        if credentials.access_key.is_empty() || credentials.secret_key.is_empty() {
            return Err(io::Error::other(
                "KMS credentials are missing (AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY)",
            ));
        }
        return Ok(Arc::new(Kms {
            key: key.to_owned(),
            region,
            scheme,
            host,
            credentials,
            agent: agent(),
        }));
    }
    Err(io::Error::other(
        "--kms must be vault-transit://<mount>/<key> or aws-kms://<key id or ARN>",
    ))
}

struct Vault {
    address: String,
    mount: String,
    key: String,
    token: String,
    namespace: Option<String>,
    agent: ureq::Agent,
}

impl Vault {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> io::Result<Value> {
        let url = format!("{}/v1/{}/{path}", self.address, self.mount);
        let failed =
            |error: ureq::Error| io::Error::other(format!("Vault {method} {path}: {error}"));
        let response = match body {
            Some(body) => {
                let mut request = self.agent.post(&url).header("X-Vault-Token", &self.token);
                if let Some(namespace) = &self.namespace {
                    request = request.header("X-Vault-Namespace", namespace);
                }
                request
                    .header("Content-Type", "application/json")
                    .send(body.to_string())
                    .map_err(failed)?
            }
            None => {
                let mut request = self.agent.get(&url).header("X-Vault-Token", &self.token);
                if let Some(namespace) = &self.namespace {
                    request = request.header("X-Vault-Namespace", namespace);
                }
                request.call().map_err(failed)?
            }
        };
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status >= 300 {
            // Vault's error list names what is wrong (missing key, denied policy) and never holds secrets we sent.
            let errors = value["errors"].to_string();
            let kind = if matches!(status, 401 | 403) {
                io::ErrorKind::PermissionDenied
            } else {
                io::ErrorKind::Other
            };
            return Err(io::Error::new(
                kind,
                format!("Vault {path}: HTTP {status} {errors}"),
            ));
        }
        Ok(value)
    }
}

impl KeyProvider for Vault {
    fn kind(&self) -> &'static str {
        "vault-transit"
    }

    fn current_kek(&self) -> io::Result<String> {
        let info = self.call("GET", &format!("keys/{}", self.key), None)?;
        let version = info["data"]["latest_version"].as_u64().unwrap_or(0);
        Ok(format!("vault:{}:v{version}", self.key))
    }

    fn wrap(&self, key: &[u8; 32], context: &[u8]) -> io::Result<(String, String)> {
        let reply = self.call(
            "POST",
            &format!("encrypt/{}", self.key),
            Some(json!({"plaintext": STANDARD.encode(envelope(key, context))})),
        )?;
        let ciphertext = reply["data"]["ciphertext"]
            .as_str()
            .ok_or_else(|| io::Error::other("Vault encrypt: no ciphertext in the answer"))?;
        let version = ciphertext.split(':').nth(1).unwrap_or("v0");
        Ok((
            format!("vault:{}:{version}", self.key),
            ciphertext.to_owned(),
        ))
    }

    fn unwrap(&self, _kek: &str, wrapped: &str, context: &[u8]) -> io::Result<[u8; 32]> {
        let reply = self.call(
            "POST",
            &format!("decrypt/{}", self.key),
            Some(json!({"ciphertext": wrapped})),
        )?;
        let plain = reply["data"]["plaintext"]
            .as_str()
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or_else(|| io::Error::other("Vault decrypt: no plaintext in the answer"))?;
        unenvelope(&plain, context)
    }

    fn describe(&self) -> Value {
        json!({"kind": "vault-transit", "address": self.address, "mount": self.mount, "key": self.key,
            "kek": self.current_kek().ok()})
    }
}

struct Kms {
    key: String,
    region: String,
    scheme: String,
    host: String,
    credentials: s3::Credentials,
    agent: ureq::Agent,
}

impl Kms {
    fn call(&self, action: &str, body: Value) -> io::Result<Value> {
        let payload = body.to_string();
        let payload_sha256 = s3::sha256_hex(payload.as_bytes());
        let date = s3::amz_date(std::time::SystemTime::now());
        let target = format!("TrentService.{action}");
        let mut headers = vec![
            ("content-type", "application/x-amz-json-1.1"),
            ("host", self.host.as_str()),
            ("x-amz-date", date.as_str()),
            ("x-amz-target", target.as_str()),
        ];
        if let Some(token) = &self.credentials.session_token {
            headers.push(("x-amz-security-token", token.as_str()));
        }
        let authorization = s3::authorization_for(
            "kms",
            &self.credentials,
            &self.region,
            "POST",
            "/",
            &[],
            &headers,
            &payload_sha256,
        );
        let mut request = self
            .agent
            .post(&format!("{}://{}/", self.scheme, self.host))
            .header("Authorization", &authorization)
            .header("Content-Type", "application/x-amz-json-1.1")
            .header("X-Amz-Date", &date)
            .header("X-Amz-Target", &target);
        if let Some(token) = &self.credentials.session_token {
            request = request.header("X-Amz-Security-Token", token);
        }
        let response = request
            .send(payload.as_bytes())
            .map_err(|error| io::Error::other(format!("KMS {action} at {}: {error}", self.host)))?;
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status >= 300 {
            let code = value["__type"].as_str().unwrap_or("unknown");
            let kind = if matches!(status, 400 | 403) && code.contains("Denied") {
                io::ErrorKind::PermissionDenied
            } else {
                io::ErrorKind::Other
            };
            return Err(io::Error::new(
                kind,
                format!("KMS {action}: HTTP {status} {code}"),
            ));
        }
        Ok(value)
    }

    fn encryption_context(context: &[u8]) -> Value {
        json!({"latticelog": super::hex(&bound(context))})
    }
}

impl KeyProvider for Kms {
    fn kind(&self) -> &'static str {
        "aws-kms"
    }

    fn current_kek(&self) -> io::Result<String> {
        Ok(self.key.clone())
    }

    fn wrap(&self, key: &[u8; 32], context: &[u8]) -> io::Result<(String, String)> {
        let reply = self.call(
            "Encrypt",
            json!({"KeyId": self.key, "Plaintext": STANDARD.encode(envelope(key, context)),
                "EncryptionContext": Self::encryption_context(context)}),
        )?;
        let blob = reply["CiphertextBlob"]
            .as_str()
            .ok_or_else(|| io::Error::other("KMS Encrypt: no CiphertextBlob in the answer"))?;
        Ok((
            reply["KeyId"].as_str().unwrap_or(&self.key).to_owned(),
            blob.to_owned(),
        ))
    }

    fn unwrap(&self, kek: &str, wrapped: &str, context: &[u8]) -> io::Result<[u8; 32]> {
        let reply = self.call(
            "Decrypt",
            json!({"KeyId": kek, "CiphertextBlob": wrapped, "EncryptionContext": Self::encryption_context(context)}),
        )?;
        let plain = reply["Plaintext"]
            .as_str()
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or_else(|| io::Error::other("KMS Decrypt: no Plaintext in the answer"))?;
        unenvelope(&plain, context)
    }

    fn describe(&self) -> Value {
        json!({"kind": "aws-kms", "key": self.key, "region": self.region, "endpoint": self.host, "kek": self.key})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_key_is_bound_to_its_context() {
        let key = [5; 32];
        let plain = envelope(&key, b"store\0id");
        assert_eq!(unenvelope(&plain, b"store\0id").unwrap(), key);
        assert!(unenvelope(&plain, b"other\0id").is_err());
        assert!(unenvelope(&plain[..40], b"store\0id").is_err());
    }

    #[test]
    fn provider_uris_are_checked() {
        assert!(provider("gcp-kms://x").is_err());
        assert!(provider("vault-transit://onlyone").is_err());
    }
}
