//! Producer for scripts/benchmark-ingest.py. Run the harness to time and verify delivery.

use latticelog::{Ack, Level, Options, ServerOptions};
use serde_json::json;
use std::env;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn now_ns() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [spool, endpoint, producer, records, rate, start, ack, linger] = args.as_slice() else {
        return Err("expected spool, endpoint, producer, records, rate, start, ack, linger".into());
    };
    let records: u64 = records.parse()?;
    let rate: u64 = rate.parse()?;
    let start: u64 = start.parse()?;
    let producer: u64 = producer.parse()?;
    let ack = match ack.as_str() {
        "fsync" => Ack::Fsync,
        "os" => Ack::Os,
        _ => return Err("expected fsync or os acknowledgement".into()),
    };
    let server = ServerOptions::new(endpoint, env::var("LATTICE_BENCH_TOKEN")?)
        .namespace("bench/ingest")
        .ack(ack)
        .linger(Duration::from_millis(linger.parse()?));
    let log = latticelog::open(spool, Options::new("orders").server(server))?;
    let begins = Instant::now() + Duration::from_nanos(start.saturating_sub(now_ns()));
    std::thread::sleep(begins.saturating_duration_since(Instant::now()));
    let first_emit_ns = now_ns();
    let mut deadline_lag_ns = Vec::new();
    for index in 0..records {
        let offset = index.saturating_mul(1_000_000_000).checked_div(rate).unwrap_or(0);
        let probe = index % 64 == 0;
        if rate != 0 && index % 32 == 0 {
            std::thread::sleep((begins + Duration::from_nanos(offset)).saturating_duration_since(Instant::now()));
        }
        if probe && rate != 0 {
            deadline_lag_ns.push(begins.elapsed().as_nanos().saturating_sub(u128::from(offset)));
        }
        let level = if index % 37 == 0 { Level::Error } else { Level::Info };
        let mut event = log
            .log(level, "order processed")
            .event(if probe { "bench_probe" } else { "order_processed" })
            .attr("producer", producer)
            .attr("order_id", index)
            .attr("amount", 19.99)
            .attr("region", "us-east");
        if probe {
            event = event.attr("scheduled_ns", start + offset);
        }
        event.emit();
    }
    let last_emit_ns = now_ns();
    let shipped = log.flush_shipped(Duration::from_secs(45));
    let confirmed_ns = now_ns();
    let stats = log.stats();
    log.close();
    deadline_lag_ns.sort_unstable();
    let schedule_p99 = deadline_lag_ns.get(deadline_lag_ns.len().saturating_mul(99) / 100);
    println!(
        "{}",
        json!({
            "producer": producer, "records": records, "first_emit_ns": first_emit_ns,
            "last_emit_ns": last_emit_ns, "confirmed_ns": confirmed_ns,
            "schedule_p99_ns": schedule_p99,
            "written": stats.written, "committed": stats.committed_through,
            "dropped_saturation": stats.dropped_saturation, "dropped_write_error": stats.dropped_write_error,
            "dropped_spool_full": stats.dropped_spool_full, "dropped_after_close": stats.dropped_after_close,
            "batches": stats.batches_shipped, "retries": stats.ship_retries, "shipping_error": stats.ship_error,
            "shipped": shipped,
        })
    );
    Ok(())
}
