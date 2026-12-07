use super::{
    ApiError, ApiResult, Cursor, Scope, Server,
    auth::READ,
    evidence, now_nanos, parse_time, time_text, walk,
    wire::{Block, Row, severity_text},
};
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::task::spawn_blocking;

#[derive(Default, Deserialize)]
pub struct ReportQuery {
    pub(super) ns: Option<String>,
    pub(super) since: Option<String>,
    pub(super) until: Option<String>,
    #[serde(rename = "where", default)]
    pub(super) filter: String,
    pub(super) order: Option<String>,
    pub(super) top: Option<usize>,
    pub(super) limit: Option<usize>,
    pub(super) budget_bytes: Option<usize>,
    pub(super) timeout_ms: Option<u64>,
}

pub(super) enum Report {
    Overview,
    Errors,
    Context,
    Trace(String),
    Related(u64),
    /// Kinds of event that occur at most `limit` times in the scope.
    Rare,
}

pub async fn overview(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<ReportQuery>,
) -> ApiResult<Response> {
    run(server, headers, args, Report::Overview).await
}
pub async fn errors(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<ReportQuery>,
) -> ApiResult<Response> {
    run(server, headers, args, Report::Errors).await
}
pub async fn context(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<ReportQuery>,
) -> ApiResult<Response> {
    run(server, headers, args, Report::Context).await
}
pub async fn trace(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<ReportQuery>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || id.bytes().all(|b| b == b'0')
    {
        return Err(ApiError::invalid("invalid trace ID"));
    }
    run(
        server,
        headers,
        args,
        Report::Trace(id.to_ascii_lowercase()),
    )
    .await
}
pub async fn related(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<ReportQuery>,
    Path(reference): Path<String>,
) -> ApiResult<Response> {
    run(
        server,
        headers,
        args,
        Report::Related(evidence::sequence(&reference)?),
    )
    .await
}

async fn run(
    server: Arc<Server>,
    headers: HeaderMap,
    args: ReportQuery,
    report: Report,
) -> ApiResult<Response> {
    let token = server.auth.require(&headers, READ)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let permits = server.read_slots(&token).await?;
    spawn_blocking(move || {
        let _permits = permits;
        let namespace = server.open(&ns, false)?;
        report_document(&namespace.store_id, &namespace.snapshot(), args, report)
            .map(evidence::send)
    })
    .await
    .map_err(ApiError::storage)?
}

pub(super) fn report_document(
    store: &str,
    snapshot: &super::Snapshot,
    args: ReportQuery,
    report: Report,
) -> ApiResult<Value> {
    let timeout = Duration::from_millis(args.timeout_ms.unwrap_or(10_000).clamp(1, 60_000));
    let reference = now_nanos();
    let original = args.filter;
    let filter = match &report {
        Report::Trace(id) => format!("trace_id = '{id}'"),
        Report::Related(seq) => format!("seq = {seq}"),
        Report::Errors if original.trim().is_empty() => "level >= ERROR".into(),
        Report::Errors => format!("({original}) AND level >= ERROR"),
        _ => original.clone(),
    };
    let descending = match args.order.as_deref() {
        None | Some("") | Some("asc") => false,
        Some("desc") => true,
        _ => return Err(ApiError::invalid("invalid report order")),
    };
    let (since, until) = if matches!(report, Report::Trace(_) | Report::Related(_)) {
        (None, None)
    } else {
        (
            parse_time(args.since.as_deref(), reference)?,
            parse_time(args.until.as_deref(), reference)?,
        )
    };
    let scope = Scope {
        since,
        until,
        descending,
        filter,
        redact: true,
    };
    if let Report::Related(sequence) = report {
        return related_events(
            store,
            snapshot,
            sequence,
            args.limit.unwrap_or(200).clamp(1, 2000),
            timeout,
        );
    }
    let cursor = cursor(scope, snapshot.last, reference);
    if let Report::Rare = report {
        let display = if original.trim().is_empty() {
            "TRUE"
        } else {
            &original
        };
        let max_count = args.limit.unwrap_or(3).clamp(1, 1000);
        let top = args.top.unwrap_or(20).clamp(1, 200);
        return rare_document(store, snapshot, &cursor, timeout, display, max_count, top);
    }
    let cap = 10_000;
    let mut collected = Vec::new();
    let mut totals = Totals::default();
    let stats = walk(snapshot, &cursor, timeout, |block, row, segment| {
        totals.add(row, segment);
        if collected.len() < cap && (!matches!(report, Report::Overview) || row.severity >= 17) {
            collected.push(Item::new(block, row, segment, store)?);
        }
        // Trace and context packs only report coverage for the bounded candidate prefix.
        Ok(!matches!(report, Report::Trace(_) | Report::Context) || totals.total <= cap)
    })?;
    let display = if matches!(report, Report::Trace(_)) {
        &cursor.scope.filter
    } else {
        &original
    };
    let display = if display.trim().is_empty() {
        "TRUE"
    } else {
        display
    };
    let partial = stats.partial.is_some();
    let doc = match report {
        Report::Overview => overview_document(
            store,
            display,
            &collected,
            totals,
            args.top.unwrap_or(10).clamp(1, 200),
            partial,
        ),
        Report::Errors => error_document(
            store,
            display,
            &collected,
            totals.total,
            args.top.unwrap_or(20).clamp(1, 200),
            partial,
        ),
        Report::Context | Report::Trace(_) => {
            let trace = matches!(report, Report::Trace(_));
            let budget = args
                .budget_bytes
                .unwrap_or(if trace { 64_000 } else { 32_000 })
                .clamp(2_000, if trace { 2_000_000 } else { 1_000_000 });
            pack_document(
                store,
                display,
                collected,
                totals.total > cap,
                partial,
                stats.partial,
                budget,
                if trace { "trace" } else { "context_pack" },
                10,
                None,
            )
        }
        Report::Related(_) | Report::Rare => unreachable!(),
    };
    Ok(doc)
}

/// The rare kinds of event in a scope: a kind is the service with the event name, or with the message shape when the
/// event has no name. Returns the first occurrence of each kind seen at most `max_count` times, rarest first; ties
/// go to the more severe, then the earlier, never to what the text says.
fn rare_document(
    store: &str,
    snapshot: &super::Snapshot,
    cursor: &Cursor,
    timeout: Duration,
    filter: &str,
    max_count: usize,
    top: usize,
) -> ApiResult<Value> {
    const KINDS: usize = 10_000;
    let mut kinds: BTreeMap<String, (usize, Item)> = BTreeMap::new();
    let (mut total, mut untracked) = (0usize, 0usize);
    let stats = walk(snapshot, cursor, timeout, |block, row, segment| {
        total += 1;
        let service = super::store::service(&segment.contexts, row.context).unwrap_or("(none)");
        let kind = match row.effective_event(&segment.schemas) {
            Some(event) => format!("{service}\u{1f}{event}"),
            None => {
                let body = block
                    .body(row)
                    .map(|body| body.message())
                    .transpose()?
                    .flatten();
                format!(
                    "{service}\u{1f}\u{1f}{}",
                    normalize(body.as_deref().unwrap_or_default())
                )
            }
        };
        if let Some(entry) = kinds.get_mut(&kind) {
            entry.0 += 1;
        } else if kinds.len() < KINDS {
            kinds.insert(kind, (1, Item::new(block, row, segment, store)?));
        } else {
            untracked += 1;
        }
        Ok(true)
    })?;
    let distinct = kinds.len();
    let mut rare: Vec<(usize, Item)> = kinds
        .into_values()
        .filter(|(count, _)| *count <= max_count)
        .collect();
    let rare_kinds = rare.len();
    rare.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.level.cmp(&a.1.level))
            .then((a.1.time, a.1.sequence).cmp(&(b.1.time, b.1.sequence)))
    });
    rare.truncate(top);
    rare.sort_unstable_by_key(|(_, item)| (item.time, item.sequence));
    let partial = stats.partial.is_some();
    let truncated = rare_kinds > rare.len() || untracked > 0;
    let mut doc = evidence::document(
        "rare_events",
        store,
        filter,
        total,
        rare.len(),
        truncated,
        partial,
    );
    if let Some(reason) = stats.partial {
        doc["coverage"]["partial_reason"] = json!(reason);
    }
    doc["query"]["max_count"] = json!(max_count);
    doc["rarity"] = json!(
        "A kind is the service with the event name, or with the normalized message when there is no event name. Each row is the first occurrence of a kind seen at most max_count times in this scope, with its count. Rare is not the same as relevant or new: this counts, it does not judge."
    );
    doc["summary"] = json!({
        "events_scanned": total, "distinct_kinds": distinct, "rare_kinds": rare_kinds, "kinds_untracked_events": untracked,
    });
    let start = rare.first().map_or(0, |(_, item)| item.time);
    doc["timeline"] = json!(
        rare.iter()
            .map(|(count, item)| {
                let mut row = item.timeline(start, None);
                row["occurrences"] = json!(count);
                row
            })
            .collect::<Vec<_>>()
    );
    Ok(doc)
}

#[allow(clippy::too_many_arguments)] // independent inputs, as in pack_document
pub(super) fn context_page(
    store: &str,
    snapshot: &super::Snapshot,
    cursor: &Cursor,
    budget: usize,
    trace: bool,
    groups: usize,
    cached_levels: Option<[usize; 25]>,
    delivered: Option<&BTreeSet<u64>>,
) -> ApiResult<(Value, Option<u64>, Option<[usize; 25]>)> {
    const CANDIDATES: usize = 10_000;
    let timeout = Duration::from_secs(30);
    let start = std::time::Instant::now();
    let first = if cursor.scope.descending { u64::MAX } else { 0 };
    let first_page = cursor.after == first;
    let mut levels = cached_levels.unwrap_or_default();
    let mut rows = Vec::new();
    let mut after = None;
    let mut more = false;
    let scanned = walk(snapshot, cursor, timeout, |block, row, segment| {
        if first_page {
            levels[row.severity as usize] += 1;
        }
        if rows.len() == CANDIDATES {
            more = true;
            return Ok(first_page);
        }
        rows.push(Item::new(block, row, segment, store)?);
        after = Some(row.sequence);
        Ok(true)
    })?;
    let candidates = rows.len();
    let mut reason = scanned.partial;
    if !first_page && cached_levels.is_none() {
        // Collect the requested window before recounting earlier matches so a large
        // prefix cannot consume the page's time budget before it yields evidence.
        let census = Cursor {
            scope: cursor.scope.clone(),
            watermark: cursor.watermark,
            after: first,
            expiration: cursor.expiration,
            reference_time: cursor.reference_time,
        };
        let remaining = timeout.saturating_sub(start.elapsed());
        let counted = walk(snapshot, &census, remaining, |_, row, _| {
            levels[row.severity as usize] += 1;
            Ok(true)
        })?;
        reason = reason.or(counted.partial);
    }
    let count: usize = levels.iter().sum();
    let exact = reason.is_none();
    let filter = cursor.scope.filter.trim();
    let mut document = pack_document(
        store,
        if filter.is_empty() { "TRUE" } else { filter },
        rows,
        more,
        reason.is_some(),
        reason,
        budget,
        if trace { "trace" } else { "context_pack" },
        groups,
        delivered,
    );
    let coverage = &mut document["coverage"];
    coverage["candidate_events"] = json!(candidates);
    coverage["candidate_window_truncated"] = json!(more);
    coverage["matched_events"] = if exact {
        json!(count)
    } else {
        json!("unknown (partial scan)")
    };
    if exact {
        if more || !first_page {
            document["summary"]["by_severity"] = Value::Object(
                levels
                    .into_iter()
                    .enumerate()
                    .filter(|&(_, n)| n > 0)
                    .map(|(level, n)| (severity_text(level as u8), json!(n)))
                    .collect(),
            );
        }
        document["summary"]["total_events"] = json!(count);
    }
    document["summary"]["distribution_scope"] = json!(if exact {
        "service and event counts describe this candidate window"
    } else {
        "counts describe the inspected candidate window; the scan was incomplete"
    });
    Ok((
        document,
        if more { after } else { None },
        exact.then_some(levels),
    ))
}

fn cursor(scope: Scope, watermark: u64, reference_time: i64) -> Cursor {
    let after = if scope.descending { u64::MAX } else { 0 };
    Cursor {
        scope,
        watermark,
        after,
        expiration: 0,
        reference_time,
    }
}

#[derive(Default)]
struct Totals {
    total: usize,
    errors: usize,
    severity: BTreeMap<String, usize>,
    service: BTreeMap<String, usize>,
    event: BTreeMap<String, usize>,
}

impl Totals {
    fn add(&mut self, row: &Row<'_>, segment: &super::store::Segment) {
        self.total += 1;
        self.errors += usize::from(row.severity >= 17);
        *self
            .severity
            .entry(severity_text(row.severity))
            .or_default() += 1;
        *self
            .service
            .entry(
                super::store::service(&segment.contexts, row.context)
                    .unwrap_or("(none)")
                    .into(),
            )
            .or_default() += 1;
        *self
            .event
            .entry(
                row.effective_event(&segment.schemas)
                    .unwrap_or("(none)")
                    .into(),
            )
            .or_default() += 1;
    }
}

struct Item {
    sequence: u64,
    time: i64,
    level: u8,
    fields: Value,
    shape: String,
    fingerprint: String,
    message: Option<String>,
}

impl Item {
    const TIMELINE_TEXT_FIELDS: [(&str, &str); 7] = [
        ("event", "event"),
        ("service", "svc"),
        ("trace_id", "trace"),
        ("span_id", "span"),
        ("operation_id", "op"),
        ("flags", "flags"),
        ("severity", "sev"),
    ];

    fn new<'a>(
        block: &Block<'a>,
        row: &Row<'a>,
        segment: &super::store::Segment,
        store: &str,
    ) -> std::io::Result<Self> {
        let fields = block.report_fields(row, store, &segment.schemas, &segment.contexts)?;
        let body = block
            .body(row)
            .map(|body| body.message())
            .transpose()?
            .flatten();
        let (shape, fingerprint) = if row.severity >= 13 {
            let shape = if let Some(template) = row.template(&segment.schemas) {
                template.into()
            } else {
                let exception_message = block
                    .exception_message(row)?
                    .map(|message| message.display())
                    .transpose()?;
                normalize(
                    exception_message
                        .as_deref()
                        .or(body.as_deref())
                        .unwrap_or_default(),
                )
            };
            let mut signature = fields["event"].as_str().unwrap_or("(none)").to_owned();
            signature.push('|');
            let mut exception = &fields["exception"];
            while let Some(name) = exception["type"].as_str() {
                signature.push_str(name);
                signature.push('>');
                exception = &exception["inner"][0];
            }
            signature.push('|');
            signature.push_str(&shape);
            (shape, super::hex(&Sha256::digest(signature)[..8]))
        } else {
            (String::new(), String::new())
        };
        let message = fields["message"]
            .as_str()
            .map(str::to_owned)
            .or(body)
            .map(|value| clip(&value, 1024, "…"));
        Ok(Self {
            sequence: row.sequence,
            time: row.timestamp,
            level: row.severity,
            fields,
            shape,
            fingerprint,
            message,
        })
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.fields[name].as_str()
    }

    fn timeline_size_lower_bound(&self) -> usize {
        // Nanosecond timestamps with an i64 range always have a four-digit year.
        // Escaping can only increase the size of the raw UTF-8 string fields.
        const STRING_FIELD_OVERHEAD: usize = br#","":"""#.len();
        let mut size = br#"{"ref":"","t":"2000-01-01T00:00:00.000000000Z","dt_us":0}"#.len()
            + self.field("ref").unwrap().len();
        for (inlet, outlet) in Self::TIMELINE_TEXT_FIELDS {
            if let Some(value) = self.field(inlet) {
                size += STRING_FIELD_OVERHEAD + outlet.len() + value.len();
            }
        }
        if let Some(message) = &self.message {
            size += STRING_FIELD_OVERHEAD + "msg".len() + message.len();
        }
        size
    }

    fn timeline(&self, start: i64, relation: Option<&str>) -> Value {
        let mut entry = json!({
            "ref": self.fields["ref"], "t": time_text(self.time),
            "dt_us": (i128::from(self.time) - i128::from(start)) / 1000,
        });
        for (inlet, outlet) in Self::TIMELINE_TEXT_FIELDS {
            if let Some(value) = self.field(inlet) {
                entry[outlet] = json!(value);
            }
        }
        if let Some(relation) = relation {
            entry["relation"] = json!(relation);
        }
        if let Some(value) = &self.message {
            entry["msg"] = json!(value);
        } else if let Some(body) = self.fields.get("body") {
            entry["body"] = body.clone();
        }
        if let Some(attrs) = self.fields.get("attributes") {
            if let Some(rows) = attrs.as_array() {
                let mut data = Map::new();
                for pair in rows {
                    data.entry(pair[0].as_str().unwrap())
                        .or_insert_with(|| pair[1].clone());
                }
                entry["attrs"] = Value::Object(data);
            } else {
                entry["attrs"] = attrs.clone();
            }
        }
        let source = &self.fields["exception"];
        if let Some(kind) = source["type"].as_str() {
            let mut exception = json!({"type": kind});
            if let Some(message) = source["message"].as_str() {
                exception["message"] = json!(clip(message, 1024, "…"));
            }
            if let Some(stack) = source["stack"].as_str() {
                exception["top_frames"] = json!(
                    stack
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(6)
                        .map(|s| clip(s, 1024, "…"))
                        .collect::<Vec<_>>()
                );
            }
            if let Some(inner) = source["inner"].as_array() {
                exception["inner"] = json!(
                    inner
                        .iter()
                        .take(4)
                        .filter_map(|value| {
                            let kind = value["type"].as_str()?;
                            Some(value["message"].as_str().map_or_else(
                                || kind.to_owned(),
                                |msg| format!("{kind}: {}", clip(msg, 1024, "…")),
                            ))
                        })
                        .collect::<Vec<_>>()
                );
            }
            entry["exception"] = exception;
        }
        entry
    }
}

fn clip(value: &str, units: usize, suffix: &str) -> String {
    let mut used = 0;
    for (i, ch) in value.char_indices() {
        used += ch.len_utf16();
        if used > units {
            return format!("{}{suffix}", &value[..i]);
        }
    }
    value.into()
}

fn normalize(value: &str) -> String {
    static RULES: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
        [
            (
                Regex::new(
                    r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}",
                )
                .unwrap(),
                "<uuid>",
            ),
            (Regex::new(r"\b(0x)?[0-9a-fA-F]{12,}\b").unwrap(), "<hex>"),
            (Regex::new(r#"'[^']*'|"[^"]*""#).unwrap(), "<str>"),
            (Regex::new(r"\d+").unwrap(), "<n>"),
        ]
    });
    let mut value = clip(value, 512, "");
    for (re, replacement) in RULES.iter() {
        value = re.replace_all(&value, *replacement).into_owned();
    }
    value.trim().into()
}

fn groups<'a>(records: impl Iterator<Item = &'a Item>, top: usize) -> (Vec<Value>, usize) {
    let mut by_key: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
    for item in records {
        by_key.entry(&item.fingerprint).or_default().push(item);
    }
    let mut ranked: Vec<_> = by_key.into_iter().collect();
    // Equal counts: the group seen last comes first. Not the fingerprint, which a log writer chooses through the
    // message, and which would let one message push another out of the top groups.
    let latest = |list: &[&Item]| list.iter().map(|row| (row.time, row.sequence)).max();
    ranked.sort_unstable_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then_with(|| latest(&b.1).cmp(&latest(&a.1)))
            .then(a.0.cmp(b.0))
    });
    let total = ranked.len();
    let output = ranked.into_iter().take(top).map(|(key, mut list)| {
        list.sort_unstable_by_key(|row| (row.time, row.sequence));
        let first = list[0];
        let last = list.last().unwrap();
        let mut item = json!({
            "fingerprint": key, "count": list.len(), "max_severity": severity_text(list.iter().map(|r| r.level).max().unwrap()),
            "message_shape": clip(&first.shape, 1024, "…"), "first_time": time_text(first.time), "last_time": time_text(last.time),
            "first_ref": first.fields["ref"], "last_ref": last.fields["ref"],
            "services": list.iter().map(|row| row.field("service").unwrap_or("(none)")).collect::<BTreeSet<_>>(),
        });
        if let Some(event) = first.field("event") { item["event"] = json!(event); }
        let ex = &first.fields["exception"];
        if let Some(ty) = ex["type"].as_str() { item["exception_type"] = json!(ty); }
        if let Some(message) = first.message.as_deref().or_else(|| ex["message"].as_str().filter(|m| !m.is_empty())) {
            item["sample_message"] = json!(clip(message, 1024, "…"));
        }
        item
    }).collect();
    (output, total)
}

fn top_counts(map: BTreeMap<String, usize>, limit: usize) -> Value {
    let mut pairs: Vec<_> = map.into_iter().collect();
    pairs.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Value::Object(
        pairs
            .into_iter()
            .take(limit)
            .map(|(k, v)| (k, json!(v)))
            .collect(),
    )
}

fn overview_document(
    store: &str,
    filter: &str,
    rows: &[Item],
    totals: Totals,
    top: usize,
    partial: bool,
) -> Value {
    let capped = totals.errors > rows.len();
    let mut doc = evidence::document("overview", store, filter, totals.total, 0, capped, partial);
    doc["summary"] = json!({
        "total_events": totals.total, "error_events": totals.errors, "by_severity": totals.severity,
        "top_events": top_counts(totals.event, top), "top_services": top_counts(totals.service, top), "counts_from_index_only": false,
    });
    if capped {
        doc["summary"]["error_events_grouped"] = json!(rows.len());
    }
    doc["groups"] = json!(groups(rows.iter(), top).0);
    doc
}

fn error_document(
    store: &str,
    filter: &str,
    rows: &[Item],
    total: usize,
    top: usize,
    partial: bool,
) -> Value {
    let capped = total > rows.len();
    let (groups, group_count) = groups(rows.iter(), top);
    let mut doc = evidence::document(
        "error_groups",
        store,
        filter,
        total,
        groups.len(),
        capped || groups.len() < group_count,
        partial,
    );
    doc["grouping"] =
        json!("fp1: event | exception type chain | normalized message shape (not a root cause)");
    if capped {
        doc["grouping_scope"] = json!(format!(
            "groups built from the first {} of {total} matching events; counts are lower bounds",
            rows.len()
        ));
    }
    doc["groups"] = json!(groups);
    doc
}

fn selected_by_priority(rows: &[Item]) -> Vec<usize> {
    fn grouped(
        rows: &[Item],
        output: &mut Vec<usize>,
        levels: std::ops::RangeInclusive<u8>,
        limit: usize,
    ) {
        let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            if levels.contains(&row.level) {
                groups.entry(&row.fingerprint).or_default().push(i);
            }
        }
        let mut ranked: Vec<_> = groups.into_iter().collect();
        // Rows are in (time, sequence) order, so the last index is the latest occurrence. Ties go to the latest group,
        // not to the fingerprint, which a log writer could choose to take the budget from another error.
        ranked.sort_by(|a, b| {
            let max = |ids: &[usize]| ids.iter().map(|&i| rows[i].level).max();
            max(&b.1)
                .cmp(&max(&a.1))
                .then(b.1.len().cmp(&a.1.len()))
                .then(b.1.last().cmp(&a.1.last()))
                .then(a.0.cmp(b.0))
        });
        for (_, indices) in ranked {
            output.push(indices[0]);
            if limit >= 2 && indices.len() > 1 {
                output.push(*indices.last().unwrap());
            }
            if limit >= 3 && indices.len() > 2 {
                output.push(indices[indices.len() / 2]);
            }
        }
    }
    if rows.is_empty() {
        return Vec::new();
    }
    let mut order = Vec::new();
    grouped(rows, &mut order, 17..=24, 3);
    order.extend([0, rows.len() - 1]);
    grouped(rows, &mut order, 13..=16, 2);
    for (i, row) in rows.iter().enumerate().filter(|(_, r)| r.level >= 17) {
        for shift in [-2isize, -1, 1, 2] {
            if let Some(index) = i.checked_add_signed(shift)
                && let Some(next) = rows.get(index)
                && ["trace_id", "operation_id"].iter().any(|&key| {
                    row.field(key)
                        .is_some_and(|value| next.field(key) == Some(value))
                })
            {
                order.push(index);
            }
        }
    }
    order.extend((0..rows.len()).step_by((rows.len() / 64).max(1)));
    order.extend(0..rows.len());
    order
}

#[allow(clippy::too_many_arguments)] // independent inputs; a parameter struct would only repeat their names
fn pack_document(
    store: &str,
    filter: &str,
    mut rows: Vec<Item>,
    capped: bool,
    partial: bool,
    reason: Option<&str>,
    budget: usize,
    kind: &str,
    group_limit: usize,
    delivered: Option<&BTreeSet<u64>>,
) -> Value {
    rows.sort_unstable_by_key(|r| (r.time, r.sequence));
    // Events the client already has are counted but never put in the timeline again.
    let was_delivered = |row: &Item| delivered.is_some_and(|set| set.contains(&row.sequence));
    let start = rows.first().map_or(0, |r| r.time);
    let timeline_budget = budget * 3 / 4;
    let mut used = 0;
    let mut rendered = BTreeMap::new();
    let mut seen = HashSet::new();
    for index in selected_by_priority(&rows) {
        if !seen.insert(index) {
            continue;
        }
        let row = &rows[index];
        if was_delivered(row) || row.timeline_size_lower_bound() + 1 > timeline_budget - used {
            continue;
        }
        let value = row.timeline(start, None);
        let bytes = serde_json::to_vec(&value).unwrap().len() + 1;
        if used + bytes > timeline_budget {
            continue;
        }
        rendered.insert(index, value);
        used += bytes;
    }
    let truncated = capped || rendered.len() < rows.len();
    let mut doc = evidence::document(
        kind,
        store,
        filter,
        rows.len(),
        rendered.len(),
        truncated,
        partial,
    );
    if capped {
        doc["coverage"]["matched_events"] = json!("more than the candidate limit");
        doc["coverage"]
            .as_object_mut()
            .unwrap()
            .remove("omitted_events");
    }
    if delivered.is_some() {
        doc["coverage"]["already_delivered"] =
            json!(rows.iter().filter(|row| was_delivered(row)).count());
    }
    if let Some(reason) = reason {
        doc["coverage"]["partial_reason"] = json!(reason);
    }
    doc["coverage"]["budget_bytes"] = json!(budget);
    doc["coverage"]["timeline_bytes"] = json!(used);
    doc["coverage"]["approx_tokens_chars_div_4"] = json!(used / 4);
    let mut severity: BTreeMap<&str, usize> = BTreeMap::new();
    let mut service = BTreeMap::<String, usize>::new();
    let mut event = BTreeMap::new();
    let mut traces = Vec::new();
    let mut seen = HashSet::new();
    let mut edges = BTreeMap::<(&str, &str), Vec<&str>>::new();
    for row in &rows {
        *severity
            .entry(row.fields["severity"].as_str().unwrap())
            .or_default() += 1;
        *service
            .entry(row.field("service").unwrap_or("(none)").to_owned())
            .or_default() += 1;
        *event
            .entry(row.field("event").unwrap_or("(none)").to_owned())
            .or_default() += 1;
        if let Some(trace) = row.field("trace_id")
            && traces.len() < 20
            && seen.insert(trace)
        {
            traces.push(trace);
        }
        if let (Some(child), Some(parent)) =
            (row.field("operation_id"), row.field("parent_operation_id"))
        {
            let refs = edges.entry((parent, child)).or_default();
            if refs.len() < 2
                && let Some(reference) = row.field("ref")
            {
                refs.push(reference);
            }
        }
    }
    doc["summary"] = json!({ "by_severity": severity, "by_service": service, "by_event": top_counts(event, 20),
        "trace_ids": traces, "ordering_note": "Timeline is ordered by producer wall-clock time then sequence. Order across processes is not causal." });
    if let Some(last) = rows.last() {
        doc["summary"]["first_time"] = json!(time_text(start));
        doc["summary"]["last_time"] = json!(time_text(last.time));
        doc["summary"]["duration_ms"] =
            json!((i128::from(last.time) - i128::from(start)) as f64 / 1_000_000.0);
    }
    doc["groups"] = if group_limit == 0 {
        json!([])
    } else {
        json!(groups(rows.iter().filter(|r| r.level >= 17), group_limit).0)
    };
    if !edges.is_empty() {
        doc["relations"] = json!(
            edges
                .into_iter()
                .take(100)
                .map(|((parent, child), refs)| json!({
                    "type": "child_operation_of", "operation": child, "parent_operation": parent,
                    "classification": "observed", "basis": "explicit operation_id and parent_operation_id",
                    "evidence_refs": refs
                }))
                .collect::<Vec<_>>()
        );
    }
    doc["timeline"] = json!(rendered.into_values().collect::<Vec<_>>());
    doc
}

fn related_events(
    store: &str,
    snapshot: &super::Snapshot,
    sequence: u64,
    limit: usize,
    timeout: Duration,
) -> ApiResult<Value> {
    let filter = format!("seq = {sequence}");
    let mut scope = Scope {
        since: None,
        until: None,
        descending: false,
        filter: filter.clone(),
        redact: true,
    };
    let reference = now_nanos();
    let mut anchor = None;
    let stats = walk(
        snapshot,
        &cursor(scope, snapshot.last, reference),
        timeout,
        |block, row, segment| {
            anchor = Some(Item::new(block, row, segment, store)?);
            Ok(false)
        },
    )?;
    let mut partial = stats.partial.is_some();
    let mut relations = BTreeMap::<u64, (Item, Vec<&str>)>::new();
    let mut matched = 0;
    let mut truncated = false;
    let mut rendered = Vec::new();
    if let Some(anchor) = &anchor {
        for (relation, field, value) in [
            ("same_trace", "trace_id", anchor.field("trace_id")),
            (
                "same_operation",
                "operation_id",
                anchor.field("operation_id"),
            ),
            (
                "child_operation",
                "parent_operation_id",
                anchor.field("operation_id"),
            ),
            (
                "parent_operation",
                "operation_id",
                anchor.field("parent_operation_id"),
            ),
            (
                "same_correlation",
                "correlation_id",
                anchor.field("correlation_id"),
            ),
        ] {
            let Some(value) = value else {
                continue;
            };
            scope = Scope {
                since: None,
                until: None,
                descending: false,
                filter: format!("{field} = '{}'", value.replace('\'', "''")),
                redact: true,
            };
            let mut seen = 0;
            let stats = walk(
                snapshot,
                &cursor(scope, snapshot.last, reference),
                timeout,
                |block, row, segment| {
                    if seen == limit {
                        return Ok(false);
                    }
                    seen += 1;
                    if row.sequence != sequence {
                        matched += 1;
                        use std::collections::btree_map::Entry;
                        match relations.entry(row.sequence) {
                            Entry::Occupied(mut existing) => existing.get_mut().1.push(relation),
                            Entry::Vacant(entry) => {
                                entry.insert((
                                    Item::new(block, row, segment, store)?,
                                    vec![relation],
                                ));
                            }
                        }
                    }
                    Ok(true)
                },
            )?;
            partial |= stats.partial.is_some();
        }
        let mut rows: Vec<_> = relations.into_values().collect();
        rows.sort_unstable_by_key(|(row, _)| (row.time, row.sequence));
        let start = rows
            .first()
            .map_or(anchor.time, |(r, _)| anchor.time.min(r.time));
        rendered.extend(
            rows.into_iter()
                .take(limit)
                .map(|(row, labels)| row.timeline(start, Some(&labels.join(",")))),
        );
        truncated = rendered.len() >= limit;
    }
    let mut doc = evidence::document(
        "related_events",
        store,
        &filter,
        matched,
        rendered.len(),
        truncated,
        partial,
    );
    doc["relation_policy"] = json!(
        "Only explicit relations (trace_id, operation_id/parent_operation_id, correlation_id). Temporal proximity is NOT treated as a relation."
    );
    doc["anchor"] = anchor.map_or(Value::Null, |anchor| anchor.fields["ref"].clone());
    if !doc["anchor"].is_null() {
        doc["timeline"] = json!(rendered);
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_size_lower_bound_accounts_for_utf8_and_escaping() {
        let mut row = Item {
            sequence: 1,
            time: i64::MIN,
            level: 9,
            fields: json!({"ref":"llog://store/e/1", "severity":"INFO", "flags":"RawImport"}),
            shape: String::new(),
            fingerprint: String::new(),
            message: Some("transacción 🧪".into()),
        };
        let bytes = |row: &Item, start| {
            serde_json::to_vec(&row.timeline(start, None))
                .unwrap()
                .len()
        };
        assert_eq!(row.timeline_size_lower_bound(), bytes(&row, i64::MIN));

        row.time = i64::MAX;
        row.fields["service"] = json!("payments\n\"test\"");
        row.message = Some("⏱\t".into());
        assert!(row.timeline_size_lower_bound() < bytes(&row, i64::MIN));
    }
}
