using System.Diagnostics;
using System.Globalization;
using LatticeLog.Server;

internal sealed class HttpBenchServer(Process process, Uri address) : IAsyncDisposable
{
    public const string Token = "llog-loopback-benchmark";
    public Uri Address { get; } = address;
    public Process Process { get; } = process;

    public static async Task<HttpBenchServer> Start(string data, int clients, string? rustLibrary, bool mixed = false,
        bool activeIndex = true, string? rustServer = null, string? pilotNamespace = null, string? tokenFile = null,
        string? backupDirectory = null, Uri? replica = null, (string Path, string Password)? certificate = null)
    {
        var path = Environment.ProcessPath ?? throw new InvalidOperationException("Cannot locate the benchmark executable.");
        var launch = new ProcessStartInfo(rustServer is null ? path : Path.GetFullPath(rustServer))
        {
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        if (rustServer is not null && tokenFile is not null)
        {
            foreach (var argument in new[] { "serve", "--data", Path.GetFullPath(data), "--tokens", Path.GetFullPath(tokenFile),
                "--listen", certificate is null ? "127.0.0.1:0" : "https://127.0.0.1:0",
                "--max-readers", clients.ToString(CultureInfo.InvariantCulture), "--stdin-shutdown" })
                launch.ArgumentList.Add(argument);
            if (certificate is { } identity)
            {
                launch.ArgumentList.Add("--cert");
                launch.ArgumentList.Add(Path.GetFullPath(identity.Path));
                launch.Environment["LATTICELOG_CERT_PASSWORD"] = identity.Password;
            }
            if (backupDirectory is not null)
            {
                launch.ArgumentList.Add("--backup-dir");
                launch.ArgumentList.Add(Path.GetFullPath(backupDirectory));
            }
            if (replica is not null)
            {
                launch.ArgumentList.Add("--replicate-to");
                launch.ArgumentList.Add(replica.AbsoluteUri);
                launch.Environment["LATTICELOG_REPLICA_TOKEN"] = Token;
            }
        }
        else if (rustServer is not null)
        {
            launch.ArgumentList.Add(Path.GetFullPath(data));
            launch.ArgumentList.Add(pilotNamespace ?? throw new ArgumentException("A Rust pilot namespace is required."));
            launch.ArgumentList.Add(clients.ToString(CultureInfo.InvariantCulture));
            launch.Environment["LATTICELOG_PILOT_TOKEN"] = Token;
        }
        else
        {
            if (string.Equals(Path.GetFileNameWithoutExtension(path), "dotnet", StringComparison.OrdinalIgnoreCase))
                launch.ArgumentList.Add(typeof(HttpBenchServer).Assembly.Location);
            launch.ArgumentList.Add("search-http-server");
            launch.ArgumentList.Add(Path.GetFullPath(data));
            launch.ArgumentList.Add(clients.ToString(CultureInfo.InvariantCulture));
            launch.ArgumentList.Add(rustLibrary is null ? "" : Path.GetFullPath(rustLibrary));
            launch.ArgumentList.Add(mixed ? "mixed" : "read-only");
            launch.ArgumentList.Add(activeIndex ? "active-index" : "no-active-index");
        }

        var process = Process.Start(launch) ?? throw new InvalidOperationException("Cannot start benchmark server.");
        var errors = process.StandardError.ReadToEndAsync();
        try
        {
            if (OperatingSystem.IsWindows() || OperatingSystem.IsLinux())
            {
                using var current = Process.GetCurrentProcess();
                if (!process.HasExited)
                    process.ProcessorAffinity = current.ProcessorAffinity;
            }
            var line = await process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(20));
            if (!Uri.TryCreate(line, UriKind.Absolute, out var address) || !address.IsLoopback)
                throw new InvalidOperationException("Benchmark server did not start: " + await errors.WaitAsync(TimeSpan.FromSeconds(5)));
            return new(process, address);
        }
        catch
        {
            await Stop(process);
            throw;
        }
    }

    public ValueTask DisposeAsync() => Stop(Process);

    private static async ValueTask Stop(Process process)
    {
        using (process)
        {
            process.StandardInput.Close();
            try { await process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(8)); }
            catch (TimeoutException)
            {
                process.Kill();
                await process.WaitForExitAsync();
            }
        }
    }

    public static async Task<int> Serve(string[] args)
    {
        var clients = int.Parse(args[1], CultureInfo.InvariantCulture);
        var mixed = args.Length > 3 && args[3] == "mixed";
        await using var server = await LatticeServer.StartAsync(new ServerOptions
        {
            DataDirectory = args[0],
            Url = "http://127.0.0.1:0",
            RustSearchLibrary = args.Length > 2 && args[2].Length > 0 ? args[2] : null,
            Tokens = TokenStore.FromTokens([TokenStore.Create("benchmark", Token,
                TokenScopes.Read | (mixed ? TokenScopes.Ingest : 0), ["*"])]),
            Query = new QueryLimits
            {
                MaxConcurrentQueries = clients,
                PerTokenConcurrentQueries = clients,
                UseActiveBlockIndex = args.Length <= 4 || args[4] != "no-active-index",
            },
            IngestTemplate = mixed
                ? new IngestServiceOptions { StoreDirectory = "", Store = MixedSearchBench.StoreOptions }
                : new IngestServiceOptions { StoreDirectory = "" },
        });
        Console.WriteLine(server.BaseAddress);
        await Console.In.ReadLineAsync();
        return 0;
    }
}
