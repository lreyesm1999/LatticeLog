use super::{
    ApiError, ApiResult, Cursor, Scope, SearchQuery, Server, Snapshot, auth::READ, now_nanos,
    parse_time, query::Group, store::BlockNames, time_text, walk,
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::task::spawn_blocking;

#[derive(Deserialize)]
pub struct StatsQuery {
    ns: Option<String>,
    since: Option<String>,
    until: Option<String>,
    #[serde(rename = "where", default)]
    filter: String,
    by: Option<String>,
    bucket: Option<String>,
    top: Option<usize>,
    timeout_ms: Option<u64>,
}

pub async fn stats(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<StatsQuery>,
) -> ApiResult<Json<Value>> {
    let token = server.auth.require(&headers, READ)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let reference = now_nanos();
    let scope = Scope {
        since: parse_time(args.since.as_deref(), reference)?,
        until: parse_time(args.until.as_deref(), reference)?,
        descending: false,
        filter: args.filter,
        redact: true,
    };
    let bucket = bucket_width(args.bucket.as_deref(), reference)?;
    let by = args.by.unwrap_or_else(|| {
        if bucket.is_some() {
            "time".into()
        } else {
            "event".into()
        }
    });
    let permit = server.read_slots(&token).await?;
    let timeout = Duration::from_millis(args.timeout_ms.unwrap_or(10_000).clamp(1, 60_000));
    let top = args.top.unwrap_or(50).clamp(1, 1000);
    spawn_blocking(move || {
        let _permit = permit;
        let namespace = server.open(&ns, false)?;
        let snapshot = namespace.snapshot();
        let mut result = stats_document(&snapshot, scope, &by, bucket, top, timeout, reference)?;
        result["format"] = json!("latticelog.stats.v1");
        result["namespace"] = json!(ns);
        Ok(Json(result))
    })
    .await
    .map_err(ApiError::storage)?
}

pub(super) fn bucket_width(bucket: Option<&str>, reference: i64) -> ApiResult<Option<i64>> {
    parse_time(bucket, reference)?
        .map(|bound| {
            reference
                .checked_sub(bound)
                .filter(|&width| width > 0)
                .ok_or_else(|| ApiError::invalid("bucket must be a positive duration"))
        })
        .transpose()
}

pub(super) fn stats_document(
    snapshot: &Snapshot,
    scope: Scope,
    by: &str,
    bucket: Option<i64>,
    top: usize,
    timeout: Duration,
    reference: i64,
) -> ApiResult<Value> {
    if bucket.is_none() && by.eq_ignore_ascii_case("time") {
        return Err(ApiError::invalid("a time group requires a bucket"));
    }
    let cursor = Cursor {
        scope,
        watermark: snapshot.last,
        after: 0,
        expiration: 0,
        reference_time: reference,
    };
    let group = Group::parse(by).map_err(ApiError::invalid)?;
    let mut counts: HashMap<String, u64> = HashMap::new();
    let mut times = BTreeMap::new();
    if bucket.is_none()
        && let Some(counted) = index_counts(snapshot, &cursor, &group)
    {
        return Ok(stats_reply(by, counted, top, true, false));
    }
    let stats = walk(snapshot, &cursor, timeout, |block, row, segment| {
        if let Some(width) = bucket {
            let key = row
                .timestamp
                .saturating_sub(row.timestamp.rem_euclid(width));
            *times.entry(key).or_insert(0u64) += 1;
        } else {
            let key = group.key(block, row, &segment.schemas, &segment.contexts)?;
            *counts.entry(key).or_default() += 1;
        }
        Ok(true)
    })?;
    let partial = stats.partial.is_some();
    if let Some(width) = bucket {
        let total: u64 = times.values().sum();
        let groups: Vec<_> = times
            .into_iter()
            .map(|(time, count)| json!({"key": time_text(time), "count": count}))
            .collect();
        return Ok(json!({
            "group_by": format!("time/{}", duration_text(width)), "total": total,
            "from_index_only": false, "partial": partial, "groups": groups,
        }));
    }
    Ok(stats_reply(by, counts, top, false, partial))
}

fn stats_reply(
    by: &str,
    counts: HashMap<String, u64>,
    top: usize,
    indexed: bool,
    partial: bool,
) -> Value {
    let total: u64 = counts.values().sum();
    let mut ranked: Vec<_> = counts.into_iter().collect();
    ranked.sort_unstable_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.encode_utf16().cmp(b.0.encode_utf16()))
    });
    let groups: Vec<_> = ranked
        .into_iter()
        .take(top)
        .map(|(key, count)| json!({"key": key, "count": count}))
        .collect();
    json!({
        "group_by": by, "total": total, "from_index_only": indexed, "partial": partial, "groups": groups,
    })
}

/// Counts by event or severity from footers and block summaries, when they state exactly what a scan would count.
fn index_counts(
    snapshot: &Snapshot,
    cursor: &Cursor,
    group: &Group<'_>,
) -> Option<HashMap<String, u64>> {
    let scope = &cursor.scope;
    let events = group.by_event();
    let unfiltered = super::query::Predicate::parse(&scope.filter).is_ok_and(|p| p.unfiltered());
    if !unfiltered
        || scope.since.is_some()
        || scope.until.is_some()
        || !(events || group.by_level())
    {
        return None;
    }
    let mut counts: HashMap<String, u64> = HashMap::new();
    let mut add = |key: String, count: u64| *counts.entry(key).or_default() += count;
    // A record without an event name counts as "(none)". One with an empty name cannot be told apart here.
    let mut add_events = |named: &mut dyn Iterator<Item = (&str, u64)>, records: u64| {
        let mut left = records;
        for (name, count) in named {
            if name.is_empty() {
                return None;
            }
            left = left.checked_sub(count)?;
            add(name.to_owned(), count);
        }
        if left != 0 {
            add("(none)".into(), left);
        }
        Some(())
    };
    let mut levels = [0u64; 25];
    for segment in &snapshot.segments {
        if let Some(totals) = segment.totals() {
            if events {
                let mut named = totals
                    .names
                    .events
                    .iter()
                    .zip(&totals.events)
                    .map(|((_, name), &count)| (name.as_str(), count));
                add_events(&mut named, totals.levels.iter().sum())?;
            }
            for (sum, count) in levels.iter_mut().zip(totals.levels) {
                *sum += count;
            }
            continue;
        }
        for block in segment.blocks.iter().filter(|block| block.kind == 3) {
            let BlockNames::Counted { events: named, .. } = &block.names else {
                return None;
            };
            if events {
                let mut named = named
                    .iter()
                    .map(|((_, name), &count)| (name.as_str(), u64::from(count)));
                add_events(&mut named, u64::from(block.count))?;
            }
            for (sum, count) in levels.iter_mut().zip(block.levels) {
                *sum += u64::from(count);
            }
        }
    }
    if !events {
        for (level, count) in levels.into_iter().enumerate().filter(|(_, n)| *n != 0) {
            add(super::wire::severity_text(level as u8), count);
        }
    }
    Some(counts)
}

pub fn duration_text(nanos: i64) -> String {
    let seconds = nanos / 1_000_000_000;
    let days = seconds / 86400;
    let hours = seconds / 3600 % 24;
    let minutes = seconds / 60 % 60;
    let seconds = seconds % 60;
    let ticks = nanos / 100 % 10_000_000;
    let mut text = format!("{hours:02}:{minutes:02}:{seconds:02}");
    if days > 0 {
        text = format!("{days}.{text}");
    }
    if ticks != 0 {
        text.push_str(&format!(".{ticks:07}"));
    }
    text
}

pub async fn export(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    Query(args): Query<SearchQuery>,
) -> ApiResult<Response> {
    let token = server.auth.require(&headers, READ)?;
    let ns = token.namespace(args.ns.as_deref())?.to_owned();
    let previous = args
        .cursor
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|raw| server.verify(&ns, &token.id, raw))
        .transpose()?;
    let reference = previous
        .as_ref()
        .map_or_else(now_nanos, |cursor| cursor.reference_time);
    let descending = match args.order.as_deref() {
        None | Some("") | Some("asc") => false,
        Some("desc") => true,
        _ => return Err(ApiError::invalid("invalid export order")),
    };
    let scope = Scope {
        since: parse_time(args.since.as_deref(), reference)?,
        until: parse_time(args.until.as_deref(), reference)?,
        descending,
        filter: args.filter,
        redact: args.redact.unwrap_or(true),
    };
    if previous
        .as_ref()
        .is_some_and(|cursor| cursor.scope != scope)
    {
        return Err(ApiError::invalid("cursor does not match this query"));
    }
    let permits = server.read_slots(&token).await?;
    let limit = args.limit.unwrap_or(10_000).clamp(1, 10_000);
    let timeout = Duration::from_millis(args.timeout_ms.unwrap_or(10_000).clamp(1, 60_000));
    spawn_blocking(move || {
        let _permits = permits;
        let namespace = server.open(&ns, false)?;
        let snapshot = namespace.snapshot();
        let cursor = previous.unwrap_or_else(|| Cursor {
            scope,
            watermark: snapshot.last,
            after: if descending { u64::MAX } else { 0 },
            expiration: now_nanos().saturating_add(3_600_000_000_000),
            reference_time: reference,
        });
        let mut export =
            super::exchange::Export::new(&namespace.store_id).map_err(ApiError::storage)?;
        let mut last = 0;
        let mut count = 0;
        let mut truncated = false;
        let stats = walk(&snapshot, &cursor, timeout, |block, row, segment| {
            if count == limit {
                truncated = true;
                return Ok(false);
            }
            export.write(block, row, segment)?;
            count += 1;
            last = row.sequence;
            Ok(true)
        })?;
        let mut response = (
            [(header::CONTENT_TYPE, "application/x-ndjson")],
            export.content,
        )
            .into_response();
        let headers = response.headers_mut();
        headers.insert("latticelog-records", count.to_string().parse().unwrap());
        headers.insert("latticelog-partial", flag(stats.partial.is_some()));
        headers.insert("latticelog-truncated", flag(truncated));
        if truncated {
            let cursor = server.sign(
                &ns,
                &token.id,
                &Cursor {
                    after: last,
                    ..cursor
                },
            );
            headers.insert("latticelog-next-cursor", cursor.parse().unwrap());
        }
        Ok(response)
    })
    .await
    .map_err(ApiError::storage)?
}

pub fn flag(value: bool) -> HeaderValue {
    HeaderValue::from_static(if value { "true" } else { "false" })
}
