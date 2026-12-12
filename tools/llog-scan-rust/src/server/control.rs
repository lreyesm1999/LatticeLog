//! The control plane: administrative state of a server (namespaces, managed tokens, settings and scheduled jobs).
//!
//! It lives in one small file, `control.json`, in the data directory. Every change is applied to a copy, written to a
//! temporary file, flushed, and renamed over the old one, so a crash leaves either the old or the new state, never a
//! mix. No external database is needed; the file is small (configuration, not records) and changes are rare.
//!
//! Secrets are never stored: a managed token keeps the SHA-256 of its bearer, like the tokens file.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{RwLock, RwLockReadGuard},
};

pub const FORMAT: &str = "latticelog.control.v1";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct State {
    #[serde(default = "format")]
    pub format: String,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub namespaces: BTreeMap<String, NamespaceConfig>,
    #[serde(default)]
    pub tokens: Vec<ManagedToken>,
    #[serde(default)]
    pub jobs: BTreeMap<String, Job>,
    /// Acknowledged alerts and silences. Left out of the file while empty, so a server older than this field reads
    /// the file unchanged.
    #[serde(default, skip_serializing_if = "Alerting::is_empty")]
    pub alerting: Alerting,
    /// Incremented on every change; a replica applies a primary's state only when it is newer (`ha`).
    #[serde(default)]
    pub revision: u64,
}

fn format() -> String {
    FORMAT.into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Alerting {
    /// Alert id (`kind:target`) → who acknowledged it. Removed when the alert clears, so it comes back if it is
    /// raised again.
    #[serde(default)]
    pub acks: BTreeMap<String, AlertAck>,
    #[serde(default)]
    pub silences: Vec<Silence>,
}

impl Alerting {
    pub fn is_empty(&self) -> bool {
        self.acks.is_empty() && self.silences.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AlertAck {
    pub by: String,
    /// Nanoseconds since the epoch.
    pub at: i64,
    #[serde(default)]
    pub note: String,
}

/// Hides the alerts it matches from the counts until `until`; they stay listed, marked silenced.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Silence {
    pub id: String,
    /// An alert id (`kind:target`), or a kind alone for every alert of that kind.
    pub matcher: String,
    pub until: i64,
    pub reason: String,
    pub by: String,
    pub at: i64,
}

impl Silence {
    pub fn matches(&self, alert_id: &str) -> bool {
        self.matcher == alert_id
            || alert_id
                .split_once(':')
                .is_some_and(|(kind, _)| kind == self.matcher)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    /// Refuse ingestion into namespaces that were not created explicitly. Off by default: producers create them.
    #[serde(default)]
    pub require_explicit_namespaces: bool,
    /// Retention applied to namespaces without their own policy by the `retention` job.
    #[serde(default)]
    pub default_retention: Option<Retention>,
    /// Below this much free disk space, an alert is raised (data is never deleted for it automatically).
    #[serde(default)]
    pub min_free_mb: Option<u64>,
    /// Days a deleted namespace stays recoverable in `trash/` before the `purge_trash` job may remove it.
    #[serde(default = "trash_days")]
    pub trash_days: u32,
    /// Jobs that may run at the same time.
    #[serde(default = "one")]
    pub max_concurrent_jobs: u32,
}

fn trash_days() -> u32 {
    7
}
fn one() -> u32 {
    1
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            require_explicit_namespaces: false,
            default_retention: None,
            min_free_mb: None,
            trash_days: trash_days(),
            max_concurrent_jobs: one(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Retention {
    /// A duration such as `30d` or `12h`: sealed segments whose newest record is older are removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<String>,
    /// Oldest sealed segments are removed while the namespace is larger than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_mb: Option<u64>,
    /// Copy segments to the archive directory, verified, before removing them.
    #[serde(default)]
    pub archive: bool,
    /// Per-record classes, first match wins: records matching a rule's `where` expire after its `max_age` (or never,
    /// with `keep`). Records matching no rule follow `max_age`. With rules, sealed segments whose records expire at
    /// different times are rewritten without the expired records instead of being kept or deleted whole. Left out of
    /// the file while empty, so a policy without rules is written exactly as earlier releases wrote it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RetentionRule>,
}

/// One class of records in a retention policy.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RetentionRule {
    /// A filter of the query language (`specs/query-language.md`), e.g. `level <= DEBUG` or `service = 'billing'`.
    #[serde(rename = "where")]
    pub filter: String,
    /// How long matching records are kept. Without it (and without `keep`) they never expire by age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<String>,
    /// Matching records are never removed by retention, also not by `max_mb`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    /// A label for reports and history.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// A legal hold on the records a filter matches: retention and erasure never remove them. Only an administrator of
/// every namespace can lift one.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RecordHold {
    pub id: String,
    #[serde(rename = "where")]
    pub filter: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NamespaceState {
    #[default]
    Active,
    /// Refuses ingestion; reads and administration still work.
    Disabled,
    /// Being moved to the trash; refuses everything.
    Deleting,
    /// In `trash/`, recoverable until purged.
    Deleted,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Quota {
    /// Ingestion is refused while the namespace's segments take more than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_mb: Option<u64>,
    /// Records per second accepted for the whole namespace (all tokens together), with a burst of twice that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records_per_second: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NamespaceConfig {
    pub created: i64,
    #[serde(default)]
    pub state: NamespaceState,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub quota: Quota,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    /// Legal hold: retention, erasure and deletion are refused while it is set.
    #[serde(default)]
    pub legal_hold: bool,
    /// When the hold was set, by which token, and why; set when the hold is turned on, cleared when it is lifted.
    /// Omitted while unset, so a `control.json` without a hold stays exactly as earlier releases wrote it; servers
    /// that do not know these fields ignore them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_hold_since: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub legal_hold_by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub legal_hold_reason: String,
    /// Legal holds on some of the namespace's records. Left out of the file while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<RecordHold>,
    /// Storage tiers: when sealed segments move to object storage (warm) and to an archival class (cold).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiering: Option<Tiering>,
    /// Where the namespace sits in `trash/` while it is deleted, and since when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
}

/// When a namespace's sealed segments leave local disk (ADR-0016). Ages count from a segment's newest record.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Tiering {
    /// Sealed segments whose newest record is older than this move to object storage and are read from there.
    pub warm_after: String,
    /// Remote segments older than this move to `cold_storage_class` and are skipped by queries until recalled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_after: Option<String>,
    #[serde(default = "cold_class", skip_serializing_if = "String::is_empty")]
    pub cold_storage_class: String,
}

fn cold_class() -> String {
    "GLACIER".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ManagedToken {
    pub id: String,
    pub sha256: String,
    pub scopes: Vec<String>,
    pub namespaces: Vec<String>,
    #[serde(default = "any")]
    pub producers: Vec<String>,
    #[serde(default)]
    pub records_per_second: f64,
    pub created: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated_from: Option<String>,
}

fn any() -> Vec<String> {
    vec!["*".into()]
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Retention,
    Verify,
    Backup,
    VerifyBackups,
    RestoreTest,
    Compact,
    PurgeTrash,
    /// Moves segments between storage tiers (ADR-0016).
    Tiering,
}

impl JobKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Retention => "retention",
            Self::Verify => "verify",
            Self::Backup => "backup",
            Self::VerifyBackups => "verify_backups",
            Self::RestoreTest => "restore_test",
            Self::Compact => "compact",
            Self::PurgeTrash => "purge_trash",
            Self::Tiering => "tiering",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Schedule {
    /// A fixed interval such as `15m`, `6h` or `1d`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    /// Five cron fields in UTC: minute hour day-of-month month day-of-week.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Job {
    pub id: String,
    pub kind: JobKind,
    /// One namespace, or `*` for every namespace the job's creator could administer.
    pub namespace: String,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "three")]
    pub max_retries: u32,
    /// Kind-specific options: `dry_run` (retention), `keep` (backup), `policy`/`target_mb` (compact).
    #[serde(default)]
    pub options: Value,
    pub created: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_by: String,
    /// The namespaces the creator could administer, which bounds `*` (a job never reaches further than its creator).
    #[serde(default = "any")]
    pub scope: Vec<String>,
    #[serde(default)]
    pub status: JobStatus,
}

fn yes() -> bool {
    true
}
fn three() -> u32 {
    3
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct JobStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due: Option<i64>,
    /// The run in progress; a value left after a restart marks an interrupted run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_finished: Option<i64>,
    /// Consecutive failed attempts of the current occurrence.
    #[serde(default)]
    pub attempts: u32,
}

pub struct Control {
    path: Option<PathBuf>,
    state: RwLock<State>,
}

impl Control {
    /// A control plane kept only in memory (benchmark and pilot modes).
    pub fn memory() -> Self {
        Self {
            path: None,
            state: RwLock::new(State {
                format: FORMAT.into(),
                ..State::default()
            }),
        }
    }

    pub fn open(data: &Path) -> io::Result<Self> {
        let path = data.join("control.json");
        let state = match fs::read(&path) {
            Ok(bytes) => {
                let state: State = serde_json::from_slice(&bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("control.json is not valid: {error}"),
                    )
                })?;
                if state.format != FORMAT {
                    return Err(crate::invalid("unsupported control.json format"));
                }
                state
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => State {
                format: FORMAT.into(),
                ..State::default()
            },
            Err(error) => return Err(error),
        };
        // A temporary file left by a crash before its rename is not the state; drop it.
        let _ = fs::remove_file(data.join("control.json.tmp"));
        Ok(Self {
            path: Some(path),
            state: RwLock::new(state),
        })
    }

    /// True when the state is kept in a file (a configured server), false in pilot and benchmark modes.
    pub fn persistent(&self) -> bool {
        self.path.is_some()
    }

    pub fn read(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().expect("control state")
    }

    /// Applies `change` to a copy and persists it; the state in memory changes only once the file is durable.
    pub fn update<R, E: From<io::Error>>(
        &self,
        change: impl FnOnce(&mut State) -> Result<R, E>,
    ) -> Result<R, E> {
        let mut current = self.state.write().expect("control state");
        let mut next = current.clone();
        let result = change(&mut next)?;
        if next != *current {
            next.revision = current.revision + 1;
            self.persist(&next)?;
            *current = next;
        }
        Ok(result)
    }

    fn persist(&self, state: &State) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let staging = path.with_extension("json.tmp");
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(state)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, path)?;
        sync_parent(path)
    }
}

pub fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Parses `90s`, `15m`, `1.5h`, `30d` or `2w` into nanoseconds.
pub fn duration(text: &str) -> Option<i64> {
    let text = text.trim();
    if !text.is_ascii() {
        return None; // the unit is one ASCII letter; slicing below must stay on a character boundary
    }
    let split = text.len().checked_sub(1)?;
    let (number, unit) = text.split_at(split);
    let number: f64 = number
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite() && *n > 0.0)?;
    let unit = match unit {
        "s" => 1e9,
        "m" => 60e9,
        "h" => 3600e9,
        "d" => 86400e9,
        "w" => 604800e9,
        _ => return None,
    };
    let value = number * unit;
    // At most 100 years: added to the current time it stays far inside an i64 of nanoseconds.
    const LIMIT: f64 = 100.0 * 365.25 * 86400e9;
    (1.0..=LIMIT).contains(&value).then_some(value as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_never_panic_or_overflow() {
        assert_eq!(duration("90s"), Some(90_000_000_000));
        assert_eq!(duration("1.5h"), Some(5_400_000_000_000));
        // A multibyte last character once panicked inside a lock (finding of the phase 5 review).
        for text in ["1é", "é", "1日", "", "s", "-1d", "NaNd", "infd"] {
            assert_eq!(duration(text), None, "{text:?}");
        }
        assert!(duration("5200w").is_some(), "100 years is accepted");
        assert_eq!(
            duration("15000w"),
            None,
            "beyond 100 years would overflow when added to now"
        );
        assert!(
            super::super::now_nanos()
                .checked_add(duration("5200w").unwrap())
                .is_some()
        );
    }

    #[test]
    fn updates_are_atomic_and_survive_a_reopen() {
        let dir = std::env::temp_dir().join(format!("llog-control-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let control = Control::open(&dir).unwrap();
        control
            .update(|state| {
                state.namespaces.insert(
                    "acme/web/prod".into(),
                    NamespaceConfig {
                        created: 1,
                        legal_hold: true,
                        ..Default::default()
                    },
                );
                Ok::<_, io::Error>(())
            })
            .unwrap();
        // A failed change leaves memory and disk as they were.
        let failed: io::Result<()> = control.update(|state| {
            state.namespaces.clear();
            Err(io::Error::other("refused"))
        });
        assert!(failed.is_err());
        assert_eq!(control.read().namespaces.len(), 1);
        // A torn temporary file from a crash is ignored.
        fs::write(dir.join("control.json.tmp"), b"{\"format\":").unwrap();
        let reopened = Control::open(&dir).unwrap();
        assert!(reopened.read().namespaces["acme/web/prod"].legal_hold);
        assert!(!dir.join("control.json.tmp").exists());
        fs::write(dir.join("control.json"), b"not json").unwrap();
        assert!(
            Control::open(&dir).is_err(),
            "a damaged state is never replaced by an empty one"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legal_hold_details_are_omitted_while_unset_and_tolerated_when_unknown() {
        let plain = serde_json::to_value(NamespaceConfig {
            created: 1,
            ..Default::default()
        })
        .unwrap();
        for field in ["legal_hold_since", "legal_hold_by", "legal_hold_reason"] {
            assert!(plain.get(field).is_none(), "{field} is omitted: {plain}");
        }
        // A state written by this release with a hold set, read back; and a state with fields a later release might add.
        let held = NamespaceConfig {
            created: 1,
            legal_hold: true,
            legal_hold_since: Some(5),
            legal_hold_by: "root".into(),
            legal_hold_reason: "case 42".into(),
            ..Default::default()
        };
        let text = serde_json::to_string(&held).unwrap();
        assert_eq!(
            serde_json::from_str::<NamespaceConfig>(&text).unwrap(),
            held
        );
        let mut future: Value = serde_json::from_str(&text).unwrap();
        future["field_of_a_later_release"] = serde_json::json!({"x": 1});
        assert_eq!(
            serde_json::from_value::<NamespaceConfig>(future).unwrap(),
            held
        );
    }

    #[test]
    fn durations() {
        assert_eq!(duration("15m"), Some(900_000_000_000));
        assert_eq!(duration("7d"), Some(7 * 86_400_000_000_000));
        assert_eq!(duration("0d"), None);
        assert_eq!(duration("d"), None);
        assert_eq!(duration("-3h"), None);
        assert_eq!(duration("3x"), None);
    }
}
