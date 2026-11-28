use llog_scan::{Filter, Scanner, Summary};
use std::env;
use std::io;
use std::path::PathBuf;
use std::sync::Barrier;
use std::thread;
use std::time::Instant;

type Error = Box<dyn std::error::Error + Send + Sync>;

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Error> {
    let mut args = env::args_os().skip(1).peekable();
    let indexed = args.next_if(|arg| arg == "--indexed").is_some();
    let usage = "usage: llog-scan [--indexed] <min-level 0..24> <since-ns|-> <until-ns|-> <iterations> <workers> <sealed.llog>...";
    let mut next = || {
        args.next()
            .and_then(|arg| arg.into_string().ok())
            .ok_or(usage)
    };
    let min_severity: u8 = next()?.parse()?;
    let since = optional_time(&next()?)?;
    let until = optional_time(&next()?)?;
    let iterations: usize = next()?.parse()?;
    let workers: usize = next()?.parse()?;
    let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
    if min_severity > 24 || !(1..=64).contains(&workers) || iterations < workers || paths.is_empty()
    {
        return Err(usage.into());
    }

    let filter = Filter {
        min_severity,
        since,
        until,
    };
    let barrier = Barrier::new(workers);
    let samples = thread::scope(|scope| {
        let paths = &paths;
        let barrier = &barrier;
        let threads: Vec<_> = (0..workers)
            .map(|worker| {
                scope.spawn(move || {
                    scan_worker(worker, workers, iterations, paths, filter, barrier, indexed)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| -> Error { "scan worker panicked".into() })?
            })
            .collect::<Result<Vec<_>, Error>>()
    })?;
    let expected = samples[0][0].2;
    let start = samples
        .iter()
        .flatten()
        .map(|sample| sample.0)
        .min()
        .unwrap();
    let end = samples
        .iter()
        .flatten()
        .map(|sample| sample.1)
        .max()
        .unwrap();
    let mut times = Vec::with_capacity(iterations);
    for (start, end, result) in samples.into_iter().flatten() {
        if result != expected {
            return Err("scan results changed between iterations".into());
        }
        times.push((end - start).as_secs_f64() * 1e3);
    }
    times.sort_unstable_by(f64::total_cmp);
    let rate = iterations as f64 / (end - start).as_secs_f64();
    println!(
        "{{\"engine\":\"rust\",\"indexed\":{indexed},\"scanned\":{},\"matched\":{},\"digest\":\"{:016x}\",\"iterations\":{},\"workers\":{},\"p50_ms\":{:.3},\"p99_ms\":{:.3},\"scanned_per_sec\":{:.0},\"queries_per_sec\":{rate:.1},\"blocks_scanned\":{},\"blocks_pruned\":{},\"segments_pruned\":{}}}",
        expected.scanned,
        expected.matched,
        expected.digest,
        iterations,
        workers,
        percentile(&times, 50),
        percentile(&times, 99),
        rate * expected.scanned as f64,
        expected.blocks_scanned,
        expected.blocks_pruned,
        expected.segments_pruned
    );
    Ok(())
}

fn optional_time(arg: &str) -> Result<Option<i64>, Error> {
    Ok(if arg == "-" { None } else { Some(arg.parse()?) })
}

type Sample = (Instant, Instant, Summary);

fn scan_worker(
    worker: usize,
    workers: usize,
    iterations: usize,
    paths: &[PathBuf],
    filter: Filter,
    barrier: &Barrier,
    indexed: bool,
) -> Result<Vec<Sample>, Error> {
    let mut scanner = Scanner::default();
    let mut scan = || {
        let mut result = Summary::default();
        for path in paths {
            let path_error = |error: io::Error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            };
            if indexed {
                let stats = scanner
                    .scan_indexed(path, filter, |event| result.add(event))
                    .map_err(path_error)?;
                result.scanned += stats.records;
                result.blocks_scanned += stats.blocks;
                result.blocks_pruned += stats.blocks_pruned;
                result.segments_pruned += u64::from(stats.segment_pruned);
            } else {
                result.scanned += scanner
                    .scan(path, filter, |event| result.add(event))
                    .map_err(path_error)?;
            }
        }
        Ok::<_, io::Error>(result)
    };
    let warmup = scan().and_then(|_| scan());
    barrier.wait();
    warmup?;
    let mut samples = Vec::new();
    for _ in (worker..iterations).step_by(workers) {
        let start = Instant::now();
        let summary = scan()?;
        samples.push((start, Instant::now(), summary));
    }
    Ok(samples)
}

fn percentile(times: &[f64], percent: usize) -> f64 {
    times[(times.len() * percent).div_ceil(100) - 1]
}
