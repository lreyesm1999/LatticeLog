using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using LatticeLog.Query;
using LatticeLog.Storage;

internal static class ScanBench
{
    private readonly record struct Summary(ulong Scanned, ulong Matched, ulong Digest,
        long BlocksScanned = 0, long BlocksPruned = 0, int SegmentsPruned = 0);
    private readonly record struct Sample(long Start, long End, Summary Summary);

    public static async Task<int> Run(string[] args)
    {
        var indexed = args.Length > 0 && args[0] == "--indexed";
        if (indexed) args = args[1..];
        if (args.Length < 6 || !byte.TryParse(args[0], out var minLevel) || minLevel > 24
            || !TryTime(args[1], out var since) || !TryTime(args[2], out var until)
            || !int.TryParse(args[3], out var iterations) || !int.TryParse(args[4], out var workers)
            || workers is < 1 or > 64 || iterations < workers || (indexed && args.Length != 6))
        {
            Console.Error.WriteLine("usage: scan [--indexed] <min-level 0..24> <since-ns|-> <until-ns|-> <iterations> <workers> <sealed.llog>... (indexed: <store>)");
            return 1;
        }

        var paths = args[5..];
        var query = indexed ? new QueryRequest
        {
            Where = FormattableString.Invariant($"level >= {minLevel}"),
            SinceUnixNanos = since,
            UntilUnixNanos = until,
            Limit = QueryRequest.MaxLimit,
        } : null;
        using var barrier = new Barrier(workers);
        var tasks = Enumerable.Range(0, workers).Select(worker =>
            Task.Factory.StartNew(() => ScanWorker(worker), CancellationToken.None,
                TaskCreationOptions.LongRunning, TaskScheduler.Default)).ToArray();
        var samples = (await Task.WhenAll(tasks)).SelectMany(s => s).ToArray();
        var expected = samples[0].Summary;
        if (samples.Any(sample => sample.Summary != expected))
            throw new InvalidOperationException("Scan results changed between iterations.");

        var elapsed = Stopwatch.GetElapsedTime(samples.Min(s => s.Start), samples.Max(s => s.End)).TotalSeconds;
        var times = samples.Select(s => Stopwatch.GetElapsedTime(s.Start, s.End).TotalMilliseconds).Order().ToArray();
        Console.WriteLine(JsonSerializer.Serialize(new
        {
            engine = "dotnet",
            indexed,
            scanned = expected.Scanned,
            matched = expected.Matched,
            digest = expected.Digest.ToString("x16", CultureInfo.InvariantCulture),
            iterations,
            workers,
            p50_ms = Percentile(times, 0.50),
            p99_ms = Percentile(times, 0.99),
            scanned_per_sec = iterations * (double)expected.Scanned / elapsed,
            queries_per_sec = iterations / elapsed,
            blocks_scanned = expected.BlocksScanned,
            blocks_pruned = expected.BlocksPruned,
            segments_pruned = expected.SegmentsPruned,
        }));
        return 0;

        List<Sample> ScanWorker(int worker)
        {
            try
            {
                RunScan();
                RunScan();
            }
            finally { barrier.SignalAndWait(); }

            var result = new List<Sample>();
            for (var i = worker; i < iterations; i += workers)
            {
                var start = Stopwatch.GetTimestamp();
                var summary = RunScan();
                result.Add(new(start, Stopwatch.GetTimestamp(), summary));
            }
            return result;
        }

        Summary RunScan() => query is null ? Scan(paths, minLevel, since, until) : ScanIndexed(paths[0], query);
    }

    private static Summary ScanIndexed(string store, QueryRequest query)
    {
        var engine = QueryEngine.Open(store);
        if (engine.Store.ManifestProblems.Count > 0
            || engine.Store.SegmentIds.Any(id => engine.Store.Indexes.GetValueOrDefault(id) is null))
            throw new InvalidDataException("The indexed benchmark expects a sealed store without manifest problems.");
        var result = engine.Execute(query);
        if (result.Truncated || result.Partial)
            throw new InvalidDataException("Indexed benchmark needs complete results. Use a narrower filter for more than 10,000 hits.");
        ulong digest = 0xcbf29ce484222325;
        foreach (var hit in result.Hits)
        {
            var record = hit.Record;
            digest = Mix(Mix(Mix(digest, record.Sequence), unchecked((ulong)record.TimestampUnixNanos)), (byte)record.Severity);
        }
        return new((ulong)result.Stats.RecordsDecoded, (ulong)result.Hits.Count, digest, result.Stats.BlocksScanned,
            result.Stats.BlocksPruned, result.Stats.SegmentsPruned.Values.Sum());
    }

    private static Summary Scan(string[] paths, byte minLevel, long? since, long? until)
    {
        ulong scanned = 0, matched = 0, digest = 0xcbf29ce484222325;
        var report = new ScanReport();
        foreach (var path in paths)
        {
            using var reader = SegmentReader.Open(path);
            if (!reader.IsSealed || reader.FooterError is not null)
                throw new InvalidDataException($"{path}: scan expects a valid sealed segment.");
            foreach (var block in reader.ReadBlocks(report))
                foreach (var record in block.Records)
                {
                    scanned++;
                    var level = (byte)record.Severity;
                    var time = record.TimestampUnixNanos;
                    if (level < minLevel || time < since || time > until) continue;
                    matched++;
                    digest = Mix(Mix(Mix(digest, record.Sequence), unchecked((ulong)time)), level);
                }
        }
        if (!report.IsClean)
            throw new InvalidDataException("Scan found storage issues.");
        return new(scanned, matched, digest);
    }

    private static ulong Mix(ulong hash, ulong value) => unchecked((hash ^ value) * 0x100000001b3);
    private static double Percentile(double[] samples, double p) => samples[(int)Math.Ceiling(p * samples.Length) - 1];

    private static bool TryTime(string arg, out long? timestamp)
    {
        timestamp = null;
        if (arg == "-") return true;
        if (!long.TryParse(arg, NumberStyles.Integer, CultureInfo.InvariantCulture, out var value)) return false;
        timestamp = value;
        return true;
    }
}
