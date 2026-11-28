using System.Diagnostics;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

internal static class HttpSearchBench
{
    public static async Task<int> Run(string[] args)
    {
        if (args.Length is < 4 or > 5 || !args[1].StartsWith("/v1/search?", StringComparison.Ordinal)
            || !int.TryParse(args[2], out var iterations) || !int.TryParse(args[3], out var clients)
            || clients is < 1 or > 32 || iterations < clients)
        {
            Console.Error.WriteLine("usage: search-http <server-data> </v1/search?params> <iterations> <clients> [rust-library]");
            return 1;
        }
        var rust = args.Length == 5;
        await using var server = await HttpBenchServer.Start(args[0], clients, rust ? args[4] : null);
        using var client = new HttpClient { BaseAddress = server.Address, Timeout = TimeSpan.FromSeconds(30) };
        client.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", HttpBenchServer.Token);

        async Task<byte[]> Request()
        {
            using var reply = await client.GetAsync(args[1], HttpCompletionOption.ResponseHeadersRead);
            reply.EnsureSuccessStatusCode();
            if (rust && (!reply.Headers.TryGetValues("LatticeLog-Search-Backend", out var values) || values.Single() != "rust"))
                throw new InvalidOperationException("The benchmark request did not use Rust projection.");
            return await reply.Content.ReadAsByteArrayAsync();
        }

        var sample = await Request();
        await Task.WhenAll(Enumerable.Range(0, clients).Select(async _ =>
        {
            for (var i = 0; i < 8; i++) await Request();
        }));

        var times = new double[iterations];
        var start = Stopwatch.GetTimestamp();
        await Task.WhenAll(Enumerable.Range(0, clients).Select(async worker =>
        {
            for (var i = worker; i < iterations; i += clients)
            {
                var requestStart = Stopwatch.GetTimestamp();
                await Request();
                times[i] = Stopwatch.GetElapsedTime(requestStart).TotalMilliseconds;
            }
        }));
        var elapsed = Stopwatch.GetElapsedTime(start).TotalSeconds;
        server.Process.Refresh();
        var memory = server.Process.PeakWorkingSet64 / 1048576.0;
        Array.Sort(times);
        using var doc = JsonDocument.Parse(sample);
        var page = doc.RootElement.GetProperty("events");
        var coverage = doc.RootElement.GetProperty("coverage");
        var stats = doc.RootElement.GetProperty("stats");
        Console.WriteLine(JsonSerializer.Serialize(new
        {
            backend = rust ? "rust" : "dotnet",
            clients,
            iterations,
            returned = page.GetArrayLength(),
            truncated = coverage.GetProperty("truncated").GetBoolean(),
            partial = coverage.GetProperty("partial_results").GetBoolean(),
            has_cursor = coverage.TryGetProperty("next_cursor", out _),
            records_decoded = stats.GetProperty("records_decoded").GetInt64(),
            blocks_scanned = stats.GetProperty("blocks_scanned").GetInt64(),
            digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(page.GetRawText()))),
            body_bytes = sample.Length,
            requests_per_sec = iterations / elapsed,
            p50_ms = times[(int)Math.Ceiling(iterations * 0.50) - 1],
            p99_ms = times[(int)Math.Ceiling(iterations * 0.99) - 1],
            server_peak_mib = memory,
        }));
        return 0;
    }
}
