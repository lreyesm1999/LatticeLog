//! The alert history: every alert raised and cleared, and every acknowledgement and silence, one checksummed JSON
//! line each in `ops/alerts.jsonl` (the same line format as `ops/runs.jsonl`). The server evaluates its alerts on
//! its own every 30 seconds (`admin::evaluate_alerts`), so the history does not depend on anyone opening the
//! console. The file keeps the newest [`KEEP`] entries; without a data directory (pilot mode) they stay in memory.

use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Entries kept; the file is rewritten with the newest ones once it holds twice as many.
pub const KEEP: usize = 5000;

pub struct AlertLog {
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

struct Inner {
    /// Alert id → its `raised` entry, for the alerts raised and not cleared yet.
    open: BTreeMap<String, Value>,
    /// The entries, when there is no file.
    memory: VecDeque<Value>,
    /// Lines in the file.
    lines: usize,
}

impl AlertLog {
    /// Reads the history under `data`, and from it which alerts are raised now, so a restart neither raises them
    /// again nor loses that they were raised.
    pub fn open(data: Option<&Path>) -> Self {
        let path = data.map(|data| data.join("ops").join("alerts.jsonl"));
        let entries = path.as_deref().map(read).unwrap_or_default();
        let mut open = BTreeMap::new();
        for entry in &entries {
            let id = entry["id"].as_str().unwrap_or_default().to_owned();
            match entry["event"].as_str() {
                Some("raised") => {
                    open.insert(id, entry.clone());
                }
                Some("cleared") => {
                    open.remove(&id);
                }
                _ => {}
            }
        }
        Self {
            path,
            inner: Mutex::new(Inner {
                open,
                memory: VecDeque::new(),
                lines: entries.len(),
            }),
        }
    }

    pub fn append(&self, entry: Value) -> io::Result<()> {
        let mut inner = self.inner.lock().expect("alert log");
        self.write(&mut inner, entry)
    }

    fn write(&self, inner: &mut Inner, entry: Value) -> io::Result<()> {
        let Some(path) = &self.path else {
            inner.memory.push_back(entry);
            while inner.memory.len() > KEEP {
                inner.memory.pop_front();
            }
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = entry.to_string();
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(file, "{:08x} {body}", crc32fast::hash(body.as_bytes()))?;
        inner.lines += 1;
        if inner.lines > 2 * KEEP {
            let entries = read(path);
            let keep = &entries[entries.len().saturating_sub(KEEP)..];
            let mut text = String::new();
            for entry in keep {
                let body = entry.to_string();
                text.push_str(&format!(
                    "{:08x} {body}\n",
                    crc32fast::hash(body.as_bytes())
                ));
            }
            let temporary = path.with_extension("jsonl.tmp");
            fs::write(&temporary, text)?;
            fs::rename(&temporary, path)?;
            inner.lines = keep.len();
        }
        Ok(())
    }

    /// Compares the alerts raised now (`current`, server-wide) with those raised before, and appends a `raised`
    /// entry for each new one and a `cleared` entry for each gone. Returns the ids of the cleared alerts.
    pub fn transitions(&self, current: &[Value], time: &str) -> io::Result<Vec<String>> {
        let mut inner = self.inner.lock().expect("alert log");
        let now: BTreeMap<String, &Value> = current
            .iter()
            .filter_map(|alert| Some((alert["id"].as_str()?.to_owned(), alert)))
            .collect();
        let cleared: Vec<String> = inner
            .open
            .keys()
            .filter(|id| !now.contains_key(*id))
            .cloned()
            .collect();
        for id in &cleared {
            let raised = inner.open.remove(id).unwrap_or(Value::Null);
            let entry = serde_json::json!({
                "time": time, "event": "cleared", "id": id, "kind": raised["kind"], "level": raised["level"],
                "target": raised["target"], "message": raised["message"],
            });
            self.write(&mut inner, entry)?;
        }
        for (id, alert) in now {
            if inner.open.contains_key(&id) {
                continue;
            }
            let entry = serde_json::json!({
                "time": time, "event": "raised", "id": id, "kind": alert["kind"], "level": alert["level"],
                "target": alert["target"], "message": alert["message"],
            });
            inner.open.insert(id, entry.clone());
            self.write(&mut inner, entry)?;
        }
        Ok(cleared)
    }

    /// The newest `limit` entries that `visible` accepts, newest first; with `before` (an entry's `time`), only
    /// older ones. The second value is the `time` to ask for the next page, when there is one.
    pub fn history(
        &self,
        before: Option<&str>,
        limit: usize,
        visible: impl Fn(&Value) -> bool,
    ) -> (Vec<Value>, Option<Value>) {
        let entries: Vec<Value> = match &self.path {
            Some(path) => {
                let _guard = self.inner.lock().expect("alert log");
                read(path)
            }
            None => self
                .inner
                .lock()
                .expect("alert log")
                .memory
                .iter()
                .cloned()
                .collect(),
        };
        // Times are written with a fixed width (`time_text`), so they compare as text.
        let mut page: Vec<Value> = entries
            .into_iter()
            .rev()
            .filter(|entry| {
                before.is_none_or(|before| entry["time"].as_str().is_some_and(|t| t < before))
            })
            .filter(|entry| visible(entry))
            .take(limit + 1)
            .collect();
        let more = page.len() > limit;
        page.truncate(limit);
        let next = more
            .then(|| page.last().map(|entry| entry["time"].clone()))
            .flatten();
        (page, next)
    }
}

/// The entries of the file, oldest first; lines whose checksum does not match (a torn last line) are skipped.
fn read(path: &Path) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (crc, body) = line.split_once(' ')?;
            (u32::from_str_radix(crc, 16).ok() == Some(crc32fast::hash(body.as_bytes())))
                .then(|| serde_json::from_str::<Value>(body).ok())
                .flatten()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn alert(id: &str) -> Value {
        let (kind, target) = id.split_once(':').unwrap();
        json!({"id": id, "kind": kind, "target": target, "level": "warning", "message": id})
    }

    #[test]
    fn raised_and_cleared_alerts_are_recorded_once_and_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!(
            "llog-alerts-{}-{}",
            std::process::id(),
            super::super::now_nanos()
        ));
        let log = AlertLog::open(Some(&dir));
        assert!(
            log.transitions(
                &[alert("disk_low:"), alert("quota_near:a/b")],
                "2026-01-01T00:00:01.000000000Z"
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            log.transitions(
                &[alert("disk_low:"), alert("quota_near:a/b")],
                "2026-01-01T00:00:02.000000000Z"
            )
            .unwrap()
            .is_empty()
        );
        // Reopened: the two are still raised, so nothing is raised again.
        let log = AlertLog::open(Some(&dir));
        let cleared = log
            .transitions(&[alert("quota_near:a/b")], "2026-01-01T00:00:03.000000000Z")
            .unwrap();
        assert_eq!(cleared, ["disk_low:"]);
        let (entries, next) = log.history(None, 10, |_| true);
        let events: Vec<_> = entries
            .iter()
            .map(|e| {
                format!(
                    "{} {}",
                    e["event"].as_str().unwrap(),
                    e["id"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            events,
            [
                "cleared disk_low:",
                "raised quota_near:a/b",
                "raised disk_low:"
            ]
        );
        assert!(next.is_none());
        let (page, next) = log.history(None, 1, |_| true);
        assert_eq!(page.len(), 1);
        let (rest, _) = log.history(next.as_ref().and_then(Value::as_str), 10, |e| {
            e["kind"] == "disk_low"
        });
        assert_eq!(rest.len(), 1, "{rest:?}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
