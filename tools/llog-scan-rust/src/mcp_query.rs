use crate::catalog::Source;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use llog_scan::server::local::{Error, LocalStore, Selection};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    thread,
};

const MAX_CURSOR: usize = 512 * 1024;
const MAX_SELECTED_SOURCES: usize = 64;
const MAX_PAGE_BUFFER: usize = 8 * 1024 * 1024;
static SOURCE_WORKERS: AtomicUsize = AtomicUsize::new(0);

pub fn map_sources<T: Sync, R: Send>(items: &[T], read: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let desired = items
        .len()
        .saturating_sub(1)
        .min(thread::available_parallelism().map_or(0, |cpus| cpus.get() - 1))
        .min(4);
    let mut used = SOURCE_WORKERS.load(Relaxed);
    let count = loop {
        let count = desired.min(4 - used);
        if count == 0 {
            break 0;
        }
        match SOURCE_WORKERS.compare_exchange_weak(used, used + count, Relaxed, Relaxed) {
            Ok(_) => break count,
            Err(actual) => used = actual,
        }
    };
    if count == 0 {
        return items.iter().map(read).collect();
    }
    struct Slots(usize);
    impl Drop for Slots {
        fn drop(&mut self) {
            SOURCE_WORKERS.fetch_sub(self.0, Relaxed);
        }
    }
    let _slots = Slots(count);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut values = Vec::new();
        loop {
            let index = next.fetch_add(1, Relaxed);
            let Some(item) = items.get(index) else { break };
            values.push((index, read(item)));
        }
        values
    };
    let mut results = thread::scope(|scope| {
        let jobs: Vec<_> = (0..count).map(|_| scope.spawn(work)).collect();
        let mut results = work();
        for job in jobs {
            results.extend(job.join().expect("source reader"));
        }
        results
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, value)| value).collect()
}

#[derive(Serialize, Deserialize)]
struct Position {
    version: u8,
    key: String,
    reference: i64,
    sources: BTreeMap<String, String>,
}

struct SourcePage<'a> {
    source: &'a Source,
    store: LocalStore,
    start: String,
    events: Vec<Value>,
    consumed: usize,
    next: Option<String>,
}

pub fn search(
    selected: &[&Source],
    selection: Selection,
    encoded: Option<&str>,
    limit: usize,
) -> Result<Value, Error> {
    if selected.len() > MAX_SELECTED_SOURCES {
        return Err(Error::usage("select at most 64 sources for each search"));
    }
    let sources: Vec<_> = selected.iter().map(|source| &source.name).collect();
    let binding = json!([
        sources,
        selection.filter,
        selection.since,
        selection.until,
        selection.descending
    ]);
    let key = hex_digest(&Sha256::digest(binding.to_string()), false);
    let previous = encoded
        .map(|encoded| {
            if encoded.len() > MAX_CURSOR {
                return Err(Error::usage("invalid search cursor"));
            }
            let bytes = URL_SAFE_NO_PAD
                .decode(encoded)
                .map_err(|_| Error::usage("invalid search cursor"))?;
            let decoded: Position = serde_json::from_slice(&bytes)
                .map_err(|_| Error::usage("invalid search cursor"))?;
            if decoded.version != 1 || decoded.key != key {
                return Err(Error::usage(
                    "cursor belongs to a different query or source selection",
                ));
            }
            Ok(decoded)
        })
        .transpose()?;
    let reference = previous.as_ref().map_or_else(
        || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos() as i64)
        },
        |cursor| cursor.reference,
    );
    let buffer_bytes = AtomicUsize::new(0);
    let loaded = map_sources(selected, |source| {
        let start = previous
            .as_ref()
            .and_then(|cursor| cursor.sources.get(&source.name));
        if previous.is_some() && start.is_none() {
            return Ok((None, None));
        }
        if !source.has_store() {
            return Ok((None, Some(format!("{}: nothing indexed yet", source.name))));
        }
        let store = match LocalStore::open(&source.store) {
            Ok(store) => store,
            Err(error) => return Ok((None, Some(format!("{}: {error}", source.name)))),
        };
        let start = match start {
            Some(start) => start.clone(),
            None => store.start_cursor(selection.clone(), reference)?,
        };
        let mut document = store.query(selection.clone(), Some(&start), limit, false, true)?;
        let reason = (document["coverage"]["partial_results"] == true).then(|| {
            format!(
                "{}: {}",
                source.name,
                document["coverage"]["partial_reason"]
                    .as_str()
                    .unwrap_or("partial result")
            )
        });
        let next = document["coverage"]["next_cursor"]
            .as_str()
            .map(str::to_owned);
        let bytes = document.to_string().len();
        if buffer_bytes.fetch_add(bytes, Relaxed).saturating_add(bytes) > MAX_PAGE_BUFFER {
            return Err(Error::usage(
                "reduce the search limit or select fewer sources",
            ));
        }
        Ok((
            Some(SourcePage {
                source,
                store,
                start,
                events: std::mem::take(document["events"].as_array_mut().expect("query events")),
                consumed: 0,
                next,
            }),
            reason,
        ))
    });
    let mut pages = Vec::new();
    let mut reasons = Vec::new();
    for result in loaded {
        let (page, reason) = result?;
        pages.extend(page);
        reasons.extend(reason);
    }
    let mut events = Vec::new();
    while events.len() < limit {
        let best = pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.consumed < page.events.len())
            .min_by(|(_, a), (_, b)| {
                let ordering = value_text(&a.events[a.consumed]["time"])
                    .cmp(value_text(&b.events[b.consumed]["time"]));
                let ordering = if selection.descending {
                    ordering.reverse()
                } else {
                    ordering
                };
                ordering.then_with(|| a.source.name.cmp(&b.source.name))
            })
            .map(|(index, _)| index);
        let Some(index) = best else { break };
        let page = &mut pages[index];
        let mut event = page.events[page.consumed].clone();
        event["source"] = json!(page.source.name);
        events.push(event);
        page.consumed += 1;
    }
    let mut positions = BTreeMap::new();
    for page in pages {
        let next = if page.consumed < page.events.len() {
            if page.consumed == 0 {
                Some(page.start)
            } else {
                let seq = page.events[page.consumed - 1]["ref"]
                    .as_str()
                    .and_then(|reference| reference.rsplit('/').next())
                    .and_then(|sequence| sequence.parse().ok())
                    .ok_or_else(|| Error::usage("missing event sequence"))?;
                Some(page.store.cursor_after(&page.start, seq)?)
            }
        } else {
            page.next
        };
        if let Some(next) = next {
            positions.insert(page.source.name.clone(), next);
        }
    }
    let mut coverage = json!({"returned": events.len(), "returned_events": events.len(),
        "truncated": !positions.is_empty(), "partial_results": !reasons.is_empty()});
    if !positions.is_empty() {
        let position = Position {
            version: 1,
            key,
            reference,
            sources: positions,
        };
        let cursor =
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&position).expect("serializable cursor"));
        if cursor.len() > MAX_CURSOR {
            return Err(Error::usage("select fewer sources or use a shorter filter"));
        }
        coverage["next_cursor"] = json!(cursor);
    }
    if !reasons.is_empty() {
        coverage["partial_reason"] = json!(reasons.join(", "));
    }
    Ok(
        json!({"format":"latticelog.query.v1", "filter": selection.filter, "sources": sources, "coverage": coverage,
        "events": events, "ordering": "merged by event time across sources, within each source by sequence",
        "trust": {"redaction_applied": true, "untrusted_fields": ["events[].body", "events[].message",
            "events[].attributes", "events[].exception", "events[].event", "events[].service", "events[].context",
            "events[].operation_id", "events[].parent_operation_id", "events[].correlation_id"]}}),
    )
}

pub fn merge(mut documents: Vec<(&str, Value)>, top: usize) -> Value {
    for (source, document) in &mut documents {
        document["source"] = json!(source);
        if let Some(event) = document["event"].as_object_mut() {
            event.insert("source".into(), json!(source));
        }
        for name in ["timeline", "events", "groups", "relations"] {
            if let Some(items) = document[name].as_array_mut() {
                for item in items.iter_mut().filter_map(Value::as_object_mut) {
                    item.entry("source").or_insert_with(|| json!(source));
                }
            }
        }
    }
    if documents.len() == 1 {
        return documents.pop().unwrap().1;
    }
    if documents.is_empty() {
        return json!({"format": "latticelog.evidence.v1", "sources": [], "coverage": {
            "matched_events": 0, "returned_events": 0, "omitted_events": 0,
            "truncated": false, "partial_results": false, "exhaustive": "yes" }});
    }
    let mut merged = documents[0].1.clone();
    let object = merged.as_object_mut().expect("evidence document");
    object.remove("source");
    object.remove("store_id");
    object.insert(
        "sources".into(),
        json!(
            documents
                .iter()
                .map(|(name, doc)| { json!({"name": name, "store_id": doc["store_id"]}) })
                .collect::<Vec<_>>()
        ),
    );
    let count = |key: &str| {
        documents
            .iter()
            .filter_map(|(_, doc)| doc["coverage"][key].as_u64())
            .sum::<u64>()
    };
    let flag = |key: &str| {
        documents
            .iter()
            .any(|(_, doc)| doc["coverage"][key] == true)
    };
    let unknown = documents
        .iter()
        .any(|(_, doc)| doc["coverage"]["matched_events"].is_string());
    let partial = flag("partial_results");
    let truncated = flag("truncated");
    let mut coverage = json!({"matched_events": count("matched_events"), "returned_events": count("returned_events"),
        "truncated": truncated, "partial_results": partial, "exhaustive": if partial || truncated { "no" } else { "yes" }});
    if unknown {
        coverage["matched_events"] = json!(if partial {
            "unknown (partial scan)"
        } else {
            "more than the candidate limit"
        });
    } else {
        coverage["omitted_events"] = json!(count("omitted_events"));
    }
    for field in [
        "budget_bytes",
        "timeline_bytes",
        "approx_tokens_chars_div_4",
        "candidate_events",
    ] {
        if documents
            .iter()
            .any(|(_, doc)| doc["coverage"][field].is_number())
        {
            coverage[field] = json!(count(field));
        }
    }
    if documents
        .iter()
        .any(|(_, doc)| doc["coverage"]["candidate_window_truncated"].is_boolean())
    {
        coverage["candidate_window_truncated"] = json!(flag("candidate_window_truncated"));
    }
    let reasons: Vec<_> = documents
        .iter()
        .filter_map(|(source, doc)| {
            doc["coverage"]["partial_reason"]
                .as_str()
                .map(|reason| format!("{source}: {reason}"))
        })
        .collect();
    if !reasons.is_empty() {
        coverage["partial_reason"] = json!(reasons.join(", "));
    }
    merged["coverage"] = coverage;
    if documents.iter().any(|(_, doc)| doc["summary"].is_object()) {
        let mut total = Map::new();
        for counts in documents
            .iter()
            .filter_map(|(_, doc)| doc["summary"].as_object())
        {
            append_counts(&mut total, counts);
        }
        if let (Some(first), Some(last)) = (
            total.get("first_time").and_then(timestamp),
            total.get("last_time").and_then(timestamp),
        ) {
            total.insert(
                "duration_ms".into(),
                json!((i128::from(last) - i128::from(first)) as f64 / 1_000_000.0),
            );
        }
        merged["summary"] = json!(total);
    }
    for field in ["timeline", "events", "groups", "relations"] {
        if documents.iter().any(|(_, doc)| doc[field].is_array()) {
            let mut rows: Vec<_> = documents
                .iter()
                .filter_map(|(_, doc)| doc[field].as_array())
                .flatten()
                .cloned()
                .collect();
            if field == "timeline" {
                rows.sort_by(|a, b| {
                    (value_text(&a["t"]), value_text(&a["source"]))
                        .cmp(&(value_text(&b["t"]), value_text(&b["source"])))
                });
                if let Some(start) = rows.first().and_then(|value| timestamp(&value["t"])) {
                    for row in &mut rows {
                        if let Some(time) = timestamp(&row["t"]) {
                            row["dt_us"] = json!(time.saturating_sub(start) / 1000);
                        }
                    }
                }
            } else if field == "groups" {
                rows.sort_by(|a, b| {
                    b["count"]
                        .as_u64()
                        .cmp(&a["count"].as_u64())
                        // Equal counts: the group seen last first, as within one source.
                        .then_with(|| timestamp(&b["last_time"]).cmp(&timestamp(&a["last_time"])))
                        .then_with(|| value_text(&a["source"]).cmp(value_text(&b["source"])))
                });
                rows.truncate(top);
            }
            merged[field] = json!(rows);
        }
    }
    merged
}

fn append_counts(total: &mut Map<String, Value>, values: &Map<String, Value>) {
    for (key, value) in values {
        let cell = total.entry(key.clone()).or_insert(Value::Null);
        match value {
            Value::Object(group) => {
                if !cell.is_object() {
                    *cell = json!({});
                }
                append_counts(cell.as_object_mut().unwrap(), group);
            }
            Value::Bool(value) => *cell = json!(cell.as_bool().unwrap_or(true) && *value),
            Value::Number(value) if value.is_u64() => {
                *cell = json!(
                    cell.as_u64()
                        .unwrap_or(0)
                        .saturating_add(value.as_u64().unwrap())
                );
            }
            Value::String(text) if key == "first_time" => {
                if cell
                    .as_str()
                    .is_none_or(|previous| text.as_str() < previous)
                {
                    *cell = value.clone();
                }
            }
            Value::String(text) if key == "last_time" => {
                if cell
                    .as_str()
                    .is_none_or(|previous| text.as_str() > previous)
                {
                    *cell = value.clone();
                }
            }
            _ if cell.is_null() => *cell = value.clone(),
            _ => {}
        }
    }
}

fn value_text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn timestamp(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()?
        .timestamp_nanos_opt()
}

/// A digest as hex text (sha2 0.11 digests no longer implement `LowerHex`/`UpperHex`).
pub fn hex_digest(bytes: &[u8], upper: bool) -> String {
    bytes
        .iter()
        .map(|b| {
            if upper {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect()
}

/// The prefix of a full event reference (`llog://<store>/e/`) and its sequence.
fn split_reference(reference: &str) -> Option<(&str, &str)> {
    let (_, sequence) = reference.strip_prefix("llog://")?.split_once("/e/")?;
    Some((&reference[..reference.len() - sequence.len()], sequence))
}

/// Rows of a compact reply (`compact: true`): when every reference in the rows (and the `anchor`) shares one prefix, the prefix moves
/// to `ref_prefix` and each reference keeps only its sequence; when every row has the same source, it moves to the
/// document. `evidence_ref` and `dt_us`, copies of `ref` and `t`, are dropped. Idempotent.
pub fn compact_rows(document: &mut Value) {
    const LISTS: [&str; 4] = ["timeline", "events", "groups", "relations"];
    const REFERENCES: [&str; 3] = ["ref", "first_ref", "last_ref"];
    let mut prefixes = BTreeSet::new();
    let mut sources = BTreeSet::new();
    if let Some((prefix, _)) = document["anchor"].as_str().and_then(split_reference) {
        prefixes.insert(prefix.to_owned());
    }
    for list in LISTS {
        for row in document
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let listed = row["evidence_refs"].as_array().into_iter().flatten();
            for reference in REFERENCES.iter().map(|key| &row[*key]).chain(listed) {
                if let Some((prefix, _)) = reference.as_str().and_then(split_reference) {
                    prefixes.insert(prefix.to_owned());
                }
            }
            sources.insert(row["source"].as_str().map(str::to_owned));
        }
    }
    let prefix = if prefixes.len() == 1 {
        prefixes.pop_first()
    } else {
        None
    };
    let source = match sources.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(source)] => Some(source.clone()),
        _ => None,
    };
    let shorten = |value: &mut Value| {
        if let (Some(prefix), Some(text)) = (&prefix, value.as_str())
            && let Some(sequence) = text.strip_prefix(prefix.as_str())
        {
            *value = json!(sequence);
        }
    };
    for list in LISTS {
        for row in document
            .get_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(object) = row.as_object_mut() else {
                continue;
            };
            object.remove("evidence_ref");
            object.remove("dt_us");
            if source.is_some() {
                object.remove("source");
            }
            for key in REFERENCES {
                if let Some(value) = object.get_mut(key) {
                    shorten(value);
                }
            }
            if let Some(references) = object
                .get_mut("evidence_refs")
                .and_then(Value::as_array_mut)
            {
                references.iter_mut().for_each(shorten);
            }
        }
    }
    if let Some(anchor) = document.get_mut("anchor") {
        shorten(anchor);
    }
    if let Some(prefix) = prefix {
        document["ref_prefix"] = json!(prefix);
    }
    if let Some(source) = source
        && document["source"].is_null()
    {
        document["source"] = json!(source);
    }
}

/// Metadata of a compact reply: the untrusted paths that this document has, without the coverage fields that repeat
/// another (`approx_tokens_chars_div_4`, `budget_bytes`, `requested_budget_bytes`) or say what the protocol says
/// (`token_estimator`, `budget_scope`, a null `budget_tokens`). Marks the document `compact: 1`. Idempotent.
pub fn compact_metadata(document: &mut Value) {
    if let Some(coverage) = document.get_mut("coverage").and_then(Value::as_object_mut) {
        for key in [
            "approx_tokens_chars_div_4",
            "budget_bytes",
            "requested_budget_bytes",
            "token_estimator",
            "budget_scope",
        ] {
            coverage.remove(key);
        }
        if coverage.get("budget_tokens").is_some_and(Value::is_null) {
            coverage.remove("budget_tokens");
        }
    }
    let kept: Option<Vec<Value>> = document["trust"]["untrusted_fields"]
        .as_array()
        .map(|paths| {
            paths
                .iter()
                .filter(|path| path.as_str().is_some_and(|path| has_path(document, path)))
                .cloned()
                .collect()
        });
    if let Some(kept) = kept {
        document["trust"]["untrusted_fields"] = json!(kept);
    }
    document["compact"] = json!(1);
}

/// Whether a declared path such as `timeline[].msg` or `summary.by_event` can hold anything in this document.
fn has_path(document: &Value, path: &str) -> bool {
    let mut parts = path.split('.');
    let head = parts.next().unwrap_or_default();
    let (key, list) = match head.strip_suffix("[]") {
        Some(key) => (key, true),
        None => (head, false),
    };
    let value = &document[key];
    let filled = match value {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    };
    match parts.next() {
        Some(field) if filled && !list && value.is_object() => !value[field].is_null(),
        _ => filled,
    }
}

#[cfg(test)]
mod compact_tests {
    use super::*;

    #[test]
    fn one_store_shortens_references_and_two_stores_keep_them() {
        let one = "llog://aaaa/e/";
        let mut document = json!({"source": "a", "trust": {"untrusted_fields": ["timeline[].msg", "event.body",
            "summary.by_event", "groups[].event"]}, "summary": {"total_events": 2},
            "coverage": {"budget_bytes": 10, "approx_tokens_chars_div_4": 3, "budget_tokens": null},
            "timeline": [{"ref": format!("{one}5"), "evidence_ref": format!("{one}5"), "dt_us": 0, "source": "a", "msg": "m"}],
            "groups": [{"first_ref": format!("{one}5"), "last_ref": format!("{one}9"), "source": "a"}],
            "relations": [{"evidence_refs": [format!("{one}5")], "source": "a"}]});
        compact_rows(&mut document);
        compact_metadata(&mut document);
        let again = document.clone();
        compact_rows(&mut document);
        compact_metadata(&mut document);
        assert_eq!(document, again, "idempotent");
        assert_eq!(document["ref_prefix"], one);
        assert_eq!(document["timeline"][0], json!({"ref": "5", "msg": "m"}));
        assert_eq!(
            document["groups"][0],
            json!({"first_ref": "5", "last_ref": "9"})
        );
        assert_eq!(document["relations"][0], json!({"evidence_refs": ["5"]}));
        assert_eq!(
            document["trust"]["untrusted_fields"],
            json!(["timeline[].msg", "groups[].event"])
        );
        assert_eq!(document["coverage"], json!({}));
        assert_eq!(document["compact"], 1);

        let mut two = json!({"timeline": [{"ref": "llog://aaaa/e/1", "source": "a"},
            {"ref": "llog://bbbb/e/1", "source": "b"}]});
        compact_rows(&mut two);
        assert_eq!(two["ref_prefix"], Value::Null);
        assert_eq!(
            two["timeline"][0],
            json!({"ref": "llog://aaaa/e/1", "source": "a"})
        );
        assert_eq!(
            two["timeline"][1],
            json!({"ref": "llog://bbbb/e/1", "source": "b"})
        );
    }
}
