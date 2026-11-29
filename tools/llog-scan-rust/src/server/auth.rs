use super::{ApiError, ApiResult, Signature, valid_namespace};
use axum::http::{HeaderMap, StatusCode, header};
use hmac::{KeyInit, Mac};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub const INGEST: u8 = 1;
pub const READ: u8 = 2;
pub const ADMIN: u8 = 4;

pub struct Token {
    pub id: String,
    proof: [u8; 32],
    pub scopes: u8,
    pub namespaces: Vec<String>,
    producers: Vec<String>,
    rate: f64,
}

impl Token {
    pub fn allows_namespace(&self, ns: &str) -> bool {
        self.namespaces.iter().any(|item| item == "*" || item == ns)
    }

    pub fn namespace<'a>(&'a self, requested: Option<&'a str>) -> ApiResult<&'a str> {
        let ns = requested.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            self.namespaces
                .first()
                .map(String::as_str)
                .filter(|ns| *ns != "*")
                .unwrap_or("default")
        });
        if !valid_namespace(ns) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_namespace",
                "invalid namespace",
            ));
        }
        if !self.allows_namespace(ns) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden_namespace",
                "token cannot access this namespace",
            ));
        }
        Ok(ns)
    }
}

#[derive(Deserialize)]
struct FileTokens {
    tokens: Vec<FileToken>,
}

#[derive(Deserialize)]
struct FileToken {
    id: String,
    sha256: String,
    scopes: Option<Vec<String>>,
    namespaces: Option<Vec<String>>,
    producers: Option<Vec<String>>,
    #[serde(default)]
    records_per_second: f64,
}

struct Loaded {
    tokens: Vec<Arc<Token>>,
    modified: Option<SystemTime>,
    checked: Instant,
}
struct Bucket {
    remaining: f64,
    updated: Instant,
}

pub struct Auth {
    path: Option<PathBuf>,
    loaded: Mutex<Loaded>,
    quotas: Mutex<HashMap<String, Bucket>>,
    secret: [u8; 32],
}

fn proof(secret: &[u8; 32], hash: &[u8]) -> Signature {
    let mut mac = Signature::new_from_slice(secret).unwrap();
    mac.update(b"bearer\0");
    mac.update(hash);
    mac
}

impl Auth {
    pub fn fixed(namespace: String, bearer: &str, secret: [u8; 32]) -> Self {
        let token = Token {
            id: "benchmark".into(),
            proof: proof(&secret, &Sha256::digest(bearer))
                .finalize()
                .into_bytes()
                .into(),
            scopes: READ | INGEST | ADMIN,
            namespaces: vec![namespace],
            producers: vec!["*".into()],
            rate: 0.0,
        };
        Self {
            path: None,
            loaded: Mutex::new(Loaded {
                tokens: vec![Arc::new(token)],
                modified: None,
                checked: Instant::now(),
            }),
            quotas: Mutex::default(),
            secret,
        }
    }

    pub fn from_file(path: &Path, secret: [u8; 32]) -> io::Result<Self> {
        let modified = fs::metadata(path)?.modified()?;
        let tokens = Self::load(path, &secret)?;
        Ok(Self {
            path: Some(path.into()),
            loaded: Mutex::new(Loaded {
                tokens,
                modified: Some(modified),
                checked: Instant::now(),
            }),
            quotas: Mutex::default(),
            secret,
        })
    }

    fn load(path: &Path, secret: &[u8; 32]) -> io::Result<Vec<Arc<Token>>> {
        let file: FileTokens = serde_json::from_reader(fs::File::open(path)?)?;
        let mut tokens = Vec::new();
        for config in file.tokens {
            let Some(hash) = decode_hash(&config.sha256) else {
                return Err(crate::invalid(
                    "a token SHA-256 must be 64 hexadecimal characters",
                ));
            };
            let scopes = config.scopes.unwrap_or_else(|| vec!["ingest".into()]);
            let mut mask = 0;
            for scope in &scopes {
                mask |= match scope.as_str() {
                    "read" => READ,
                    "ingest" => INGEST,
                    "admin" => ADMIN,
                    _ => return Err(crate::invalid("unknown token scope")),
                };
            }
            let namespaces = config.namespaces.unwrap_or_else(|| vec!["default".into()]);
            if namespaces
                .iter()
                .any(|ns| ns != "*" && !valid_namespace(ns))
                || config.id.is_empty()
                || !config.records_per_second.is_finite()
                || config.records_per_second < 0.0
            {
                return Err(crate::invalid(
                    "invalid token identifier, namespace, or rate",
                ));
            }
            tokens.push(Arc::new(Token {
                id: config.id,
                scopes: mask,
                namespaces,
                proof: proof(secret, &hash).finalize().into_bytes().into(),
                producers: config.producers.unwrap_or_else(|| vec!["*".into()]),
                rate: config.records_per_second,
            }));
        }
        Ok(tokens)
    }

    pub fn authenticate(&self, headers: &HeaderMap) -> Option<Arc<Token>> {
        let authorization = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        let (scheme, bearer) = authorization.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("Bearer") || bearer.is_empty() {
            return None;
        }
        let offered = proof(&self.secret, &Sha256::digest(bearer));
        let mut state = self.loaded.lock().expect("token configuration");
        if let Some(path) = &self.path
            && state.checked.elapsed() >= Duration::from_secs(1)
        {
            state.checked = Instant::now();
            if let Ok(modified) = fs::metadata(path).and_then(|m| m.modified())
                && state.modified != Some(modified)
                && let Ok(tokens) = Self::load(path, &self.secret)
            {
                state.tokens = tokens;
                state.modified = Some(modified);
            }
        }
        let mut matched = None;
        for token in &state.tokens {
            if offered.clone().verify_slice(&token.proof).is_ok() {
                matched = Some(token.clone());
            }
        }
        matched
    }

    pub fn require(&self, headers: &HeaderMap, scope: u8) -> ApiResult<Arc<Token>> {
        let token = self.authenticate(headers).ok_or_else(|| {
            ApiError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "valid bearer token required",
            )
        })?;
        if token.scopes & scope != scope {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden_scope",
                "token lacks the required scope",
            ));
        }
        Ok(token)
    }

    pub fn authorize_batch(&self, token: &Token, producer: &str, count: u32) -> ApiResult<()> {
        if !token
            .producers
            .iter()
            .any(|p| p == "*" || p.eq_ignore_ascii_case(producer))
        {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden_producer",
                "token cannot send for this producer",
            ));
        }
        if token.rate == 0.0 {
            return Ok(());
        }
        let burst = token.rate * 2.0;
        let count = f64::from(count);
        let now = Instant::now();
        let mut quotas = self.quotas.lock().expect("ingest quotas");
        let bucket = quotas.entry(token.id.clone()).or_insert(Bucket {
            remaining: burst,
            updated: now,
        });
        bucket.remaining = burst.min(
            bucket.remaining
                + now.saturating_duration_since(bucket.updated).as_secs_f64() * token.rate,
        );
        bucket.updated = now;
        if bucket.remaining >= count.min(burst) {
            bucket.remaining -= count;
            return Ok(());
        }
        let retry = ((count - bucket.remaining) / token.rate).max(1.0).ceil() as u64;
        Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "ingest rate exceeded",
        )
        .retry_after(retry))
    }
}

fn decode_hash(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0; 32];
    for (i, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        out[i] =
            ((pair[0] as char).to_digit(16)? as u8) << 4 | (pair[1] as char).to_digit(16)? as u8;
    }
    Some(out)
}
