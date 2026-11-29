use crate::{catalog::Source, mcp_query};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use llog_scan::server::local::{
    ContextCensus, ContextPage, ContextPosition, Error, LocalStore, Selection,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BUDGET: usize = 256 * 1024;
const MAX_CONTINUATION: usize = 64 * 1024;
const CACHED_CONTINUATIONS: usize = 8;

type SourceCensuses = BTreeMap<String, ContextCensus>;

#[derive(Default)]
pub struct Censuses {
    entries: VecDeque<([u8; 32], SourceCensuses)>,
}

impl Censuses {
    fn get(&self, token: &str) -> Option<&SourceCensuses> {
        let key: [u8; 32] = Sha256::digest(token).into();
        self.entries
            .iter()
            .find_map(|(id, counts)| (*id == key).then_some(counts))
    }

    fn remember(&mut self, token: &str, counts: SourceCensuses) {
        let key: [u8; 32] = Sha256::digest(token).into();
        self.entries.retain(|(id, _)| *id != key);
        if !counts.is_empty() {
            if self.entries.len() == CACHED_CONTINUATIONS {
                self.entries.pop_front();
            }
            self.entries.push_back((key, counts));
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Continuation {
    version: u8,
    key: String,
    reference: i64,
    positions: BTreeMap<String, ContextPosition>,
}

#[derive(Serialize)]
struct Options<'a> {
    requested_bytes: usize,
    tokens: Option<usize>,
    budget: usize,
    max_events: usize,
    max_groups: usize,
    detail: &'a str,
    evidence: bool,
}

pub fn context(
    selected: &[&Source],
    scope: Selection,
    args: &Value,
    trace: bool,
    censuses: &mut Censuses,
) -> Result<Value, Error> {
    let integer = |key: &str, min: u64, max: u64| {
        args[key]
            .as_u64()
            .map(|value| value.clamp(min, max) as usize)
    };
    let requested_bytes = integer("budget_bytes", 2000, MAX_BUDGET as u64).unwrap_or(if trace {
        64_000
    } else {
        32_000
    });
    let tokens = integer("budget_tokens", 500, (MAX_BUDGET / 4) as u64);
    let options = Options {
        requested_bytes,
        tokens,
        budget: tokens.map_or(requested_bytes, |tokens| requested_bytes.min(tokens * 4)),
        max_events: integer("max_events", 1, 10_000).unwrap_or(200),
        max_groups: integer("max_groups", 0, 1_000).unwrap_or(10),
        detail: args["detail_level"].as_str().unwrap_or("investigation"),
        evidence: args["include_evidence"].as_bool().unwrap_or(true),
    };
    if !matches!(options.detail, "summary" | "investigation" | "evidence") {
        return Err(Error::usage(
            "detail_level must be summary, investigation or evidence",
        ));
    }
    let binding = json!([
        trace,
        scope.filter,
        scope.since,
        scope.until,
        scope.descending,
        options,
        selected
            .iter()
            .map(|source| &source.name)
            .collect::<Vec<_>>()
    ]);
    let key = mcp_query::hex_digest(&Sha256::digest(binding.to_string()), false);
    let token = args["continuation_token"].as_str();
    let previous = token
        .map(|token| {
            if token.len() > MAX_CONTINUATION {
                return Err(Error::usage("invalid context continuation"));
            }
            let bytes = URL_SAFE_NO_PAD
                .decode(token)
                .map_err(|_| Error::usage("invalid context continuation"))?;
            let decoded: Continuation = serde_json::from_slice(&bytes)
                .map_err(|_| Error::usage("invalid context continuation"))?;
            if decoded.version != 1 || decoded.key != key {
                return Err(Error::usage(
                    "continuation belongs to a different context request or source selection",
                ));
            }
            Ok(decoded)
        })
        .transpose()?;
    let reference = previous.as_ref().map_or_else(
        || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos() as i64)
        },
        |cursor| cursor.reference,
    );
    let sources: Vec<_> = selected
        .iter()
        .copied()
        .filter(|source| {
            previous
                .as_ref()
                .is_none_or(|cursor| cursor.positions.contains_key(&source.name))
        })
        .collect();
    let share = (options.budget / sources.len().max(1)).max(2000);
    let cached = token.and_then(|token| censuses.get(token));
    let pages = mcp_query::map_sources(
        &sources,
        |source| -> Result<Result<ContextPage, String>, Error> {
            if !source.has_store() {
                return Ok(Err(format!("{}: nothing indexed yet", source.name)));
            }
            let store = match LocalStore::open(&source.store) {
                Ok(store) => store,
                Err(error) => return Ok(Err(format!("{}: {error}", source.name))),
            };
            let cursor = previous
                .as_ref()
                .and_then(|cursor| cursor.positions.get(&source.name));
            let page = store.context_page(
                scope.clone(),
                reference,
                cursor,
                cached.and_then(|counts| counts.get(&source.name)),
                share,
                trace,
                options.max_groups,
            )?;
            Ok(Ok(page))
        },
    );
    let mut merged = Vec::new();
    let mut reasons = Vec::new();
    let mut positions = BTreeMap::new();
    let mut counts = BTreeMap::new();
    for (source, result) in sources.into_iter().zip(pages) {
        match result? {
            Ok(page) => {
                if let Some(position) = page.next {
                    positions.insert(source.name.clone(), position);
                }
                if let Some(census) = page.census {
                    counts.insert(source.name.clone(), census);
                }
                merged.push((source.name.as_str(), page.document));
            }
            Err(reason) => reasons.push(reason),
        }
    }
    let mut document = mcp_query::merge(merged, options.max_groups);
    if !reasons.is_empty() {
        let coverage = &mut document["coverage"];
        let previous = coverage["partial_reason"].as_str().map(str::to_owned);
        reasons.extend(previous);
        coverage["partial_results"] = json!(true);
        coverage["matched_events"] = json!("unknown (partial scan)");
        coverage["partial_reason"] = json!(reasons.join(", "));
    }
    if document["coverage"]["partial_results"] == true {
        document["coverage"]
            .as_object_mut()
            .unwrap()
            .remove("omitted_events");
        if let Some(summary) = document["summary"].as_object_mut() {
            summary.remove("total_events");
            summary.insert(
                "distribution_scope".into(),
                json!(
                    "counts are incomplete because one or more sources could not be fully scanned"
                ),
            );
        }
    }
    document["kind"] = json!(if trace { "trace" } else { "context_pack" });
    if !positions.is_empty() {
        let encoded = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&Continuation {
                version: 1,
                key,
                reference,
                positions,
            })
            .expect("serializable continuation"),
        );
        if encoded.len() <= MAX_CONTINUATION {
            document["coverage"]["continuation_token"] = json!(encoded);
        } else {
            document["coverage"]["continuation_omitted"] = json!(true);
        }
    }
    let document = fit(document, &options, previous.is_some())?;
    if let Some(token) = document["coverage"]["continuation_token"].as_str() {
        censuses.remember(token, counts);
    }
    Ok(document)
}

fn fit(mut document: Value, options: &Options<'_>, continued: bool) -> Result<Value, Error> {
    document["context_version"] = json!("2");
    document["detail_level"] = json!(options.detail);
    if options.detail == "evidence" && options.evidence {
        document["evidence_access"] =
            json!("Pass evidence_ref to get_event for the redacted event and provenance.");
    }
    let mut timeline = take_array(&mut document, "timeline");
    let mut groups = take_array(&mut document, "groups");
    let mut relations = take_array(&mut document, "relations");
    let available = (timeline.len(), groups.len(), relations.len());
    let mut omitted_metadata = false;
    if options.detail != "summary" {
        document["timeline"] = json!([]);
    } else {
        timeline.clear();
        relations.clear();
    }
    if options.evidence {
        for row in &mut timeline {
            row["evidence_ref"] = row["ref"].clone();
        }
    } else {
        for relation in &mut relations {
            if let Some(relation) = relation.as_object_mut() {
                relation.remove("evidence_refs");
            }
        }
    }
    let coverage = &mut document["coverage"];
    coverage["requested_budget_bytes"] = json!(options.requested_bytes);
    coverage["effective_budget_bytes"] = json!(options.budget);
    coverage["budget_bytes"] = json!(options.budget);
    coverage["budget_scope"] = json!("complete structured evidence");
    coverage["token_estimator"] = json!("ceil(UTF-8 bytes / 4), estimate");
    coverage["budget_tokens"] = json!(options.tokens);
    coverage["candidate_page_continued"] = json!(continued);
    coverage["timeline_bytes"] = json!(0);
    coverage["structured_bytes"] = json!(0);
    coverage["estimated_tokens_utf8_bytes_div_4"] = json!(0);
    coverage["approx_tokens_chars_div_4"] = json!(0);
    let previously_truncated =
        coverage["truncated"] == true || coverage["candidate_window_truncated"] == true;
    coverage["returned_events"] = json!(0);
    let matched = coverage["matched_events"].as_u64();
    if let Some(total) = matched {
        coverage["omitted_events"] = json!(total);
    }
    coverage["truncated"] = json!(previously_truncated || matched.unwrap_or(1) > 0);
    coverage["exhaustive"] = json!(if coverage["truncated"] == true
        || coverage["partial_results"] == true
    {
        "no"
    } else {
        "yes"
    });

    let mut room = options.budget.saturating_sub(bytes(&document));
    for key in ["by_service", "by_event", "trace_ids", "ordering_note"] {
        if room >= options.budget / 4 {
            break;
        }
        if let Some(summary) = document["summary"].as_object_mut()
            && summary.remove(key).is_some()
        {
            omitted_metadata = true;
            room = options.budget.saturating_sub(bytes(&document));
        }
    }
    if bytes(&document).saturating_add(100) > options.budget {
        if let Some(query) = document["query"].as_object_mut() {
            omitted_metadata |= query.remove("filter").is_some();
        }
    }
    if bytes(&document).saturating_add(100) > options.budget {
        if let Some(reason) = document["coverage"]["partial_reason"].as_str()
            && reason.len() > 100
        {
            document["coverage"]["partial_reason"] =
                json!("one or more sources were unavailable or incomplete");
        }
        if let Some(object) = document.as_object_mut() {
            omitted_metadata |= object.remove("sources").is_some();
        }
    }
    if bytes(&document).saturating_add(100) > options.budget
        && document["coverage"]
            .as_object_mut()
            .unwrap()
            .remove("continuation_token")
            .is_some()
    {
        document["coverage"]["continuation_omitted"] = json!(true);
    }
    if omitted_metadata {
        document["coverage"]["metadata_omitted"] = json!(true);
    }
    let mut remaining = options
        .budget
        .saturating_sub(bytes(&document).saturating_add(100));
    if !groups.is_empty() {
        let allotment = if timeline.is_empty() {
            remaining
        } else {
            remaining / 3
        };
        groups = budget_items(groups, options.max_groups, allotment);
        if !groups.is_empty() {
            remaining = remaining.saturating_sub(bytes(&groups) + 10);
            document["groups"] = json!(groups);
        }
    }
    if !relations.is_empty() {
        relations = budget_items(relations, 100, remaining / 4);
        if !relations.is_empty() {
            remaining = remaining.saturating_sub(bytes(&relations) + 14);
            document["relations"] = json!(relations);
        }
    }
    if options.detail != "summary" {
        let mut ordered: Vec<_> = timeline.into_iter().enumerate().collect();
        let last = ordered.len().saturating_sub(1);
        ordered.sort_by_key(|(index, row)| {
            let priority = match row["sev"].as_str().unwrap_or_default() {
                text if text.starts_with("ERROR") || text.starts_with("FATAL") => 0,
                _ if *index == 0 || *index == last => 1,
                text if text.starts_with("WARN") => 2,
                _ => 3,
            };
            (priority, *index)
        });
        let mut chosen = budget_items(ordered, options.max_events, remaining);
        chosen.sort_unstable_by_key(|(index, _)| *index);
        document["timeline"] = json!(chosen.into_iter().map(|(_, row)| row).collect::<Vec<_>>());
    }
    let returned = document["timeline"].as_array().map_or(0, Vec::len);
    let timeline_bytes = document["timeline"].as_array().map_or(0, bytes);
    let omitted = previously_truncated
        || omitted_metadata
        || continued && matched.is_some_and(|total| total > returned as u64)
        || returned < available.0
        || document["groups"].as_array().map_or(0, Vec::len) < available.1
        || document["relations"].as_array().map_or(0, Vec::len) < available.2
        || document["coverage"]["continuation_omitted"] == true;
    let coverage = &mut document["coverage"];
    coverage["returned_events"] = json!(returned);
    if let Some(total) = matched {
        coverage["omitted_events"] = json!(total.saturating_sub(returned as u64));
    }
    coverage["timeline_bytes"] = json!(timeline_bytes);
    coverage["truncated"] = json!(omitted);
    coverage["exhaustive"] = json!(if omitted || coverage["partial_results"] == true {
        "no"
    } else {
        "yes"
    });
    let mut size = bytes(&document);
    loop {
        let coverage = &mut document["coverage"];
        coverage["structured_bytes"] = json!(size);
        coverage["estimated_tokens_utf8_bytes_div_4"] = json!(size.div_ceil(4));
        coverage["approx_tokens_chars_div_4"] = json!(size.div_ceil(4));
        let exact = bytes(&document);
        if size == exact {
            break;
        }
        size = exact;
    }
    if size > options.budget {
        return Err(Error::usage(
            "context metadata exceeds the budget; use a larger budget or select fewer sources",
        ));
    }
    Ok(document)
}

fn take_array(document: &mut Value, key: &str) -> Vec<Value> {
    document
        .as_object_mut()
        .unwrap()
        .remove(key)
        .and_then(|array| match array {
            Value::Array(values) => Some(values),
            _ => None,
        })
        .unwrap_or_default()
}

fn budget_items<T: Serialize>(items: Vec<T>, cap: usize, mut budget: usize) -> Vec<T> {
    items
        .into_iter()
        .filter(|item| {
            let length = bytes(item) + 1;
            if length > budget {
                return false;
            }
            budget -= length;
            true
        })
        .take(cap)
        .collect()
}

fn bytes(value: &impl Serialize) -> usize {
    serde_json::to_vec(value)
        .expect("serializable evidence")
        .len()
}
