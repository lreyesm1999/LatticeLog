using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Net.Security;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text.Json;
using LatticeLog;
using LatticeLog.Ingest;
using LatticeLog.Storage;
using LatticeLog.Storage.Format;

internal static class MixedSearchBench
{
    private const int SeedCount = 25_000;
    private const int BatchSize = 500;
    private const int DefaultBatchesPerSecond = 20;
    private const int Readers = 4;
    private const int SearchesPerSecond = 40;
    private const int Window = 500;
    private const int PageSize = 25;
    private const long Epoch = 1_763_000_000_000_000_000L;
    private const string Ns = "orders";
    private const string Producer = "0123456789abcdef0123456789abcdef";
    private static readonly string[] Families = ["sealed-level", "live-level", "sealed-level", "event-service"];
    private static readonly ContextSnapshot Resource = new(ContextKind.Resource, null, [new("service.name", Ns)], null);
    private static readonly EventField[] MixedFields = [new("ordinal", ValueKind.Int64), new("quantity", ValueKind.Int64),
        new("region", ValueKind.String)];
    private static readonly EventDescriptor OrderFailed = new(1, "order.failed", 1, Severity.Error,
        "Order {ordinal} failed in {region}", MixedFields);
    private static readonly EventDescriptor OrderPlaced = new(2, "order.placed", 1, Severity.Info,
        "Order {ordinal} placed in {region}", MixedFields);

    public static StoreWriterOptions StoreOptions => new()
    {
        MinFreeDiskBytes = 0,
        SegmentMaxBytes = 512 * 1024,
        SegmentMaxAge = TimeSpan.FromSeconds(5),
        Segment = new SegmentWriterOptions { Codec = CodecId.Contextual, Compression = Compression.Deflate },
    };

    private readonly record struct SearchSample(double Ms, bool Rust, bool Unsealed, long RecordsDecoded,
        long ActiveBlocksPruned, bool ActiveIndexed, double ScheduleLagMs = 0);
    private readonly record struct Page(SearchSample Sample, string? Cursor, long First, long Last);
    private readonly record struct MemorySample(int Second, double MiB);

    public static async Task<int> Run(string[] args)
    {
        if (args.Length == 0 || !int.TryParse(args[0], NumberStyles.None, CultureInfo.InvariantCulture, out var seconds)
            || seconds is < 8 or > 180)
            return Usage();

        string? library = null;
        string? rustServer = null;
        var activeIndex = true;
        var schemas = false;
        var batchesPerSecond = DefaultBatchesPerSecond;
        for (var i = 1; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--no-active-block-index": activeIndex = false; break;
                case "--schemas": schemas = true; break;
                case "--rust-server" when i + 1 < args.Length && rustServer is null: rustServer = args[++i]; break;
                case "--batches-per-second" when i + 1 < args.Length:
                    if (!int.TryParse(args[++i], NumberStyles.None, CultureInfo.InvariantCulture, out batchesPerSecond)
                        || batchesPerSecond is < 1 or > 600)
                        return Usage();
                    break;
                default:
                    if (library is not null || args[i].StartsWith("--", StringComparison.Ordinal))
                        return Usage();
                    library = args[i];
                    break;
            }
        }
        if (seconds * batchesPerSecond > 36_000 || rustServer is not null && (library is not null || !activeIndex))
            return Usage();

        static int Usage()
        {
            Console.Error.WriteLine("usage: search-mixed <seconds 8..180> [rust-library | --rust-server <path>] [--batches-per-second <1..600>] [--schemas] [--no-active-block-index], up to 36000 batches");
            return 1;
        }

        var data = Directory.CreateTempSubdirectory("latticelog-mixed-");
        try
        {
            await Run(data.FullName, seconds, library, activeIndex, rustServer, batchesPerSecond, schemas);
            return 0;
        }
        finally { data.Delete(recursive: true); }
    }

    public static async Task<int> VerifyRustPilot(string executable)
    {
        var data = Directory.CreateTempSubdirectory("latticelog-pilot-verify-");
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(60));
        var ct = stop.Token;
        try
        {
            var store = Path.Combine(data.FullName, "ns", Ns);
            using (var seed = StoreWriter.Open(store, StoreOptions))
                seed.WriteBatch(Records(0, SeedCount, localFirst: 1));
            var firstBatch = Encode(SeedCount, BatchSize, 1);
            var nextBatch = Encode(SeedCount + 250, BatchSize, 251);
            await using (var pilot = await Start(executable))
            using (var http = Client(pilot))
            {
                var writer = new IngestClient(http, pilot.Address, HttpBenchServer.Token, Ns);
                await RequireAck(writer, firstBatch, BatchSize, BatchSize, SeedCount + BatchSize);
                var page = await ReadPage(http, SeedCount + BatchSize, false, null, 0, ct);
                if (!page.Sample.ActiveIndexed)
                    throw new InvalidOperationException("The pilot did not search the active segment.");
                var changedCursor = (page.Cursor![0] == 'A' ? "B" : "A") + page.Cursor[1..];
                using var tampered = await http.GetAsync(SearchPath(SeedCount + BatchSize, false, changedCursor), ct);
                if (tampered.StatusCode != System.Net.HttpStatusCode.BadRequest)
                    throw new InvalidOperationException("The pilot accepted a modified cursor.");
                var gap = await writer.SendAsync(Encode(SeedCount + 501, 1, 502), AckLevel.FsyncConfirmed, ct);
                if (gap.Outcome != SendOutcome.SequenceGap || gap.CommittedThrough != BatchSize)
                    throw new InvalidOperationException("The pilot accepted an unacknowledged sequence gap.");
                pilot.Process.Kill();
                await pilot.Process.WaitForExitAsync(ct);
            }
            var active = Directory.EnumerateFiles(Path.Combine(store, "segments"), "*.llog").Order().Last();
            await using (var stream = new FileStream(active, FileMode.Append))
                await stream.WriteAsync(new byte[11], ct);
            await using (var pilot = await Start(executable))
            using (var http = Client(pilot))
            {
                var writer = new IngestClient(http, pilot.Address, HttpBenchServer.Token, Ns);
                await RequireAck(writer, firstBatch, BatchSize, 0, 0);
                await RequireAck(writer, nextBatch, 750, 250, SeedCount + 750);
                var page = await ReadPage(http, SeedCount + 750, false, null, 0, ct);
                await ReadPage(http, SeedCount + 750, false, page.Cursor, 1, ct);
            }
            await using (var managed = await Start(null))
            using (var http = Client(managed))
            {
                var writer = new IngestClient(http, managed.Address, HttpBenchServer.Token, Ns);
                await RequireAck(writer, nextBatch, 750, 0, 0);
                var page = await ReadPage(http, SeedCount + 750, true, null, 0, ct);
                await ReadPage(http, SeedCount + 750, true, page.Cursor, 1, ct);
            }
            await VerifyRustSchemas(executable, Path.Combine(data.FullName, "schema-store"), ct);
            await VerifyNativeNamespaces(executable, Path.Combine(data.FullName, "token-store"), ct);
            await VerifyNativeReplication(executable, Path.Combine(data.FullName, "replication"), ct);
            await VerifyNativeTls(executable, Path.Combine(data.FullName, "tls"), ct);
            Console.WriteLine("Rust verified across forced restart, storage rewrites, schemas, query parity, scoped tokens, replication, HTTPS, and .NET reopen.");
            return 0;
        }
        finally { data.Delete(recursive: true); }

        Task<HttpBenchServer> Start(string? native) => HttpBenchServer.Start(data.FullName, Readers + 1, null,
            mixed: true, rustServer: native, pilotNamespace: Ns);

        static byte[] Encode(int previous, int count, int first) =>
            IngestProtocol.EncodeBatch(Producer, Records(previous, count, first), gzip: true, encoding: IngestProtocol.EncodingLlog);

        async Task RequireAck(IngestClient writer, byte[] body, ulong committed, long stored, ulong serverLast)
        {
            var reply = await writer.SendAsync(body, AckLevel.FsyncConfirmed, ct);
            if (reply.Outcome != SendOutcome.Acknowledged || reply.Ack is not { Ack: AckLevel.FsyncConfirmed } ack
                || ack.CommittedThrough != committed || ack.ServerSeqLast != serverLast || ack.Stored != stored)
                throw new InvalidOperationException($"Unexpected replay ACK: {reply.Outcome} {reply.Ack} {reply.Error}");
        }
    }

    private static HttpClient Client(HttpBenchServer server)
    {
        var client = new HttpClient { BaseAddress = server.Address, Timeout = TimeSpan.FromSeconds(10) };
        client.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", HttpBenchServer.Token);
        return client;
    }

    private static async Task VerifyRustSchemas(string executable, string data, CancellationToken ct)
    {
        const string template = "{label} x{quantity} in {elapsed} / {routing} / {metadata} {{ }} {unknown:format}";
        var v1 = new EventDescriptor(71, "order.schema", 1, Severity.Info, "v1 " + template,
            [
                new("label", ValueKind.String), new("quantity", ValueKind.Int64),
                new("routing", ValueKind.String, Sensitivity.Secret, "internal routing value"),
                new("elapsed", ValueKind.Duration), new("metadata", ValueKind.Map),
            ], "original revision");
        var v2 = v1 with
        {
            Version = 2,
            MessageTemplate = "v2 " + template,
            Description = "reordered revision",
            Fields = [v1.Fields[1] with { Kind = ValueKind.UInt64 }, v1.Fields[0], .. v1.Fields.Skip(2)],
        };
        var v3 = v2 with { Version = 3, MessageTemplate = "v3 " + template, Description = "new revision in an active segment" };
        var expected = new[] { v1, v2, v1, v2, v2, v1, v3 };
        var records = expected.Select((schema, i) => Make(i + 1, schema)).ToArray();
        var store = Path.Combine(data, "ns", Ns);
        var rawStore = StoreOptions with { Segment = StoreOptions.Segment with { Codec = CodecId.Raw } };
        using (var seed = StoreWriter.Open(store, rawStore))
            seed.WriteBatch(records[..2]);
        var first = Encode(records[2..4], 1);
        var second = Encode(records[4..], 3);

        JsonElement active, unredacted;
        string[] filters = [
            "(severity >= INFO AND attr.quantity IN (-7, 19, 'oversized')) AND EXISTS(ctx.service.name)",
            "attr.missing != 0",
            "attr.missing IS NULL",
            "attributes.metadata CONTAINS 'WESt' OR event = 'a''b'",
            "\u0060event_id\u0060 IS NULL AND event_id = 71 AND NOT (seq < 4)",
            "trace_id = 'AB000000000000000000000000000001' AND span_id = '0000000000000002'",
            "operation_id = 'checkout' AND parent_operation_id = 'root' AND correlation_id = 'order-1'",
            "exception.message STARTSWITH 'ASYNC'",
            "text CONTAINS 'downstream'",
            $"time >= {Time(2)} AND time <= '{UnixTime.FormatRfc3339(Time(5))}'",
        ];
        var queryPages = new List<JsonElement>();
        var evidencePaths = new[]
        {
            "/v1/overview", "/v1/error-groups", "/v1/context",
            "/v1/events/4/related", "/v1/traces/ab000000000000000000000000000001",
        };
        var evidenceDocuments = new List<JsonElement>();
        await using (var native = await Start(executable))
        using (var http = Client(native))
        {
            if ((await ReadEvents(http)).GetArrayLength() != 2)
                throw new InvalidOperationException("Rust could not search the managed schema catalog.");
            var writer = new IngestClient(http, native.Address, HttpBenchServer.Token, Ns);
            await Send(writer, first, committed: 2, stored: 2, last: 4);
            await Send(writer, second, committed: 5, stored: 3, last: 7);
            active = await ReadEvents(http);
            unredacted = await ReadEvents(http, redact: false);
            foreach (var filter in filters)
                queryPages.Add(await ReadEvents(http, filter: filter));
            foreach (var path in evidencePaths)
                evidenceDocuments.Add(await ReadEvidence(http, path));
            if (active.GetArrayLength() != expected.Length || unredacted.GetArrayLength() != expected.Length)
                throw new InvalidOperationException("Search omitted a schema-backed record.");
            for (var i = 0; i < expected.Length; i++)
            {
                var hidden = active[i];
                var shown = unredacted[i];
                var attrs = hidden.GetProperty("attributes");
                if (hidden.GetProperty("event_id").GetUInt32() != 71 || hidden.GetProperty("event").GetString() != "order.schema"
                    || attrs.GetProperty("routing").GetString() != "[REDACTED]"
                    || !hidden.GetProperty("message").GetString()!.Contains(" / [REDACTED] / ", StringComparison.Ordinal)
                    || !hidden.GetProperty("message").GetString()!.StartsWith($"v{expected[i].Version} ", StringComparison.Ordinal)
                    || shown.GetProperty("attributes").GetProperty("routing").GetString() != "test-routing"
                    || !shown.GetProperty("message").GetString()!.Contains(" / test-routing / ", StringComparison.Ordinal))
                    throw new InvalidOperationException($"Schema projection or redaction diverged at record {i + 1}.");
            }
            native.Process.Kill();
            await native.Process.WaitForExitAsync(ct);
        }
        await using (var reopened = await Start(executable))
        using (var http = Client(reopened))
        {
            var writer = new IngestClient(http, reopened.Address, HttpBenchServer.Token, Ns);
            await Send(writer, second, committed: 5, stored: 0, last: 0);
            if (!JsonElement.DeepEquals(active, await ReadEvents(http)))
                throw new InvalidOperationException("Restart changed schema-backed search results.");
        }
        var report = new ScanReport();
        var decoded = StoreReader.Open(store).ReadAll(report).ToArray();
        if (!report.IsClean || decoded.Length != records.Length)
            throw new InvalidOperationException("The managed reader reported a damaged schema store.");
        for (var i = 0; i < expected.Length; i++)
        {
            if (decoded[i].Event != expected[i] || !decoded[i].Attributes.SequenceEqual(records[i].Attributes)
                || decoded[i].EventId != records[i].EventId || decoded[i].EventName != records[i].EventName)
                throw new InvalidOperationException($"Stored schema, attributes, or explicit overrides diverged at record {i + 1}.");
        }
        await using (var managed = await Start(null))
        using (var http = Client(managed))
        {
            if (!JsonElement.DeepEquals(active, await ReadEvents(http))
                || !JsonElement.DeepEquals(unredacted, await ReadEvents(http, redact: false)))
                throw new InvalidOperationException("Rust and .NET schema-backed HTTP results diverged.");
            for (var i = 0; i < filters.Length; i++)
                if (!JsonElement.DeepEquals(queryPages[i], await ReadEvents(http, filter: filters[i])))
                    throw new InvalidOperationException($"Native query results diverged for '{filters[i]}'.");
            for (var i = 0; i < evidencePaths.Length; i++)
            {
                var native = evidenceDocuments[i];
                var reference = await ReadEvidence(http, evidencePaths[i]);
                foreach (var key in new[] { "kind", "groups", "timeline", "relations" })
                    if (native.TryGetProperty(key, out var actual) != reference.TryGetProperty(key, out var expectedField)
                        || actual.ValueKind != JsonValueKind.Undefined && !JsonElement.DeepEquals(actual, expectedField))
                        throw new InvalidOperationException($"Native evidence '{evidencePaths[i]}' diverged on '{key}'.");
            }
        }

        Task<HttpBenchServer> Start(string? native) => HttpBenchServer.Start(data, Readers + 1, null,
            mixed: true, rustServer: native, pilotNamespace: Ns);

        async Task<JsonElement> ReadEvents(HttpClient http, bool redact = true,
            string filter = "event = 'order.schema' AND service = 'orders'")
        {
            using var response = await http.GetAsync($"/v1/search?ns={Ns}&where={Uri.EscapeDataString(filter)}&order=asc&redact={redact.ToString().ToLowerInvariant()}", ct);
            response.EnsureSuccessStatusCode();
            using var doc = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct));
            return doc.RootElement.GetProperty("events").Clone();
        }

        async Task<JsonElement> ReadEvidence(HttpClient http, string path)
        {
            using var response = await http.GetAsync(path + "?ns=" + Ns, ct);
            response.EnsureSuccessStatusCode();
            using var doc = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct));
            return doc.RootElement.Clone();
        }

        async Task Send(IngestClient writer, byte[] body, ulong committed, int stored, ulong last)
        {
            var reply = await writer.SendAsync(body, AckLevel.FsyncConfirmed, ct);
            if (reply.Ack is not { Ack: AckLevel.FsyncConfirmed } ack || ack.CommittedThrough != committed
                || ack.Stored != stored || ack.ServerSeqLast != last)
                throw new InvalidOperationException($"Unexpected schema ingest ACK {reply}.");
        }

        static byte[] Encode(LogRecord[] records, int first)
        {
            for (var i = 0; i < records.Length; i++) records[i].Sequence = (ulong)(first + i);
            return IngestProtocol.EncodeBatch(Producer, records, gzip: true, encoding: IngestProtocol.EncodingLlog);
        }

        static LogRecord Make(int sequence, EventDescriptor schema)
        {
            var quantity = schema.Version == 1 ? Value.From(-7L)
                : sequence == 4 ? Value.From("oversized") : Value.From(19UL);
            LogAttribute[] tail = [
                new("routing", "test-routing"), new("elapsed", Value.FromDuration(27)),
                new("metadata", Value.From(new LogAttribute[] { new("zone", "west"), new("password", "test-nested") })),
            ];
            LogAttribute[] attrs = schema.Version == 1 || sequence == 5
                ? [new("label", "book"), new("quantity", quantity), .. tail]
                : [new("quantity", quantity), new("label", "book"), .. tail];
            return new LogRecord
            {
                Sequence = (ulong)sequence,
                TimestampUnixNanos = Time(sequence),
                Severity = sequence is 4 or 6 ? Severity.Error : Severity.Info,
                Event = schema,
                Context = Resource,
                Attributes = attrs,
                EventId = sequence == 4 ? 999u : 0u,
                EventName = sequence == 4 ? "explicit.override" : null,
                TraceId = sequence == 3 ? default : new TraceId(0xab00000000000000UL, 1),
                SpanId = sequence == 3 ? default : new SpanId(sequence is 2 or 6 ? 2UL : 1UL),
                TraceFlags = 1,
                OperationId = "checkout",
                ParentOperationId = "root",
                CorrelationId = "order-1",
                Exception = sequence % 2 == 0 ? new ExceptionInfo("OrderError", "async failed", "stack",
                    [new ExceptionInfo("WorkerError", "downstream", null, [])]) : null,
            };
        }
    }

    private static async Task VerifyNativeNamespaces(string executable, string data, CancellationToken ct)
    {
        Directory.CreateDirectory(data);
        var config = Path.Combine(data, "tokens.json");
        const string north = "acme/north", south = "acme/south";
        const string ingest = "native-test-ingest", read = "native-test-read", ops = "native-test-ops", rotated = "native-test-rotated";
        var backups = Path.Combine(data, "backups");
        var archive = Path.Combine(data, "ns", "acme~archive");
        var rewrite = Path.Combine(data, "ns", "acme~rewrite");
        using (var seed = StoreWriter.Open(archive, StoreOptions))
            seed.WriteBatch(Records(0, 1, 1));
        using (var seed = StoreWriter.Open(archive, StoreOptions))
            seed.WriteBatch(Records(1, 1, 1));
        LatticeLog.Storage.Manifest.Append(archive, new System.Text.Json.Nodes.JsonObject
        { ["op"] = "segment_deleted", ["id"] = 1UL });
        await File.WriteAllTextAsync(Path.Combine(archive, "INGEST-CHECKPOINT.json"), JsonSerializer.Serialize(new
        {
            store_id = StoreWriter.ReadStoreFile(archive).StoreId,
            store_seq = "2",
            cursors = new Dictionary<string, string> { [Producer] = "1" },
        }), ct);
        foreach (var ordinal in new[] { 0, 1 })
        {
            using var seed = StoreWriter.Open(rewrite, StoreOptions);
            seed.WriteBatch(Records(ordinal, 1, 1, schemas: true));
        }
        await WriteTokens(read);
        string cursor;
        await using (var server = await Start())
        using (var client = Client(server))
        {
            await AssertStatus(client, "/v1/namespaces", null, 401);
            await AssertStatus(client, "/v1/search", read, 404);
            await AssertStatus(client, "/v1/search?ns=" + south, read, 403);
            await AssertStatus(client, "/v1/search?ns=" + north, ingest, 403);
            var body = IngestProtocol.EncodeBatch(Producer, Records(0, 3, 1), gzip: true, encoding: IngestProtocol.EncodingLlog);
            var writer = new IngestClient(client, server.Address, ingest);
            var saved = await writer.SendAsync(body, AckLevel.FsyncConfirmed, ct);
            if (saved.Ack is not { Stored: 3, ServerSeqFirst: 1, ServerSeqLast: 3 })
                throw new InvalidOperationException("The token's default namespace did not accept ingest.");
            var adminWriter = new IngestClient(client, server.Address, ops, south);
            var jsonlRecords = Records(0, 3, 1);
            jsonlRecords[0].SetBody(Value.From(new LogAttribute[] {
                new("dual", Value.From(ulong.MaxValue)), new("dual", Value.From(12.3400m)),
                new("text", Value.From("invalid UTF-16 \uD800")),
            }));
            var jsonl = IngestProtocol.EncodeBatch(Producer, jsonlRecords, gzip: true, encoding: IngestProtocol.EncodingJsonl);
            saved = await adminWriter.SendAsync(jsonl, AckLevel.FsyncConfirmed, ct);
            if (saved.Ack is not { ServerSeqFirst: 1 })
                throw new InvalidOperationException("Namespace sequence and producer state was shared.");
            var listing = await ReadJson(client, "/v1/namespaces", read);
            if (listing.GetProperty("namespaces").EnumerateArray().Select(v => v.GetString()).Single() != north)
                throw new InvalidOperationException("The list leaked a namespace.");
            var page = await ReadJson(client, "/v1/search?limit=1&since=700d", read);
            cursor = page.GetProperty("coverage").GetProperty("next_cursor").GetString()!;
            await AssertStatus(client, "/v1/search?ns=" + north + "&since=700d&cursor=" + cursor, ops, 400);
            using var verify = new HttpRequestMessage(HttpMethod.Post, "/v1/admin/verify?ns=" + north);
            verify.Headers.Authorization = new AuthenticationHeaderValue("Bearer", ops);
            using var verified = await client.SendAsync(verify, ct);
            verified.EnsureSuccessStatusCode();
            using var report = JsonDocument.Parse(await verified.Content.ReadAsByteArrayAsync(ct));
            if (!report.RootElement.GetProperty("ok").GetBoolean() || report.RootElement.GetProperty("records").GetInt64() != 3)
                throw new InvalidOperationException("Native live verification did not cover the committed blocks.");
            await AssertStatus(client, "/metrics", read, 401);
            await AssertStatus(client, "/metrics", ops, 200);
            var stats = await ReadJson(client, "/v1/stats?by=service&where=attr.ordinal%20%3E%200", read);
            if (stats.GetProperty("total").GetInt64() != 3 || stats.GetProperty("groups")[0].GetProperty("key").GetString() != "orders")
                throw new InvalidOperationException("Native aggregation diverged.");
            using var export = new HttpRequestMessage(HttpMethod.Get, "/v1/export?limit=1&ns=" + south);
            export.Headers.Authorization = new AuthenticationHeaderValue("Bearer", ops);
            using var exported = await client.SendAsync(export, ct);
            exported.EnsureSuccessStatusCode();
            if (!exported.Headers.TryGetValues("LatticeLog-Next-Cursor", out _))
                throw new InvalidOperationException("Native export did not paginate.");
            using var text = new StringReader(await exported.Content.ReadAsStringAsync(ct));
            var roundTrip = new LatticeLog.Storage.Json.JsonlExchangeReader().Read(text).Single().Body.AsMap();
            if (roundTrip.Length != 3 || roundTrip[0].Value.AsUInt64() != ulong.MaxValue
                || roundTrip[1].Value.AsDecimal() != 12.3400m || roundTrip[2].Value.AsString() != "invalid UTF-16 \uD800")
                throw new InvalidOperationException("Native JSONL export changed lossless values.");
            var schema = await ReadJson(client, "/v1/schema?ns=" + north, read);
            if (schema.GetProperty("format").GetString() != "latticelog.evidence.v1")
                throw new InvalidOperationException("Native schema evidence response has the wrong format.");
            var oneEvent = await ReadJson(client, "/v1/events/1?ns=" + north, read);
            if (oneEvent.GetProperty("event").GetProperty("attributes").GetProperty("ordinal").GetInt64() != 1)
                throw new InvalidOperationException("Native single-event lookup diverged.");
            var archived = await ReadJson(client, "/v1/search?ns=acme/archive", ops);
            if (archived.GetProperty("events").GetArrayLength() != 1
                || archived.GetProperty("events")[0].GetProperty("attributes").GetProperty("ordinal").GetInt64() != 2)
                throw new InvalidOperationException("A retired segment reappeared in the native namespace.");
            using var backupRequest = new HttpRequestMessage(HttpMethod.Post, "/v1/admin/backup?ns=" + north);
            backupRequest.Headers.Authorization = new AuthenticationHeaderValue("Bearer", ops);
            using var backupReply = await client.SendAsync(backupRequest, ct);
            backupReply.EnsureSuccessStatusCode();
            using var backupDoc = JsonDocument.Parse(await backupReply.Content.ReadAsByteArrayAsync(ct));
            var copied = StoreReader.Open(Path.Combine(backups, "acme~north", backupDoc.RootElement.GetProperty("backup").GetString()!));
            if (!backupDoc.RootElement.GetProperty("verified").GetBoolean() || copied.ReadAll(new ScanReport()).Count() != 3)
                throw new InvalidOperationException("The managed reader could not reopen the native hot backup.");
            var planned = await Admin(client, "/v1/admin/retention?ns=acme/archive&max_age=1d&dry_run=true");
            if (planned.GetProperty("segments").GetInt32() != 1 || !File.Exists(StoreLayout.SegmentPath(archive, 2)))
                throw new InvalidOperationException("Retention planning removed or omitted a sealed segment.");
            var deleted = await Admin(client, "/v1/admin/retention?ns=acme/archive&max_age=1d");
            if (deleted.GetProperty("records").GetInt64() != 1 || File.Exists(StoreLayout.SegmentPath(archive, 2)))
                throw new InvalidOperationException("Native retention did not remove the planned segment.");
            var rewriteWriter = new IngestClient(client, server.Address, ops, "acme/rewrite");
            var rewritingData = Records(40, 3, 1, schemas: true);
            rewritingData[1].SetBody(Value.From("fixture-selected-for-erasure"));
            var rewritingBatch = IngestProtocol.EncodeBatch(Producer, rewritingData, gzip: true, encoding: IngestProtocol.EncodingLlog);
            if ((await rewriteWriter.SendAsync(rewritingBatch, AckLevel.FsyncConfirmed, ct)).Ack is not { ServerSeqFirst: 3, Stored: 3 })
                throw new InvalidOperationException("Unexpected initial rewrite fixture state.");
            var compacted = await Admin(client, "/v1/admin/compact?ns=acme/rewrite");
            if (compacted.GetProperty("compactions")[0].GetProperty("records").GetInt64() != 2)
                throw new InvalidOperationException("Compaction did not combine the two sealed segments.");
            var erased = await Admin(client, "/v1/admin/erase?ns=acme/rewrite&where=attr.ordinal%20%3D%2042");
            if (erased.GetProperty("records").GetInt64() != 1 || erased.GetProperty("segments_rewritten").GetInt32() != 1
                || File.Exists(StoreLayout.SegmentPath(rewrite, 3)))
                throw new InvalidOperationException("Erasure did not rewrite and retire its source segment.");
            if ((await rewriteWriter.SendAsync(rewritingBatch, AckLevel.FsyncConfirmed, ct)).Ack is not { Stored: 0, CommittedThrough: 3 })
                throw new InvalidOperationException("An erased record was accepted again.");
            using var ui = await client.GetAsync("/ui", ct);
            if (!ui.Headers.TryGetValues("Content-Security-Policy", out _) || !ui.Headers.TryGetValues("X-Content-Type-Options", out _))
                throw new InvalidOperationException("Native UI security headers are missing.");
            await WriteTokens(rotated);
            await Task.Delay(1100, ct);
            await AssertStatus(client, "/v1/namespaces", read, 401);
            await AssertStatus(client, "/v1/namespaces", rotated, 200);
        }
        await File.AppendAllTextAsync(Path.Combine(rewrite, "MANIFEST.jsonl"), "a torn manifest entry", ct);
        await using (var restarted = await Start())
        using (var client = Client(restarted))
        {
            var page = await ReadJson(client, "/v1/search?limit=1&since=700d&cursor=" + cursor, rotated);
            var next = page.GetProperty("events")[0].GetProperty("ref").GetString();
            if (next is null || !next.EndsWith("/2", StringComparison.Ordinal))
                throw new InvalidOperationException("A native cursor did not survive rotation and restart under the same token ID.");
            var found = await ReadJson(client, "/v1/search?ns=acme/rewrite&order=asc", ops);
            if (found.GetProperty("events").GetArrayLength() != 4)
                throw new InvalidOperationException("A torn manifest tail hid committed rewritten records.");
        }
        if (!Directory.EnumerateFiles(Path.Combine(data, "audit"), "audit-*.jsonl").Any())
            throw new InvalidOperationException("The audit queue did not persist events.");
        var southStore = StoreReader.Open(Path.Combine(data, "ns", "acme~south"));
        var stored = southStore.ReadAll(new ScanReport()).First().Body.AsMap();
        if (stored.Length != 3 || stored[0].Value.AsUInt64() != ulong.MaxValue || stored[1].Value.AsDecimal() != 12.3400m
            || stored[2].Value.AsString() != "invalid UTF-16 \uD800")
            throw new InvalidOperationException("JSONL ingest changed lossless values when .NET reopened the store.");
        var rewriteReport = new ScanReport();
        var remaining = StoreReader.Open(rewrite).ReadAll(rewriteReport).ToArray();
        if (!rewriteReport.IsClean || !remaining.Select(r => r.Sequence).SequenceEqual(new ulong[] { 1, 2, 3, 5 })
            || remaining.Any(r => r.Event is null) || remaining.Any(r => r.Body.AsString() == "fixture-selected-for-erasure"))
            throw new InvalidOperationException(".NET could not recover the rewritten records and stable sequences.");

        Task<HttpBenchServer> Start() => HttpBenchServer.Start(data, 5, null, rustServer: executable, tokenFile: config,
            backupDirectory: backups);

        Task WriteTokens(string readSecret)
        {
            static string Hash(string secret) => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(secret))).ToLowerInvariant();
            return File.WriteAllTextAsync(config, JsonSerializer.Serialize(new
            {
                tokens = new[]
            {
                new { id = "writer", sha256 = Hash(ingest), namespaces = new[] { north }, scopes = new[] { "ingest" } },
                new { id = "reader", sha256 = Hash(readSecret), namespaces = new[] { north }, scopes = new[] { "read" } },
                new { id = "ops", sha256 = Hash(ops), namespaces = new[] { "*" }, scopes = new[] { "read", "ingest", "admin" } },
            }
            }), ct);
        }

        async Task AssertStatus(HttpClient client, string path, string? bearer, int expected)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, path);
            request.Headers.Authorization = bearer is null ? null : new AuthenticationHeaderValue("Bearer", bearer);
            using var response = await client.SendAsync(request, ct);
            if ((int)response.StatusCode != expected)
                throw new InvalidOperationException($"Expected {expected} for {path}, got {(int)response.StatusCode}: {await response.Content.ReadAsStringAsync(ct)}");
        }

        async Task<JsonElement> ReadJson(HttpClient client, string path, string token)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, path);
            request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
            using var response = await client.SendAsync(request, ct);
            response.EnsureSuccessStatusCode();
            using var doc = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct));
            return doc.RootElement.Clone();
        }

        async Task<JsonElement> Admin(HttpClient client, string path)
        {
            using var request = new HttpRequestMessage(HttpMethod.Post, path);
            request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", ops);
            using var response = await client.SendAsync(request, ct);
            var text = await response.Content.ReadAsStringAsync(ct);
            if (!response.IsSuccessStatusCode)
                throw new InvalidOperationException($"Admin {path} failed with {(int)response.StatusCode}: {text}");
            using var doc = JsonDocument.Parse(text);
            return doc.RootElement.Clone();
        }
    }

    private static async Task VerifyNativeReplication(string executable, string data, CancellationToken ct)
    {
        Directory.CreateDirectory(data);
        var config = Path.Combine(data, "tokens.json");
        var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(HttpBenchServer.Token)));
        await File.WriteAllTextAsync(config, JsonSerializer.Serialize(new
        {
            tokens = new[]
        {
            new { id = "replica", sha256 = hash, namespaces = new[] { "*" }, scopes = new[] { "ingest", "read", "admin" } },
        }
        }), ct);
        var sourcePath = Path.Combine(data, "primary");
        var replicaPath = Path.Combine(data, "secondary");
        var body = IngestProtocol.EncodeBatch(Producer, Records(0, 5, 1, schemas: true),
            gzip: true, encoding: IngestProtocol.EncodingLlog);
        await using (var target = await Start(replicaPath))
        using (var targetClient = Client(target))
        {
            await using (var primary = await Start(sourcePath, target.Address))
            using (var primaryClient = Client(primary))
            {
                var writer = new IngestClient(primaryClient, primary.Address, HttpBenchServer.Token, Ns);
                var result = await writer.SendAsync(body, AckLevel.FsyncConfirmed, ct);
                if (result.Ack is not { Stored: 5 })
                    throw new InvalidOperationException("Native primary could not accept the replication fixture.");
                var deadline = Stopwatch.StartNew();
                while (true)
                {
                    using var response = await primaryClient.GetAsync("/v1/health", ct);
                    using var health = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct));
                    if (health.RootElement.TryGetProperty("replication", out var all) && all.TryGetProperty(Ns, out var status)
                        && status.GetProperty("replicated_through").GetString() == "5")
                        break;
                    if (deadline.Elapsed > TimeSpan.FromSeconds(8))
                        throw new InvalidOperationException("Native replica never acknowledged the fixture: " + health.RootElement);
                    await Task.Delay(50, ct);
                }
            }
            await RequireDuplicate(target, targetClient);
            target.Process.Kill();
            await target.Process.WaitForExitAsync(ct);
        }
        await using (var target = await Start(replicaPath))
        using (var client = Client(target))
            await RequireDuplicate(target, client);
        var report = new ScanReport();
        var records = StoreReader.Open(Path.Combine(replicaPath, "ns", Ns)).ReadAll(report).ToArray();
        if (!report.IsClean || records.Length != 5 || records.Any(r => r.Event is null))
            throw new InvalidOperationException(".NET could not read the replicated, schema-backed records.");

        Task<HttpBenchServer> Start(string path, Uri? target = null) =>
            HttpBenchServer.Start(path, 5, null, rustServer: executable, tokenFile: config, replica: target);
        async Task RequireDuplicate(HttpBenchServer server, HttpClient client)
        {
            var writer = new IngestClient(client, server.Address, HttpBenchServer.Token, Ns);
            var result = await writer.SendAsync(body, AckLevel.FsyncConfirmed, ct);
            if (result.Ack is not { Stored: 0, Ack: AckLevel.FsyncConfirmed, CommittedThrough: 5 })
                throw new InvalidOperationException("Native replica did not deduplicate the original producer: " + result);
        }
    }

    private static async Task VerifyNativeTls(string executable, string data, CancellationToken ct)
    {
        Directory.CreateDirectory(data);
        var config = Path.Combine(data, "tokens.json");
        var hash = Convert.ToHexStringLower(SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(HttpBenchServer.Token)));
        await File.WriteAllTextAsync(config, JsonSerializer.Serialize(new
        {
            tokens = new[] {
            new { id = "tls", sha256 = hash, scopes = new[] { "ingest", "read" }, namespaces = new[] { Ns } } }
        }), ct);
        using var rsa = RSA.Create(2048);
        var request = new CertificateRequest("CN=localhost", rsa, HashAlgorithmName.SHA256, RSASignaturePadding.Pkcs1);
        var san = new SubjectAlternativeNameBuilder();
        san.AddDnsName("localhost");
        san.AddIpAddress(IPAddress.Loopback);
        request.CertificateExtensions.Add(san.Build());
        request.CertificateExtensions.Add(new X509EnhancedKeyUsageExtension(new OidCollection { new("1.3.6.1.5.5.7.3.1") }, false));
        using var certificate = request.CreateSelfSigned(DateTimeOffset.UtcNow.AddMinutes(-1), DateTimeOffset.UtcNow.AddDays(1));
        string password = Convert.ToHexString(RandomNumberGenerator.GetBytes(16));
        string pfx = Path.Combine(data, "server.pfx");
        await File.WriteAllBytesAsync(pfx, certificate.Export(X509ContentType.Pkcs12, password), ct);
        await using var server = await HttpBenchServer.Start(data, 5, null, rustServer: executable, tokenFile: config,
            certificate: (pfx, password));
        if (server.Address.Scheme != Uri.UriSchemeHttps)
            throw new InvalidOperationException("The native listener did not use HTTPS.");
        using var untrusted = new HttpClient { BaseAddress = server.Address };
        try
        {
            using var response = await untrusted.GetAsync("/v1/health", ct);
            throw new InvalidOperationException("The native listener was trusted without its test root.");
        }
        catch (HttpRequestException error) when (error.HttpRequestError == HttpRequestError.SecureConnectionError) { }

        using var handler = new HttpClientHandler
        {
            ServerCertificateCustomValidationCallback = (_, presented, chain, errors) =>
            {
                if (presented is null || chain is null
                    || (errors & ~SslPolicyErrors.RemoteCertificateChainErrors) != SslPolicyErrors.None)
                    return false;
                chain.ChainPolicy.TrustMode = X509ChainTrustMode.CustomRootTrust;
                chain.ChainPolicy.CustomTrustStore.Add(certificate);
                chain.ChainPolicy.RevocationMode = X509RevocationMode.NoCheck;
                return chain.Build(presented);
            },
        };
        using var http = new HttpClient(handler) { BaseAddress = server.Address };
        http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", HttpBenchServer.Token);
        using var healthy = await http.GetAsync("/v1/health", ct);
        healthy.EnsureSuccessStatusCode();
        var writer = new IngestClient(http, server.Address, HttpBenchServer.Token, Ns);
        var payload = IngestProtocol.EncodeBatch(Producer, Records(0, 5_000, localFirst: 1), gzip: true,
            encoding: IngestProtocol.EncodingLlog);
        var result = await writer.SendAsync(payload, AckLevel.FsyncConfirmed, ct);
        if (result.Outcome != SendOutcome.Acknowledged || result.Ack is not
            { Ack: AckLevel.FsyncConfirmed, CommittedThrough: 5_000, Stored: 5_000 })
            throw new InvalidOperationException($"The native HTTPS listener did not confirm the split batch: {result}");
        using var found = await http.GetAsync("/v1/search?ns=orders&limit=1&order=desc", ct);
        found.EnsureSuccessStatusCode();
        using var search = JsonDocument.Parse(await found.Content.ReadAsByteArrayAsync(ct));
        if (search.RootElement.GetProperty("events")[0].GetProperty("ref").GetString() is not { } reference
            || !reference.EndsWith("/5000", StringComparison.Ordinal))
            throw new InvalidOperationException("The native HTTPS listener missed the final record of the split batch.");
    }

    private static async Task Run(string data, int seconds, string? library, bool activeIndex, string? rustServer, int batchesPerSecond, bool schemas)
    {
        var store = Path.Combine(data, "ns", Ns);
        using (var seed = StoreWriter.Open(store, StoreOptions))
            seed.WriteBatch(Records(0, SeedCount, localFirst: 1, schemas));
        var totalBatches = seconds * batchesPerSecond;
        var bodies = new byte[totalBatches][];
        for (var i = 0; i < bodies.Length; i++)
        {
            bodies[i] = IngestProtocol.EncodeBatch(Producer, Records(SeedCount + i * BatchSize, BatchSize, i * BatchSize + 1, schemas),
                gzip: true, encoding: IngestProtocol.EncodingLlog);
            if (bodies[i][5] != IngestProtocol.EncodingLlog)
                throw new InvalidOperationException("Expected binary ingestion envelopes.");
        }

        var samples = new SearchSample[seconds * SearchesPerSecond];
        var acks = new double[totalBatches];
        var memory = new List<MemorySample>();
        var probes = new List<object>();
        var committed = 0;
        string report;
        await using (var server = await HttpBenchServer.Start(data, Readers + 1, library, mixed: true,
            activeIndex: activeIndex, rustServer: rustServer, pilotNamespace: Ns))
        using (var stop = new CancellationTokenSource(TimeSpan.FromSeconds(seconds + 40)))
        using (var http = new HttpClient { BaseAddress = server.Address, Timeout = TimeSpan.FromSeconds(20) })
        {
            http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", HttpBenchServer.Token);
            var token = stop.Token;
            for (var i = 0; i < 12; i++) await ReadPage(http, SeedCount - 500, false, null, 0, token);
            var ingest = new IngestClient(http, server.Address, HttpBenchServer.Token, Ns);
            var started = Stopwatch.GetTimestamp();
            double ingestedAt = 0;
            double readAt = 0;

            async Task Schedule(double due)
            {
                var wait = due - Stopwatch.GetElapsedTime(started).TotalSeconds;
                if (wait > 0) await Task.Delay(TimeSpan.FromSeconds(wait), token);
            }

            async Task WaitCommitted(int batch)
            {
                while (Volatile.Read(ref committed) < batch)
                    await Task.Delay(2, token);
            }

            async Task Guard(Func<Task> task)
            {
                try { await task(); }
                catch { await stop.CancelAsync(); throw; }
            }

            async Task Writer()
            {
                for (var i = 0; i < bodies.Length; i++)
                {
                    await Schedule(i / (double)batchesPerSecond);
                    var start = Stopwatch.GetTimestamp();
                    var reply = await ingest.SendAsync(bodies[i], AckLevel.FsyncConfirmed, token);
                    acks[i] = Stopwatch.GetElapsedTime(start).TotalMilliseconds;
                    var end = (ulong)(i + 1) * BatchSize;
                    if (reply.Outcome != SendOutcome.Acknowledged || reply.Ack is not { Ack: AckLevel.FsyncConfirmed } ack
                        || ack.CommittedThrough != end || ack.ServerSeqLast != SeedCount + end || ack.Stored != BatchSize)
                        throw new InvalidOperationException($"Unexpected ingest ACK at batch {i + 1}: {reply.Outcome} {reply.Error}");
                    Volatile.Write(ref committed, i + 1);
                }
                ingestedAt = Stopwatch.GetElapsedTime(started).TotalSeconds;
            }

            async Task Read(int worker)
            {
                for (var i = worker; i < samples.Length; i += Readers)
                {
                    var due = i / (double)SearchesPerSecond;
                    await Schedule(due);
                    var family = Families[i % Families.Length];
                    var cutoff = SeedCount - 500;
                    if (family == "live-level")
                    {
                        // Compare identical committed prefixes even if the producer is briefly delayed.
                        var batch = Math.Max(1, i * batchesPerSecond / SearchesPerSecond - 2);
                        await WaitCommitted(batch);
                        cutoff = SeedCount + batch * BatchSize;
                    }
                    var lag = Math.Max(0, Stopwatch.GetElapsedTime(started).TotalSeconds - due) * 1_000;
                    var page = await ReadPage(http, cutoff, family == "event-service", null, 0, token);
                    samples[i] = page.Sample with { ScheduleLagMs = lag };
                }
            }

            async Task ReadAll()
            {
                await Task.WhenAll(Enumerable.Range(0, Readers).Select(Read));
                readAt = Stopwatch.GetElapsedTime(started).TotalSeconds;
            }

            async Task Inspect()
            {
                for (var step = 1; step <= 3; step++)
                {
                    var batch = totalBatches * step / 4;
                    await WaitCommitted(batch);
                    var sealedCount = await SealedSegments(http, token);
                    var history = await CheckPages(SeedCount - 500);
                    var live = await CheckPages(SeedCount + batch * BatchSize);
                    probes.Add(new { batch, sealed_segments = sealedCount, history, live });
                }

                async Task<object> CheckPages(int cutoff)
                {
                    var first = await ReadPage(http, cutoff, false, null, 0, token);
                    var second = await ReadPage(http, cutoff, false, first.Cursor, 1, token);
                    return new
                    {
                        first = first.First,
                        page_one_end = first.Last,
                        page_two_start = second.First,
                        last = second.Last,
                        first_rust = first.Sample.Rust,
                        second_rust = second.Sample.Rust
                    };
                }
            }

            async Task Memory()
            {
                for (var second = 1; second < seconds; second++)
                {
                    await Schedule(second);
                    server.Process.Refresh();
                    memory.Add(new(second, server.Process.WorkingSet64 / 1048576.0));
                }
            }

            await Task.WhenAll(Guard(Writer), Guard(Inspect), Guard(Memory), Guard(ReadAll));
            server.Process.Refresh();
            var peak = server.Process.PeakWorkingSet64 / 1048576.0;
            var sealedBeforeShutdown = await SealedSegments(http, token);
            if (sealedBeforeShutdown < 2) throw new InvalidOperationException("No segment rotated during mixed load.");
            var rustQueries = samples.Count(s => s.Rust);
            var families = Enumerable.Range(0, samples.Length).GroupBy(i => Families[i % Families.Length])
                .ToDictionary(g => g.Key, g =>
                {
                    var group = g.Select(i => samples[i]).ToArray();
                    var times = group.Select(s => s.Ms).ToArray();
                    return new
                    {
                        requests = group.Length,
                        rust = group.Count(s => s.Rust),
                        unsealed = group.Count(s => s.Unsealed),
                        active_indexed = group.Count(s => s.ActiveIndexed),
                        active_blocks_pruned = group.Sum(s => s.ActiveBlocksPruned),
                        p99_ms = Percentile(times, 0.99),
                        decoded_p50 = (long)Percentile(group.Select(s => (double)s.RecordsDecoded).ToArray(), 0.5)
                    };
                }, StringComparer.Ordinal);
            var queryTimes = samples.Select(q => q.Ms).ToArray();
            var interval = Math.Max(2, seconds / 3);
            report = JsonSerializer.Serialize(new
            {
                backend = rustServer is not null ? "rust-server" : library is null ? "dotnet" : "rust",
                active_index = activeIndex,
                schemas,
                seconds,
                target_records_per_sec = batchesPerSecond * BatchSize,
                records = totalBatches * BatchSize,
                ingest_seconds = ingestedAt,
                records_per_sec = totalBatches * BatchSize / ingestedAt,
                ack_p99_ms = Percentile(acks, 0.99),
                queries = samples.Length,
                queries_per_sec = samples.Length / readAt,
                search_p50_ms = Percentile(queryTimes, 0.50),
                search_p99_ms = Percentile(queryTimes, 0.99),
                search_scheduled_p99_ms = Percentile(samples.Select(s => s.Ms + s.ScheduleLagMs).ToArray(), 0.99),
                rust_queries = rustQueries,
                active_index_queries = samples.Count(s => s.ActiveIndexed),
                active_blocks_pruned = samples.Sum(s => s.ActiveBlocksPruned),
                families,
                sealed_before_shutdown = sealedBeforeShutdown,
                server_peak_mib = peak,
                server_first_third_p50_mib = Percentile(memory.Take(interval).Select(x => x.MiB).ToArray(), 0.5),
                server_last_third_p50_mib = Percentile(memory.TakeLast(interval).Select(x => x.MiB).ToArray(), 0.5),
                memory,
                probes,
            });
        }
        var snapshot = StoreReader.Open(store);
        var count = snapshot.Indexes.Values.Sum(index => index?.RecordCount ?? 0);
        if (count != SeedCount + totalBatches * BatchSize || snapshot.Indexes.Values.Any(index => index is null))
            throw new InvalidOperationException("Unexpected final sealed store count.");
        Console.WriteLine(report);
    }

    private static async Task<Page> ReadPage(HttpClient http, int cutoff, bool eventService, string? cursor, int page, CancellationToken ct)
    {
        var query = SearchPath(cutoff, eventService, cursor);
        var start = Stopwatch.GetTimestamp();
        using var response = await http.GetAsync(query, HttpCompletionOption.ResponseHeadersRead, ct);
        response.EnsureSuccessStatusCode();
        var bytes = await response.Content.ReadAsByteArrayAsync(ct);
        var elapsed = Stopwatch.GetElapsedTime(start).TotalMilliseconds;
        var rust = response.Headers.TryGetValues("LatticeLog-Search-Backend", out var backend) && backend.Single() == "rust";
        using var json = JsonDocument.Parse(bytes);
        var coverage = json.RootElement.GetProperty("coverage");
        var events = json.RootElement.GetProperty("events");
        if (coverage.GetProperty("partial_results").GetBoolean() || coverage.GetProperty("storage_issues").GetInt64() != 0
            || !coverage.TryGetProperty("next_cursor", out var next) || !coverage.GetProperty("truncated").GetBoolean()
            || events.GetArrayLength() != PageSize)
            throw new InvalidOperationException($"Unexpected search coverage at {cutoff}, page {page}: {coverage}");

        var expected = cutoff - cutoff % 5 - page * PageSize * 5;
        var first = expected;
        foreach (var row in events.EnumerateArray())
        {
            var reference = row.GetProperty("ref").GetString()!;
            if (!long.TryParse(reference.AsSpan(reference.LastIndexOf('/') + 1), CultureInfo.InvariantCulture, out var sequence)
                || sequence != expected || row.GetProperty("attributes").GetProperty("ordinal").GetInt64() != expected
                || row.GetProperty("time").GetString() != UnixTime.FormatRfc3339(Time(expected))
                || row.GetProperty("severity").GetString() != "ERROR" || row.GetProperty("service").GetString() != Ns
                || row.GetProperty("event").GetString() != "order.failed" || row.GetProperty("body").GetString() != Body(expected))
                throw new InvalidOperationException($"Search diverged at {cutoff}, page {page}, expected record {expected}.");
            expected -= 5;
        }
        var stats = json.RootElement.GetProperty("stats");
        return new(new(elapsed, rust, coverage.GetProperty("includes_unsealed_segments").GetBoolean(),
            stats.GetProperty("records_decoded").GetInt64(), stats.GetProperty("active_blocks_pruned").GetInt64(),
            stats.GetProperty("active_segments_indexed").GetInt64() > 0), next.GetString(), first, expected + 5);
    }

    private static string SearchPath(int cutoff, bool eventService, string? cursor)
    {
        var filter = eventService ? "event = 'order.failed' AND service = 'orders'" : "level >= ERROR";
        var since = Uri.EscapeDataString(UnixTime.FormatRfc3339(Time(cutoff - Window + 1)));
        var until = Uri.EscapeDataString(UnixTime.FormatRfc3339(Time(cutoff)));
        return $"/v1/search?ns={Ns}&since={since}&until={until}&order=desc&limit={PageSize}&where={Uri.EscapeDataString(filter)}"
            + (cursor is null ? "" : "&cursor=" + Uri.EscapeDataString(cursor));
    }

    private static async Task<int> SealedSegments(HttpClient client, CancellationToken ct)
    {
        using var response = await client.GetAsync("/v1/catalog?ns=" + Ns, ct);
        response.EnsureSuccessStatusCode();
        using var doc = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct));
        return doc.RootElement.GetProperty("segments").EnumerateArray().Count(e => e.GetProperty("sealed").GetBoolean());
    }

    private static List<LogRecord> Records(int previous, int count, int localFirst, bool schemas = false)
    {
        var records = new List<LogRecord>(count);
        for (var i = 0; i < count; i++)
        {
            var ordinal = previous + i + 1;
            var error = ordinal % 5 == 0;
            var record = new LogRecord
            {
                Sequence = (ulong)(localFirst + i),
                TimestampUnixNanos = Time(ordinal),
                EventName = error ? "order.failed" : "order.placed",
                Severity = error ? Severity.Error : Severity.Info,
                Context = Resource,
                Attributes = [new("ordinal", ordinal), new("quantity", ordinal % 7), new("region", "americas")],
            };
            if (schemas)
            {
                record.Event = error ? OrderFailed : OrderPlaced;
                record.EventName = null;
            }
            record.SetBody(Value.From(Body(ordinal)));
            records.Add(record);
        }
        return records;
    }

    private static long Time(long sequence) => Epoch + sequence * 1_000_000;
    private static string Body(long sequence) => FormattableString.Invariant($"Processed order {sequence} through the checkout and inventory queue. This benchmark message carries the order sequence for validation.");

    private static double Percentile(double[] values, double percentile)
    {
        Array.Sort(values);
        return values[(int)Math.Ceiling(values.Length * percentile) - 1];
    }
}
