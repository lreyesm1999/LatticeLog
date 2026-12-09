use super::{ApiError, ApiResult, Signature, control::ManagedToken, valid_namespace};
use axum::http::{HeaderMap, StatusCode, header};
use hmac::{KeyInit, Mac};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

/// `last_used` of a token is rewritten at most once a minute.
const LAST_USED_STEP: i64 = 60_000_000_000;

pub const INGEST: u8 = 1;
pub const READ: u8 = 2;
pub const ADMIN: u8 = 4;
/// Sending replicated data and the control plane to a replica (`--replica`). Only the tokens file can grant it: it
/// replaces the replica's whole control plane, so it is worth as much as a global `admin` token.
pub const REPLICATE: u8 = 8;

pub struct Token {
    pub id: String,
    proof: [u8; 32],
    pub scopes: u8,
    pub namespaces: Vec<String>,
    pub producers: Vec<String>,
    pub rate: f64,
    /// Nanoseconds since the epoch after which the token is refused (managed tokens only).
    pub expires: Option<i64>,
    /// Where the token is defined: `file` (the tokens file), `managed` (control plane) or `fixed` (pilot mode).
    pub source: &'static str,
}

impl Token {
    /// The server itself, for what it does on its own (evaluating alerts): administrative scope on every namespace.
    /// It has no secret, so no request can authenticate as it.
    pub fn system() -> Self {
        Self {
            id: "server".into(),
            proof: [0; 32],
            scopes: ADMIN,
            namespaces: vec!["*".into()],
            producers: Vec::new(),
            rate: 0.0,
            expires: None,
            source: "server",
        }
    }

    pub fn allows_namespace(&self, ns: &str) -> bool {
        self.namespaces.iter().any(|item| item == "*" || item == ns)
    }

    /// True when the token can reach every namespace: only such tokens see server-wide state.
    pub fn global(&self) -> bool {
        self.namespaces.iter().any(|item| item == "*")
    }

    pub fn scope_names(&self) -> Vec<&'static str> {
        [
            (READ, "read"),
            (INGEST, "ingest"),
            (ADMIN, "admin"),
            (REPLICATE, "replicate"),
        ]
        .into_iter()
        .filter(|(bit, _)| self.scopes & bit != 0)
        .map(|(_, name)| name)
        .collect()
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
    managed: Vec<Arc<Token>>,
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
    /// Token id → when it last authenticated (nanoseconds), in memory only. Read-mostly: a request takes the read lock
    /// and compares one atomic; the write lock is only taken the first time a token is seen.
    last_used: RwLock<HashMap<String, AtomicI64>>,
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
            expires: None,
            source: "fixed",
        };
        Self {
            path: None,
            loaded: Mutex::new(Loaded {
                tokens: vec![Arc::new(token)],
                managed: Vec::new(),
                modified: None,
                checked: Instant::now(),
            }),
            quotas: Mutex::default(),
            secret,
            last_used: RwLock::default(),
        }
    }

    /// No tokens file: only the managed tokens of the control plane authenticate (a server set up by `init` or by
    /// the first-run setup).
    pub fn without_file(secret: [u8; 32]) -> Self {
        Self {
            path: None,
            loaded: Mutex::new(Loaded {
                tokens: Vec::new(),
                managed: Vec::new(),
                modified: None,
                checked: Instant::now(),
            }),
            quotas: Mutex::default(),
            secret,
            last_used: RwLock::default(),
        }
    }

    pub fn from_file(path: &Path, secret: [u8; 32]) -> io::Result<Self> {
        let modified = fs::metadata(path)?.modified()?;
        let tokens = Self::load(path, &secret)?;
        Ok(Self {
            path: Some(path.into()),
            loaded: Mutex::new(Loaded {
                tokens,
                managed: Vec::new(),
                modified: Some(modified),
                checked: Instant::now(),
            }),
            quotas: Mutex::default(),
            secret,
            last_used: RwLock::default(),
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
            let mask =
                file_scope_mask(&scopes).ok_or_else(|| crate::invalid("unknown token scope"))?;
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
                expires: None,
                source: "file",
            }));
        }
        Ok(tokens)
    }

    /// Replaces the tokens defined by the control plane. Revoked tokens are left out; expired ones are kept and
    /// refused at authentication, so a token that expires needs no change to stop working.
    pub fn set_managed(&self, configured: &[ManagedToken]) {
        let mut managed = Vec::new();
        for config in configured.iter().filter(|token| token.revoked.is_none()) {
            let (Some(hash), Some(scopes)) =
                (decode_hash(&config.sha256), scope_mask(&config.scopes))
            else {
                eprintln!(
                    "control plane: token {} is malformed and was skipped",
                    config.id
                );
                continue;
            };
            managed.push(Arc::new(Token {
                id: config.id.clone(),
                proof: proof(&self.secret, &hash).finalize().into_bytes().into(),
                scopes,
                namespaces: config.namespaces.clone(),
                producers: config.producers.clone(),
                rate: config.records_per_second,
                expires: config.expires,
                source: "managed",
            }));
        }
        self.loaded.lock().expect("token configuration").managed = managed;
    }

    /// The tokens of the tokens file, which the API lists but cannot change.
    pub fn file_tokens(&self) -> Vec<Arc<Token>> {
        self.loaded
            .lock()
            .expect("token configuration")
            .tokens
            .clone()
    }

    /// True when a token with this identifier exists in the tokens file.
    pub fn file_token_exists(&self, id: &str) -> bool {
        self.loaded
            .lock()
            .expect("token configuration")
            .tokens
            .iter()
            .any(|token| token.id == id)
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
        let now = super::now_nanos();
        let mut matched = None;
        // Every token is checked, so the time taken does not depend on which one matched.
        for token in state.tokens.iter().chain(&state.managed) {
            if offered.clone().verify_slice(&token.proof).is_ok()
                && token.expires.is_none_or(|expires| now < expires)
            {
                matched = Some(token.clone());
            }
        }
        drop(state);
        if let Some(token) = &matched {
            self.touch(&token.id, now);
        }
        matched
    }

    /// Notes that `id` authenticated at `now`, at most once a minute per token.
    fn touch(&self, id: &str, now: i64) {
        if let Some(slot) = self.last_used.read().expect("token use").get(id) {
            let last = slot.load(Ordering::Relaxed);
            if now - last >= LAST_USED_STEP {
                let _ = slot.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed);
            }
            return;
        }
        self.last_used
            .write()
            .expect("token use")
            .entry(id.to_owned())
            .or_insert_with(|| AtomicI64::new(now));
    }

    /// When the token last authenticated in this process (to the minute), if it did.
    pub fn last_used(&self, id: &str) -> Option<i64> {
        self.last_used
            .read()
            .expect("token use")
            .get(id)
            .map(|slot| slot.load(Ordering::Relaxed))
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
        self.take(
            &format!("token:{}", token.id),
            token.rate,
            count,
            "rate_limited",
        )
    }

    /// Takes `count` records from the bucket `key` refilled at `rate` per second (0 means unlimited).
    pub fn take(&self, key: &str, rate: f64, count: u32, code: &str) -> ApiResult<()> {
        if rate <= 0.0 {
            return Ok(());
        }
        let burst = rate * 2.0;
        let count = f64::from(count);
        let now = Instant::now();
        let mut quotas = self.quotas.lock().expect("ingest quotas");
        let bucket = quotas.entry(key.to_owned()).or_insert(Bucket {
            remaining: burst,
            updated: now,
        });
        bucket.remaining = burst.min(
            bucket.remaining + now.saturating_duration_since(bucket.updated).as_secs_f64() * rate,
        );
        bucket.updated = now;
        if bucket.remaining >= count.min(burst) {
            bucket.remaining -= count;
            return Ok(());
        }
        let retry = ((count - bucket.remaining) / rate).max(1.0).ceil() as u64;
        Err(
            ApiError::new(StatusCode::TOO_MANY_REQUESTS, code, "ingest rate exceeded")
                .retry_after(retry),
        )
    }
}

/// Scopes of the tokens file: those of managed tokens and `replicate`.
pub fn file_scope_mask(scopes: &[String]) -> Option<u8> {
    let mut mask = 0;
    for scope in scopes {
        mask |= match scope.as_str() {
            "replicate" => REPLICATE,
            other => scope_mask(std::slice::from_ref(&other.to_owned()))?,
        };
    }
    Some(mask)
}

/// Scopes a managed token can have (never `replicate`).
pub fn scope_mask(scopes: &[String]) -> Option<u8> {
    let mut mask = 0;
    for scope in scopes {
        mask |= match scope.as_str() {
            "read" => READ,
            "ingest" => INGEST,
            "admin" => ADMIN,
            _ => return None,
        };
    }
    Some(mask)
}

pub fn decode_hash(text: &str) -> Option<[u8; 32]> {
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
