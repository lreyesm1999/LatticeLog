//! Retention by record class (severity, service, event type, attributes) and legal holds on records.
//!
//! A policy without rules, applied to a namespace without record holds, keeps the whole-segment behaviour of
//! `store::plan_retention`. With rules or holds, every record's fate is decided on its own: a sealed segment whose
//! records are all expired is removed, and one holding both expired and live records is rewritten without the expired
//! ones (`store::stage_rewrite`). A rewrite keeps the sequence number of every record it keeps, so event references
//! stay valid, and it reads every kept record back before the original is retired. A segment is never removed whole
//! while it holds a record that must be kept.
//!
//! To avoid reading old segments again on every run, `RETENTION-STATE.json` in the store remembers, per segment, the
//! earliest time one of its records can expire under the current policy and holds; a change of either starts over.
use super::{
    ApiError, ApiResult, Namespace, Server, backups,
    control::{self, RecordHold, Retention},
    query::Predicate,
    store::{self, Segment},
    time_text, wire,
};
use axum::http::StatusCode;
use flate2::Compression;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::Path,
    sync::Arc,
};

/// At most this many rules in a policy and holds on a namespace.
pub const MAX_RULES: usize = 64;
const STATE_FILE: &str = "RETENTION-STATE.json";

struct Rule<'a> {
    predicate: Predicate<'a>,
    /// Nanoseconds; `None` keeps matching records whatever their age.
    age: Option<i64>,
    keep: bool,
    label: String,
}

/// A compiled policy and the namespace's record holds.
pub struct Classes<'a> {
    holds: Vec<Predicate<'a>>,
    rules: Vec<Rule<'a>>,
    default_age: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    /// Matches a legal hold.
    Held,
    /// Matches a rule with `keep`.
    Kept,
    /// Older than its class allows; the class is a rule index, or `rules.len()` for the policy's `max_age`.
    Expired(usize),
    /// Stays; expires at the given time, or never by age.
    Lives(Option<i64>),
}

impl Fate {
    pub fn protected(self) -> bool {
        matches!(self, Self::Held | Self::Kept)
    }
}

fn age(text: &str, what: &str) -> Result<i64, String> {
    control::duration(text)
        .map(|nanos| nanos.max(1))
        .ok_or_else(|| format!("{what} must be a duration such as 7d, 12h or 2w"))
}

impl<'a> Classes<'a> {
    pub fn compile(policy: Option<&'a Retention>, holds: &'a [RecordHold]) -> Result<Self, String> {
        if holds.len() > MAX_RULES {
            return Err(format!("at most {MAX_RULES} record holds"));
        }
        let holds = holds
            .iter()
            .map(|hold| {
                Predicate::parse(&hold.filter).map_err(|error| format!("hold {}: {error}", hold.id))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut rules = Vec::new();
        let mut default_age = None;
        if let Some(policy) = policy {
            if policy.rules.len() > MAX_RULES {
                return Err(format!("at most {MAX_RULES} retention rules"));
            }
            for (i, rule) in policy.rules.iter().enumerate() {
                if rule.filter.trim().is_empty() {
                    return Err(format!("rule {}: where is required", i + 1));
                }
                if rule.keep && rule.max_age.is_some() {
                    return Err(format!(
                        "rule {}: keep and max_age exclude each other",
                        i + 1
                    ));
                }
                if rule.name.chars().count() > 64 {
                    return Err(format!("rule {}: name is limited to 64 characters", i + 1));
                }
                rules.push(Rule {
                    predicate: Predicate::parse(&rule.filter)
                        .map_err(|error| format!("rule {}: {error}", i + 1))?,
                    age: rule
                        .max_age
                        .as_deref()
                        .map(|text| age(text, &format!("rule {}: max_age", i + 1)))
                        .transpose()?,
                    keep: rule.keep,
                    label: if rule.name.is_empty() {
                        format!("rule {}", i + 1)
                    } else {
                        rule.name.clone()
                    },
                });
            }
            default_age = policy
                .max_age
                .as_deref()
                .map(|text| age(text, "max_age"))
                .transpose()?;
        }
        Ok(Self {
            holds,
            rules,
            default_age,
        })
    }

    pub fn label(&self, class: usize) -> &str {
        self.rules.get(class).map_or("max_age", |rule| &rule.label)
    }

    /// The shortest age any class allows: records younger than that never expire.
    fn shortest_age(&self) -> Option<i64> {
        self.rules
            .iter()
            .filter(|rule| !rule.keep)
            .filter_map(|rule| rule.age)
            .chain(self.default_age)
            .min()
    }

    pub fn held(
        &self,
        block: &wire::Block<'_>,
        row: &wire::Row<'_>,
        segment: &Segment,
    ) -> io::Result<bool> {
        for hold in &self.holds {
            if hold.matches(block, row, &segment.schemas, &segment.contexts)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn fate(
        &self,
        block: &wire::Block<'_>,
        row: &wire::Row<'_>,
        segment: &Segment,
        now: i64,
    ) -> io::Result<Fate> {
        if self.held(block, row, segment)? {
            return Ok(Fate::Held);
        }
        let mut class = (self.rules.len(), self.default_age);
        for (i, rule) in self.rules.iter().enumerate() {
            if rule
                .predicate
                .matches(block, row, &segment.schemas, &segment.contexts)?
            {
                if rule.keep {
                    return Ok(Fate::Kept);
                }
                class = (i, rule.age);
                break;
            }
        }
        Ok(match class.1 {
            Some(age) if row.timestamp < now.saturating_sub(age) => Fate::Expired(class.0),
            Some(age) => Fate::Lives(Some(row.timestamp.saturating_add(age))),
            None => Fate::Lives(None),
        })
    }
}

/// What a segment holds under the policy.
#[derive(Default)]
struct Judged {
    total: u64,
    protected: u64,
    expired: u64,
    by_class: BTreeMap<usize, u64>,
    /// Earliest time a live, unprotected record expires.
    next: Option<i64>,
}

fn judge(classes: &Classes<'_>, segment: &Segment, now: i64) -> io::Result<Judged> {
    let mut judged = Judged::default();
    store::visit_blocks(segment, |block| {
        for row in &block.rows {
            judged.total += 1;
            match classes.fate(block, row, segment, now)? {
                Fate::Held | Fate::Kept => judged.protected += 1,
                Fate::Expired(class) => {
                    judged.expired += 1;
                    *judged.by_class.entry(class).or_default() += 1;
                }
                Fate::Lives(Some(at)) => {
                    judged.next = Some(judged.next.map_or(at, |next| next.min(at)))
                }
                Fate::Lives(None) => {}
            }
        }
        Ok(())
    })?;
    Ok(judged)
}

/// What a run does to one segment.
enum Action {
    /// Every record goes.
    Remove { reason: String, records: u64 },
    /// Expired records go (`unprotected`: every record that is not held or kept, for `max_mb`).
    Rewrite {
        unprotected: bool,
        records: u64,
        kept: u64,
        reason: String,
    },
}

struct Planned<'s> {
    segment: &'s Arc<Segment>,
    bytes: u64,
    action: Action,
    by_class: BTreeMap<usize, u64>,
}

fn policy_hash(policy: &Retention, holds: &[RecordHold]) -> String {
    let filters: Vec<&str> = holds.iter().map(|hold| hold.filter.as_str()).collect();
    let digest = Sha256::digest(serde_json::to_vec(&json!([policy, filters])).unwrap_or_default());
    super::hex(&digest)
}

fn load_state(dir: &Path, hash: &str) -> HashMap<u64, i64> {
    let Ok(bytes) = fs::read(dir.join(STATE_FILE)) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return HashMap::new();
    };
    if value["policy"].as_str() != Some(hash) {
        return HashMap::new();
    }
    value["next"]
        .as_object()
        .map(|next| {
            next.iter()
                .filter_map(|(id, at)| Some((id.parse().ok()?, at.as_str()?.parse().ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

fn save_state(dir: &Path, hash: &str, next: &BTreeMap<u64, i64>) -> io::Result<()> {
    let next: serde_json::Map<String, Value> = next
        .iter()
        .map(|(id, at)| (id.to_string(), json!(at.to_string())))
        .collect();
    let staging = dir.join(format!("{STATE_FILE}.tmp"));
    fs::write(
        &staging,
        serde_json::to_vec(&json!({"policy": hash, "next": next}))?,
    )?;
    fs::rename(staging, dir.join(STATE_FILE))
}

fn reasons(classes: &Classes<'_>, by_class: &BTreeMap<usize, u64>) -> String {
    by_class
        .keys()
        .map(|class| classes.label(*class).to_owned())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Applies a policy record by record (see the module documentation). The caller holds the namespace's admin lock.
pub fn apply(
    server: &Server,
    ns: &str,
    namespace: &Namespace,
    policy: &Retention,
    holds: &[RecordHold],
    dry_run: bool,
    now: i64,
) -> ApiResult<Value> {
    let classes = Classes::compile(Some(policy), holds).map_err(ApiError::invalid)?;
    let max_bytes = policy
        .max_mb
        .map(|n| n.clamp(1, i32::MAX as u64) * 1024 * 1024);
    let dir = server.store_path(ns);
    let hash = policy_hash(policy, holds);
    let cached = load_state(&dir, &hash);
    let snapshot = namespace.snapshot();
    let mut total_bytes = 0u64;
    let mut sizes = HashMap::new();
    for segment in &snapshot.segments {
        let bytes = match &segment.remote {
            Some(remote) => remote.bytes,
            None => fs::metadata(&segment.path)
                .map_err(ApiError::storage)?
                .len(),
        };
        total_bytes += bytes;
        sizes.insert(segment.id, bytes);
    }
    let shortest = classes.shortest_age();
    let mut next_state = BTreeMap::new();
    let mut judged: HashMap<u64, Judged> = HashMap::new();
    let mut plan: Vec<Planned<'_>> = Vec::new();
    let (mut evaluated, mut skipped) = (0u64, 0u64);
    for segment in snapshot.segments.iter().filter(|segment| segment.sealed) {
        let bytes = sizes[&segment.id];
        if let Some(&next) = cached.get(&segment.id)
            && next > now
        {
            next_state.insert(segment.id, next);
            skipped += 1;
            continue;
        }
        let oldest = segment
            .blocks
            .iter()
            .filter(|b| b.kind == 3)
            .map(|b| b.min)
            .min();
        let Some(oldest) = oldest else { continue };
        match shortest {
            None => continue,
            Some(age) if oldest.saturating_add(age) > now => {
                next_state.insert(segment.id, oldest.saturating_add(age));
                skipped += 1;
                continue;
            }
            Some(_) => {}
        }
        let result = judge(&classes, segment, now)
            .map_err(|error| ApiError::new(StatusCode::CONFLICT, "retention_refused", error))?;
        evaluated += 1;
        if result.expired == 0 {
            next_state.insert(segment.id, result.next.unwrap_or(i64::MAX));
        } else if result.expired == result.total {
            plan.push(Planned {
                segment,
                bytes,
                action: Action::Remove {
                    reason: reasons(&classes, &result.by_class),
                    records: result.total,
                },
                by_class: result.by_class.clone(),
            });
        } else {
            plan.push(Planned {
                segment,
                bytes,
                action: Action::Rewrite {
                    unprotected: false,
                    records: result.expired,
                    kept: result.total - result.expired,
                    reason: reasons(&classes, &result.by_class),
                },
                by_class: result.by_class.clone(),
            });
        }
        judged.insert(segment.id, result);
    }
    // Size cap: oldest first, every record that is not protected goes, until the estimate fits.
    if let Some(cap) = max_bytes {
        let mut remaining = total_bytes;
        for planned in &plan {
            remaining -= match planned.action {
                Action::Remove { .. } => planned.bytes,
                Action::Rewrite { records, kept, .. } => {
                    planned.bytes * records / (records + kept).max(1)
                }
            };
        }
        let reason = format!("max_bytes {cap}");
        for segment in snapshot.segments.iter().filter(|segment| segment.sealed) {
            if remaining <= cap {
                break;
            }
            let bytes = sizes[&segment.id];
            let position = plan
                .iter()
                .position(|planned| planned.segment.id == segment.id);
            if position.is_some_and(|at| matches!(plan[at].action, Action::Remove { .. })) {
                continue;
            }
            let result = match judged.entry(segment.id) {
                std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    evaluated += 1;
                    slot.insert(judge(&classes, segment, now).map_err(|error| {
                        ApiError::new(StatusCode::CONFLICT, "retention_refused", error)
                    })?)
                }
            };
            let result = &*result;
            if result.protected == result.total {
                continue;
            }
            let before = position.map_or(0, |at| match plan[at].action {
                Action::Rewrite { records, kept, .. } => bytes * records / (records + kept).max(1),
                Action::Remove { .. } => bytes,
            });
            let action = if result.protected == 0 {
                Action::Remove {
                    reason: reason.clone(),
                    records: result.total,
                }
            } else {
                Action::Rewrite {
                    unprotected: true,
                    records: result.total - result.protected,
                    kept: result.protected,
                    reason: reason.clone(),
                }
            };
            let after = match action {
                Action::Remove { .. } => bytes,
                Action::Rewrite { records, kept, .. } => bytes * records / (records + kept).max(1),
            };
            remaining = remaining.saturating_sub(after.saturating_sub(before));
            next_state.remove(&segment.id);
            let entry = Planned {
                segment,
                bytes,
                action,
                by_class: result.by_class.clone(),
            };
            match position {
                Some(at) => plan[at] = entry,
                None => plan.push(entry),
            }
        }
    }
    let protected: u64 = judged.values().map(|result| result.protected).sum();
    let mut by_rule: BTreeMap<String, u64> = BTreeMap::new();
    for planned in &plan {
        if let Action::Rewrite {
            unprotected: true,
            records,
            ..
        }
        | Action::Remove { records, .. } = planned.action
            && planned.by_class.values().sum::<u64>() < records
        {
            *by_rule.entry("max_mb".into()).or_default() +=
                records - planned.by_class.values().sum::<u64>();
        }
        for (class, count) in &planned.by_class {
            *by_rule.entry(classes.label(*class).to_owned()).or_default() += count;
        }
    }
    let mut archived = None;
    if policy.archive && !dry_run && !plan.is_empty() {
        let archive = server.archive_dir.clone().ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "archive_not_configured",
                "start the server with an archive directory",
            )
        })?;
        let segments: Vec<_> = plan.iter().map(|planned| planned.segment.clone()).collect();
        archived = Some(
            backups::archive_segments(
                &archive,
                ns,
                &dir,
                &segments,
                server.keys.as_deref(),
                server.remote.as_deref(),
            )
            .map_err(ApiError::storage)?,
        );
    }
    let mut deleted = Vec::new();
    let mut rewritten = Vec::new();
    let mut removed_records = 0u64;
    let mut removed_bytes = 0u64;
    let mut whole = Vec::new();
    for planned in &plan {
        // Segments not archived are left for the next run (archive before deletion).
        if archived
            .as_ref()
            .is_some_and(|ids| !ids.contains(&planned.segment.id))
        {
            continue;
        }
        let blocks = planned.segment.blocks.iter().filter(|b| b.kind == 3);
        let detail = json!({
            "segment_id": planned.segment.id.to_string(),
            "first_seq": blocks.clone().next().map_or(0, |b| b.first).to_string(),
            "last_seq": blocks.clone().next_back().map_or(0, |b| b.last).to_string(),
            "max_time": time_text(blocks.map(|b| b.max).max().unwrap_or(i64::MIN)),
            "bytes": planned.bytes,
        });
        match &planned.action {
            Action::Remove { reason, records } => {
                let mut detail = detail;
                detail["reason"] = json!(reason);
                detail["records"] = json!(records);
                removed_records += records;
                removed_bytes += planned.bytes;
                whole.push((planned.segment, detail.clone()));
                deleted.push(detail);
            }
            Action::Rewrite {
                unprotected,
                records,
                kept,
                reason,
            } => {
                let mut detail = detail;
                detail["reason"] = json!(reason);
                detail["records_removed"] = json!(records);
                detail["records_kept"] = json!(kept);
                if !dry_run {
                    let unprotected = *unprotected;
                    let leave_out =
                        |block: &wire::Block<'_>, row: &wire::Row<'_>, source: &Segment| {
                            let fate = classes.fate(block, row, source, now)?;
                            Ok(if unprotected {
                                !fate.protected()
                            } else {
                                matches!(fate, Fate::Expired(_))
                            })
                        };
                    let outcome = super::ops::rewrite(
                        namespace,
                        vec![planned.segment.clone()],
                        Some(&leave_out),
                        Compression::default(),
                        "retention_refused",
                    )?;
                    let input = outcome["input_bytes"].as_u64().unwrap_or(planned.bytes);
                    let output = outcome["output_bytes"].as_u64().unwrap_or(input);
                    removed_bytes += input.saturating_sub(output);
                    detail["output_segment_id"] = outcome["output"].clone();
                    // What the rewrite kept expires no sooner than the earliest live record judged here; records kept
                    // for max_mb are all protected.
                    if let Some(output) = outcome["output"].as_str().and_then(|id| id.parse().ok())
                    {
                        let next = if unprotected {
                            i64::MAX
                        } else {
                            judged
                                .get(&planned.segment.id)
                                .and_then(|result| result.next)
                                .unwrap_or(i64::MAX)
                        };
                        next_state.insert(output, next);
                    }
                    detail["bytes_after"] = json!(output);
                    let kept_now = outcome["records"].as_u64().unwrap_or(*kept);
                    removed_records += (records + kept).saturating_sub(kept_now);
                    detail["records_kept"] = json!(kept_now);
                } else {
                    removed_records += records;
                    removed_bytes += planned.bytes * records / (records + kept).max(1);
                }
                rewritten.push(detail);
            }
        }
    }
    if !dry_run {
        let mut writer = namespace.writer.lock().expect("writer lock");
        writer.delete_segments(&whole).map_err(ApiError::storage)?;
        for detail in deleted
            .iter()
            .map(|d| ("segment_removed", d))
            .chain(rewritten.iter().map(|d| ("segment_rewritten", d)))
        {
            let mut entry = detail.1.clone();
            entry["op"] = json!(detail.0);
            writer.note_retention(entry).map_err(ApiError::storage)?;
        }
        drop(writer);
        let live: std::collections::HashSet<u64> = namespace
            .snapshot()
            .segments
            .iter()
            .map(|segment| segment.id)
            .collect();
        next_state.retain(|id, _| live.contains(id));
        save_state(&dir, &hash, &next_state).map_err(ApiError::storage)?;
    }
    Ok(json!({
        "dry_run": dry_run, "record_level": true,
        "segments": deleted.len() + rewritten.len(), "records": removed_records, "bytes": removed_bytes,
        "deleted": deleted, "rewritten": rewritten, "by_rule": by_rule, "protected_records": protected,
        "segments_evaluated": evaluated, "segments_skipped": skipped,
        "archived": archived.map(|ids| ids.len()),
    }))
}

/// How many records `filter` matches that a hold protects (erasure refuses to remove them).
pub fn held_matches(
    holds: &[RecordHold],
    filter: &Predicate<'_>,
    segments: &[Arc<Segment>],
) -> io::Result<u64> {
    if holds.is_empty() {
        return Ok(0);
    }
    let classes = Classes::compile(None, holds).map_err(io::Error::other)?;
    let mut held = 0;
    for segment in segments {
        store::visit_blocks(segment, |block| {
            for row in &block.rows {
                if filter.matches(block, row, &segment.schemas, &segment.contexts)?
                    && classes.held(block, row, segment)?
                {
                    held += 1;
                }
            }
            Ok(())
        })?;
    }
    Ok(held)
}
