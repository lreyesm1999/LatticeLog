//! `latticelog demo <dir> [--orders N]`: a deterministic "orders" workload with typed events, operations, W3C trace
//! context and one injected incident, written into a new store. The getting-started guide, the README and CI
//! (scripts/check-examples.sh, the backup drill) use it, so its output must not change between runs.

use chrono::DateTime;
use serde_json::{Value, json};
use std::{fmt::Write as _, io::Cursor, path::Path, time::Instant};

use llog_scan::server::local::{self, Error};

const START_NANOS: i64 = 1_767_258_000_000_000_000; // 2026-01-01T09:00:00Z
const DEBUG: u8 = 5;
const INFO: u8 = 9;
const WARN: u8 = 13;
const ERROR: u8 = 17;

/// splitmix64: small, deterministic and the same on every platform.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `low..high`.
    fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low)
    }

    fn hex(&mut self, bytes: usize) -> String {
        let mut text = String::with_capacity(bytes * 2);
        while text.len() < bytes * 2 {
            let _ = write!(text, "{:016x}", self.next());
        }
        text.truncate(bytes * 2);
        text
    }

    fn uuid(&mut self) -> String {
        let h = self.hex(16);
        format!(
            "{}-{}-4{}-a{}-{}",
            &h[..8],
            &h[8..12],
            &h[13..16],
            &h[17..20],
            &h[20..]
        )
    }
}

/// Schemas: (ref, id, name, severity, template, fields as (name, kind, sensitivity)).
type Field = (&'static str, &'static str, Option<&'static str>);
type Schema = (i64, i64, &'static str, u8, &'static str, &'static [Field]);
const SCHEMAS: &[Schema] = &[
    (
        1,
        1001,
        "order.received",
        INFO,
        "Order {orderId}: {quantity} x product {productId} for {customer}",
        &[
            ("orderId", "Int64", None),
            ("productId", "Int64", None),
            ("quantity", "Int64", None),
            ("customer", "String", Some("Personal")),
        ],
    ),
    (
        2,
        1002,
        "inventory.stock.reserved",
        DEBUG,
        "Reserved {quantity} of {productId}",
        &[
            ("productId", "Int64", None),
            ("quantity", "Int64", None),
            ("reservationId", "Uuid", None),
            ("holdFor", "Duration", None),
        ],
    ),
    (
        3,
        1003,
        "inventory.stock.low",
        WARN,
        "Stock low for {productId}: {remaining} left",
        &[("productId", "Int64", None), ("remaining", "Int64", None)],
    ),
    (
        4,
        2101,
        "inventory.stock.timeout",
        ERROR,
        "Stock query for {productId} timed out after {elapsedMs} ms on {warehouse}",
        &[
            ("productId", "Int64", None),
            ("elapsedMs", "Int64", None),
            ("warehouse", "String", None),
        ],
    ),
    (
        5,
        1004,
        "payment.authorized",
        INFO,
        "Payment of {amount} {currency} authorized",
        &[
            ("orderId", "Int64", None),
            ("amount", "Decimal", None),
            ("currency", "String", None),
            ("maskedCard", "String", None),
        ],
    ),
    (
        6,
        1005,
        "order.completed",
        INFO,
        "Order {orderId} completed in {elapsedMs} ms",
        &[("orderId", "Int64", None), ("elapsedMs", "Int64", None)],
    ),
    (
        7,
        2102,
        "order.failed",
        ERROR,
        "Order {orderId} failed: {reason}",
        &[("orderId", "Int64", None), ("reason", "String", None)],
    ),
];

struct Writer {
    lines: String,
    seq: u64,
    nanos: i64,
}

impl Writer {
    fn line(&mut self, value: &Value) {
        self.lines.push_str(&value.to_string());
        self.lines.push('\n');
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        schema: i64,
        attributes: Value,
        trace: &str,
        span: &str,
        operation: &str,
        parent: Option<&str>,
        exception: Option<Value>,
    ) {
        self.seq += 1;
        self.nanos += 250_000 + (self.seq % 7) as i64 * 31_000;
        let severity = SCHEMAS.iter().find(|s| s.0 == schema).map_or(INFO, |s| s.3);
        let mut record = json!({
            "type": "record", "seq": self.seq.to_string(), "time": time(self.nanos), "severity_number": severity,
            "schema": schema, "attributes": attributes, "trace_id": trace, "span_id": span, "trace_flags": 1,
            "operation_id": operation, "context": 1,
        });
        if let Some(parent) = parent {
            record["parent_operation_id"] = json!(parent);
        }
        if let Some(exception) = exception {
            record["exception"] = exception;
        }
        self.line(&record);
    }
}

fn time(nanos: i64) -> String {
    DateTime::from_timestamp(
        nanos.div_euclid(1_000_000_000),
        nanos.rem_euclid(1_000_000_000) as u32,
    )
    .expect("demo times are in range")
    .format("%Y-%m-%dT%H:%M:%S%.9fZ")
    .to_string()
}

/// The workload as canonical `latticelog.jsonl` lines, and the trace id of the injected incident.
pub fn workload(orders: u64) -> (String, String) {
    let mut rnd = Random(42);
    let mut w = Writer {
        lines: String::new(),
        seq: 0,
        nanos: START_NANOS,
    };
    w.line(&json!({"type": "header", "format": "latticelog.jsonl", "version": 1}));
    for &(r, id, name, severity, template, fields) in SCHEMAS {
        let fields: Vec<Value> = fields
            .iter()
            .map(|&(name, kind, sensitivity)| match sensitivity {
                Some(s) => json!({"name": name, "kind": kind, "sensitivity": s}),
                None => json!({"name": name, "kind": kind}),
            })
            .collect();
        w.line(&json!({"type": "schema", "ref": r, "id": id, "name": name, "version": 1, "severity_number": severity,
                       "template": template, "fields": fields}));
    }
    w.line(&json!({"type": "context", "ref": 1, "kind": "Resource", "attributes": [
        ["service.name", "orders-api"], ["service.version", "1.4.2"], ["deployment.environment", "demo"]]}));

    let mut incident = String::new();
    for i in 0..orders {
        // About two orders a second: 2,000 orders span a quarter of an hour.
        w.nanos += 200_000_000 + rnd.range(0, 600_000_000) as i64;
        let trace = rnd.hex(16);
        let span = rnd.hex(8);
        let order_id = 10_000 + i as i64;
        let place = format!("order-{order_id}");
        let reserve = format!("reserve-{order_id}");
        let product = rnd.range(1, 200) as i64;
        let quantity = rnd.range(1, 5) as i64;
        let customer = format!("user-{}", rnd.range(1, 500));
        w.record(
            1,
            json!([
                ["orderId", order_id],
                ["productId", product],
                ["quantity", quantity],
                ["customer", customer]
            ]),
            &trace,
            &span,
            &place,
            None,
            None,
        );
        let inject = i == orders * 3 / 4;
        if inject || rnd.range(0, 400) == 0 {
            let elapsed = if inject {
                12_000
            } else {
                rnd.range(5_000, 9_000) as i64
            };
            w.record(
                4,
                json!([
                    ["productId", product],
                    ["elapsedMs", elapsed],
                    ["warehouse", "warehouse-eu-1"]
                ]),
                &trace,
                &span,
                &reserve,
                Some(&place),
                None,
            );
            let exception = json!({
                "type": "TimeoutError",
                "message": format!("Reservation for product {product} timed out"),
                "stack": "  at reserve_stock (inventory/client.rs:88)\n  at place_order (orders/api.rs:41)",
                "inner": [{"type": "ConnectionResetError", "message": "socket closed by peer"}],
            });
            w.record(
                7,
                json!([["orderId", order_id], ["reason", "STOCK_TIMEOUT"]]),
                &trace,
                &span,
                &place,
                None,
                Some(exception),
            );
            if inject {
                incident = trace;
            }
            continue;
        }
        if rnd.range(0, 50) == 0 {
            w.record(
                3,
                json!([
                    ["productId", product],
                    ["remaining", rnd.range(0, 3) as i64]
                ]),
                &trace,
                &span,
                &reserve,
                Some(&place),
                None,
            );
        }
        w.record(2, json!([["productId", product], ["quantity", quantity], ["reservationId", {"$uuid": rnd.uuid()}],
                           ["holdFor", {"$dur_ns": "900000000000"}]]), &trace, &span, &reserve, Some(&place), None);
        let cents = rnd.range(0, 20_000);
        w.record(5, json!([["orderId", order_id], ["amount", {"$dec": format!("{}.{:02}", cents / 100, cents % 100)}],
                           ["currency", "EUR"], ["maskedCard", "4111-xxxx"]]), &trace, &span, &place, None, None);
        w.record(
            6,
            json!([
                ["orderId", order_id],
                ["elapsedMs", rnd.range(20, 400) as i64]
            ]),
            &trace,
            &span,
            &place,
            None,
            None,
        );
    }
    (w.lines, incident)
}

pub fn run(dir: &Path, orders: u64) -> Result<String, Error> {
    if dir.join("segments").is_dir() && std::fs::read_dir(dir.join("segments"))?.next().is_some() {
        return Err(Error::usage(format!(
            "{} already holds a store: demo writes a new one",
            dir.display()
        )));
    }
    let started = Instant::now();
    let (lines, incident) = workload(orders);
    local::initialize(dir)?;
    let result = local::import_from(dir, &mut Cursor::new(lines.as_bytes()))?;
    let records = result["records"].as_u64().unwrap_or_default();
    let elapsed = started.elapsed().as_secs_f64();
    Ok(format!(
        "wrote {records} records in {:.0} ms ({:.0} rec/s), dropped=0\nstore: {}\nincident trace: {incident}\n",
        elapsed * 1000.0,
        records as f64 / elapsed.max(1e-9),
        dir.display()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn workload_is_deterministic_and_has_the_incident() {
        let (a, trace) = super::workload(200);
        let (b, _) = super::workload(200);
        assert_eq!(a, b);
        assert_eq!(trace.len(), 32);
        assert!(a.contains(&trace));
        assert!(a.lines().filter(|l| l.contains("\"schema\":7")).count() >= 1);
    }
}
