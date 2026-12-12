//! Data keys of encrypted live data (ADR-0015, envelope encryption).
//!
//! Each namespace has its own data keys: random 256-bit keys that seal its frames (`frames`). They are stored only
//! wrapped (encrypted) by a key-encryption key (KEK) that a [`KeyProvider`] holds, in `<store>/KEYS.json`:
//!
//! ```json
//! {"format": "latticelog.data-keys.v1", "store_id": "…", "active": "<id>",
//!  "keys": [{"id": "<16 hex>", "provider": "local", "kek": "<KEK id>", "wrapped": "<base64>", "created": 0}]}
//! ```
//!
//! The wrapping is bound to the store and the key ID (associated data), so a wrapped key copied to another store does
//! not unwrap. Rotating the KEK rewraps these few entries (`rewrap`), never the records; rotating a data key starts a
//! new one for new frames, and a re-encryption rewrite moves old segments to it. No data key is ever written in clear.
use super::{crypt::Keyring, frames, hex, now_nanos, time_text};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};

pub const FILE: &str = "KEYS.json";
const FORMAT: &str = "latticelog.data-keys.v1";

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Holds the key-encryption key. Implementations never return it; they only wrap and unwrap data keys.
pub trait KeyProvider: Send + Sync {
    /// `local`, `command`, `vault-transit`, `aws-kms`.
    fn kind(&self) -> &'static str;
    /// The KEK that new wraps use.
    fn current_kek(&self) -> io::Result<String>;
    /// `(kek id, wrapped key)`.
    fn wrap(&self, key: &[u8; 32], context: &[u8]) -> io::Result<(String, String)>;
    fn unwrap(&self, kek: &str, wrapped: &str, context: &[u8]) -> io::Result<[u8; 32]>;
    /// What the console shows: kind, KEK id, where it lives; never a secret.
    fn describe(&self) -> Value;
}

/// KEKs from a key file (`--encryption-key-file`) or printed by a command (`--key-command`).
pub struct KeyringProvider {
    keyring: Arc<Keyring>,
    kind: &'static str,
    source: String,
}

impl KeyringProvider {
    pub fn keyring(&self) -> Arc<Keyring> {
        self.keyring.clone()
    }

    pub fn file(keyring: Arc<Keyring>, path: &Path) -> Self {
        Self {
            keyring,
            kind: "local",
            source: path.display().to_string(),
        }
    }

    /// Runs `command` (through the system shell) and reads its standard output as a key file. This is how keys kept
    /// by an operating system's secret store are used: `secret-tool lookup …`, `security find-generic-password -w …`,
    /// or a PowerShell `Get-Secret`. The command line is shown in the console; the output is never stored.
    pub fn command(command: &str) -> io::Result<Self> {
        let output = if cfg!(windows) {
            Command::new("cmd").args(["/C", command]).output()
        } else {
            Command::new("sh").args(["-c", command]).output()
        }
        .map_err(|error| io::Error::new(error.kind(), format!("key command: {error}")))?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "key command failed ({}); its error output is not shown because it may hold secrets",
                output.status
            )));
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| invalid("key command output is not UTF-8"))?;
        Ok(Self {
            keyring: Arc::new(Keyring::parse(&text)?),
            kind: "command",
            source: command.to_owned(),
        })
    }
}

const WRAP_PURPOSE: &[u8] = b"latticelog.data-key.v1\0";

impl KeyProvider for KeyringProvider {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn current_kek(&self) -> io::Result<String> {
        Ok(self.keyring.active_id())
    }

    fn wrap(&self, key: &[u8; 32], context: &[u8]) -> io::Result<(String, String)> {
        let (id, kek) = self.keyring.active_key();
        let mut aad = WRAP_PURPOSE.to_vec();
        aad.extend_from_slice(context);
        let mut sealed = Vec::new();
        frames::seal(&kek, &aad, key, &mut sealed)?;
        Ok((hex(&id), STANDARD.encode(sealed)))
    }

    fn unwrap(&self, kek: &str, wrapped: &str, context: &[u8]) -> io::Result<[u8; 32]> {
        let key = self.keyring.key(kek).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("key-encryption key {kek} is not in the key file"),
            )
        })?;
        let sealed = STANDARD
            .decode(wrapped)
            .map_err(|_| invalid("wrapped data key is not base64"))?;
        if sealed.len() < 24 + 16 {
            return Err(invalid("wrapped data key too short"));
        }
        let mut aad = WRAP_PURPOSE.to_vec();
        aad.extend_from_slice(context);
        let mut plain = Vec::new();
        frames::open(&key, &aad, &sealed, &mut plain)?;
        plain
            .try_into()
            .map_err(|_| invalid("a data key has 32 bytes"))
    }

    fn describe(&self) -> Value {
        json!({"kind": self.kind, "kek": self.keyring.active_id(), "keks": self.keyring.ids(), "source": self.source})
    }
}

/// The associated data of a wrapped data key: the store and the key's ID.
fn context(store_id: &str, id: &str) -> Vec<u8> {
    format!("{store_id}\0{id}").into_bytes()
}

/// Data keys of the namespaces of one server.
pub struct DataKeys {
    provider: Arc<dyn KeyProvider>,
    /// Serializes changes to `KEYS.json` files.
    changes: Mutex<()>,
}

fn read(dir: &Path) -> io::Result<Option<Value>> {
    match fs::read(dir.join(FILE)) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)?;
            if value["format"] != FORMAT {
                return Err(invalid(format!("{FILE}: unknown format")));
            }
            Ok(Some(value))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write(dir: &Path, value: &Value) -> io::Result<()> {
    let staging = dir.join(format!("{FILE}.tmp"));
    {
        use std::io::Write;
        let mut file = fs::File::create(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
    }
    fs::rename(&staging, dir.join(FILE))?;
    super::store::sync_dir(dir)
}

fn parse_id(text: &str) -> io::Result<[u8; 8]> {
    let bytes = (0..text.len())
        .step_by(2)
        .map(|i| {
            text.get(i..i + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        })
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(|| invalid("invalid data key id"))?;
    bytes.try_into().map_err(|_| invalid("invalid data key id"))
}

impl DataKeys {
    pub fn new(provider: Arc<dyn KeyProvider>) -> Self {
        Self {
            provider,
            changes: Mutex::new(()),
        }
    }

    pub fn provider(&self) -> &dyn KeyProvider {
        self.provider.as_ref()
    }

    /// Unwraps and registers every data key of the store in `dir` (so its segments can be read), and returns the
    /// active one. `None` when the store has no data keys yet.
    pub fn load(&self, dir: &Path) -> io::Result<Option<Arc<frames::Sealer>>> {
        let Some(value) = read(dir)? else {
            return Ok(None);
        };
        let store_id = value["store_id"].as_str().unwrap_or_default().to_owned();
        let mut active = None;
        for entry in value["keys"].as_array().into_iter().flatten() {
            let id = entry["id"].as_str().unwrap_or_default();
            let parsed = parse_id(id)?;
            let key = self
                .provider
                .unwrap(
                    entry["kek"].as_str().unwrap_or_default(),
                    entry["wrapped"].as_str().unwrap_or_default(),
                    &context(&store_id, id),
                )
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("data key {id} of {}: {error}", dir.display()),
                    )
                })?;
            let sealer = frames::Sealer::new(parsed, key);
            if value["active"].as_str() == Some(id) {
                active = Some(Arc::new(sealer));
            }
        }
        active
            .ok_or_else(|| invalid(format!("{FILE}: the active data key is missing")))
            .map(Some)
    }

    /// The active data key of the store, made and saved first when it has none.
    pub fn ensure(&self, dir: &Path, store_id: &str) -> io::Result<Arc<frames::Sealer>> {
        let _changes = self.changes.lock().expect("data key changes");
        if let Some(active) = self.load(dir)? {
            return Ok(active);
        }
        self.add_key(dir, store_id, None)
    }

    /// Starts a new data key for new frames; older keys keep opening older frames.
    pub fn rotate(&self, dir: &Path, store_id: &str) -> io::Result<Arc<frames::Sealer>> {
        let _changes = self.changes.lock().expect("data key changes");
        let current = read(dir)?;
        self.add_key(dir, store_id, current)
    }

    fn add_key(
        &self,
        dir: &Path,
        store_id: &str,
        current: Option<Value>,
    ) -> io::Result<Arc<frames::Sealer>> {
        let mut key = [0; 32];
        let mut id = [0; 8];
        getrandom::fill(&mut key).map_err(|error| io::Error::other(error.to_string()))?;
        getrandom::fill(&mut id).map_err(|error| io::Error::other(error.to_string()))?;
        let id_text = hex(&id);
        let (kek, wrapped) = self.provider.wrap(&key, &context(store_id, &id_text))?;
        let mut value = current.unwrap_or_else(
            || json!({"format": FORMAT, "store_id": store_id, "active": null, "keys": []}),
        );
        value["keys"].as_array_mut().ok_or_else(|| invalid("KEYS.json has no key list"))?.push(json!({
            "id": id_text, "provider": self.provider.kind(), "kek": kek, "wrapped": wrapped, "created": now_nanos(),
        }));
        value["active"] = json!(id_text);
        write(dir, &value)?;
        Ok(Arc::new(frames::Sealer::new(id, key)))
    }

    /// Wraps every data key of the store again with the provider's current KEK (after a KEK rotation). Returns how
    /// many entries changed. Records are not touched.
    pub fn rewrap(&self, dir: &Path) -> io::Result<usize> {
        let _changes = self.changes.lock().expect("data key changes");
        let Some(mut value) = read(dir)? else {
            return Ok(0);
        };
        let store_id = value["store_id"].as_str().unwrap_or_default().to_owned();
        let current = self.provider.current_kek()?;
        let mut changed = 0;
        for entry in value["keys"].as_array_mut().into_iter().flatten() {
            if entry["kek"].as_str() == Some(current.as_str()) {
                continue;
            }
            let id = entry["id"].as_str().unwrap_or_default().to_owned();
            let key = self.provider.unwrap(
                entry["kek"].as_str().unwrap_or_default(),
                entry["wrapped"].as_str().unwrap_or_default(),
                &context(&store_id, &id),
            )?;
            let (kek, wrapped) = self.provider.wrap(&key, &context(&store_id, &id))?;
            entry["kek"] = json!(kek);
            entry["wrapped"] = json!(wrapped);
            entry["provider"] = json!(self.provider.kind());
            changed += 1;
        }
        if changed > 0 {
            write(dir, &value)?;
        }
        Ok(changed)
    }
}

static LOADER: std::sync::RwLock<Option<Arc<DataKeys>>> = std::sync::RwLock::new(None);

/// Makes `keys` the provider that opens the data keys of store copies (backups, restores) in this process.
pub fn install(keys: Arc<DataKeys>) {
    *LOADER.write().expect("data key loader") = Some(keys);
}

/// Registers the data keys of a store copy (a backup, a restore in progress) so its encrypted segments can be read.
/// A copy without `KEYS.json` needs nothing.
pub fn register_copy(dir: &Path) -> io::Result<()> {
    if !dir.join(FILE).is_file() {
        return Ok(());
    }
    let loader = LOADER.read().expect("data key loader").clone().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "its segments are encrypted: give the key provider (--encryption-key-file, --key-command or --kms)",
        )
    })?;
    loader.load(dir).map(|_| ())
}

/// The data keys of a store as the console shows them (IDs, KEKs, dates; never key material).
pub fn describe(dir: &Path) -> Value {
    match read(dir) {
        Ok(Some(value)) => json!({
            "active": value["active"],
            "keys": value["keys"].as_array().into_iter().flatten().map(|entry| json!({
                "id": entry["id"], "provider": entry["provider"], "kek": entry["kek"],
                "created": entry["created"].as_i64().map(time_text),
            })).collect::<Vec<_>>(),
        }),
        Ok(None) => json!({"active": null, "keys": []}),
        Err(error) => json!({"error": error.to_string()}),
    }
}

/// The data key ID of a segment's first encrypted frame, read from its first bytes; `None` for a plaintext segment.
pub fn segment_key(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = [0; 40 + 24 + 8];
    fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    (head[40 + 3] == 1).then(|| hex(&head[64..72]))
}

#[cfg(all(test, feature = "encryption"))]
mod tests {
    use super::*;

    fn provider(text: &str) -> Arc<dyn KeyProvider> {
        Arc::new(KeyringProvider {
            keyring: Arc::new(Keyring::parse(text).unwrap()),
            kind: "local",
            source: "test".into(),
        })
    }

    const K1: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const K2: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

    #[test]
    fn data_keys_are_wrapped_rotated_and_rewrapped() {
        let dir = std::env::temp_dir().join(format!("llog-datakeys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = "0123456789abcdef0123456789abcdef";
        let keys = DataKeys::new(provider(K1));
        let first = keys.ensure(&dir, store).unwrap();
        assert_eq!(
            keys.ensure(&dir, store).unwrap().id(),
            first.id(),
            "ensure keeps the active key"
        );
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains(K1), "{text}");
        let second = keys.rotate(&dir, store).unwrap();
        assert_ne!(second.id(), first.id());
        assert_eq!(keys.load(&dir).unwrap().unwrap().id(), second.id());
        // A new KEK first: both data keys are rewrapped with it, and the old KEK is no longer needed.
        let rotated = DataKeys::new(provider(&format!("{K2}\n{K1}")));
        assert_eq!(rotated.rewrap(&dir).unwrap(), 2);
        assert_eq!(rotated.rewrap(&dir).unwrap(), 0);
        let only_new = DataKeys::new(provider(K2));
        assert_eq!(only_new.load(&dir).unwrap().unwrap().id(), second.id());
        // The old KEK alone no longer opens them; a wrapped key moved to another store does not unwrap.
        assert!(DataKeys::new(provider(K1)).load(&dir).is_err());
        let mut value: Value =
            serde_json::from_str(&fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
        value["store_id"] = json!("ffffffffffffffffffffffffffffffff");
        fs::write(dir.join(FILE), value.to_string()).unwrap();
        assert!(only_new.load(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
