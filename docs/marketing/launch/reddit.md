# Reddit drafts

Status: **drafts, not posted.** Three different angles for three different communities. Do not cross-post the same
text, and space the posts out (a week or more apart) so each one can stand on its own discussion.

General rules for all three:

- Read each subreddit's current rules and sidebar before posting; they change. Several communities ask that
  self-promotion stay a small share of your activity (the common "10 % rule"), require a flair, or only allow project
  posts on certain days or in a weekly thread.
- Post from an account with real participation in that community. Say in the first lines that you are the author.
- Lead with the technical content. The repository link goes at the end, once.
- Answer criticism on its merits. If someone points out a real gap, thank them and open an issue for it.
- No vote requests, no alternate accounts, no reposting deleted posts.

---

## 1. r/rust

**Angle:** how a logging SDK went from 273k to 4.6 M records/s on one thread by taking `fsync` off the writer thread,
with the conditions that make the numbers narrow.

**Flair:** whatever the subreddit uses for projects; check the sidebar.

**Title:** `273k → 4.6M records/s in a Rust logging SDK: the writer was waiting on fsync of rotated files (one machine, HDD, numbers inside)`

**Body:**

> I'm the author of LatticeLog, an MIT-licensed local-first log engine written in Rust (alpha). This post is about one
> part of it: the Rust SDK's hot path, and the one change that mattered most in its first benchmark.
>
> The SDK writes typed records into a local folder, and it plugs into `tracing` as a layer or into `log` as a bridge:
>
> ```rust
> let log = latticelog::open("logs/orders-api", Options::new("orders-api"))?;
> tracing_subscriber::registry().with(latticelog::layer(&log)).init();
>
> tracing::error!(event = "payment_failed", order_id = 991, "payment failed");
> ```
>
> `order_id` stays an integer on disk, spans become contexts, and an `operation_id` field on a span makes it an
> operation. The calling thread encodes the record into a reused thread-local buffer and copies the bytes into a shared
> batch under one short lock. A background thread assigns sequences and appends whole batches with one `write`.
>
> **The first run was slow.** One thread got 273k records/s, and nearly all of the 1,687 ns per call was spent waiting
> on a full queue. A probe found the cause: on this HDD, `fsync` of a 16 MiB file took 264 ms, while writing it took
> 7 ms. The writer fsynced every rotated file (every 16 MiB), and in Balanced mode once a second, on its own thread.
> Without rotation the same writer did 5.0 M records/s.
>
> Rotated files and the periodic Balanced fsync now go to a separate durability thread. An explicit `flush(fsync)`,
> close and Durable mode still wait for it before they report `FsyncConfirmed`. Result: 273k → 4.6 M records/s
> (16.9×) on one thread.
>
> Numbers after the change (Windows 11, i9-14900KF, Rust 1.100, files on a 7,200 rpm SATA HDD, one run per row; "end to
> end" means handed to the OS, no fsync waited):
>
> | scenario | threads | ns per call | end to end records/s |
> |---|---:|---:|---:|
> | builder API, Balanced | 1 | 216 | 4,619,945 |
> | `tracing` layer | 1 | 321 | 3,076,238 |
> | `tracing_subscriber::fmt().json()` + `tracing_appender::non_blocking` (lossless) | 1 | 1,618 | 617,856 |
> | builder API, Balanced | 8 | 2,676 | 2,915,882 |
> | builder API, Durable (fsync per batch) | 1 | 3,448 | 203,357 |
>
> A disabled level costs 0.18 ns (one relaxed atomic load; arguments are not evaluated).
>
> Things I'm not happy with yet:
>
> 1. **More threads lower the rate**: 4.6 M at 1 thread, 2.9 M at 8. The producers share one batch lock and the single
>    writer is already moving about 0.9 GB/s of lines. Sharding the batch is the obvious next step; I haven't profiled
>    further.
> 2. **The 8-thread baseline row is missing**: the `tracing-appender` output file was empty at the end, twice. I didn't
>    investigate why, so I left the row out rather than guess.
> 3. **One machine.** Its CPU is unstable under all-core load, so the process was pinned to 8 logical CPUs. No Linux,
>    no other disk, no fixed-rate latency run yet.
>
> Full write-up with the method: `reports/rust-sdk-v1.md` in https://github.com/lreyesm1999/LatticeLog
>
> The rest of LatticeLog (the `.llog` storage format, CLI, MCP server and HTTP server) is also Rust. The crate isn't on
> crates.io yet; it's used by path from a clone. Happy to hear where the benchmark setup is wrong.

**Notes:** r/rust expects real technical content and dislikes posts that read as ads. Keep the title about the
measurement. If someone asks how it compares with other loggers beyond `tracing-appender`, say it wasn't measured.

---

## 2. r/programming (alternatives: r/compsci, r/databasedevelopment)

**Angle:** designing an open binary log format, keeping it honest with an independent reader, and publishing the
negative results.

**Title:** `Designing an open binary log format: an independent reader, golden files, and the experiments that didn't pay off`

**Body:**

> I've been building `.llog`, the on-disk format of LatticeLog (MIT, alpha). A few design notes and results,
> including the ones that went against me.
>
> **Layout.** Append-only segments made of blocks. Each block has a 24-byte header and a CRC. Keys, event names and
> message templates go into a catalog; record values are grouped by field and then DEFLATE-compressed (the codec is
> called Lattice-S). A sealed segment ends with a footer: a block directory, a bloom filter for trace ids, a copy of
> the catalog (added in 0.2 so that one flipped bit in a schema block no longer makes 27/27 records unreadable in the
> golden test), and, since 0.3, per-block summaries so severity/event/service filters can skip whole blocks.
>
> **Keeping the spec honest.** The spec is written as a normative document, and a second reader written
> independently in Python (no shared code) has to decode frozen golden files for every version, including two corrupt
> ones (a bit flip and a truncation), on every CI run. Existing golden files are never edited; a format change adds a
> new set.
>
> That paid off when the implementation changed language. The engine was first written in .NET, and it is now Rust
> only. The golden files written by the .NET build are still decoded on every CI run, by the Python reader and by the
> Rust engine's own tests, and stores written by the old build still open.
>
> **Size results, on one machine** (measured with the former .NET build; the format is unchanged, so they describe
> today's files):
>
> - Typed events from 14 Loghub-2.0 datasets: 25 % smaller in total than the same content as CSV + zstd-3, smaller on
>   all 14. But 17 % *larger* than CSV + zstd-19. And these start from Loghub's own annotated templates, which is the
>   best case.
> - Synthetic workloads: smaller than JSONL + zstd-3 on 7 of 8, larger on adversarial random data. zstd-19 is smaller
>   on every one, but it is a slow offline compressor (9–16 s per 100,000 records in those runs).
>
> I'm not quoting the query-speed comparisons from those reports: they timed the .NET code, and the Rust engine hasn't
> been measured against JSONL + zstd on stable hardware yet.
>
> **Negative results I kept:**
>
> - **Byte-exact raw text compresses badly.** Importing raw log lines so they can be exported byte for byte costs 83 %
>   more than the same text under zstd-3. Line bodies are opaque to the codec, and DEFLATE's 32 KiB window can't
>   compete. It's useful for keeping the exact original, not for saving space.
> - **A predictive codec (Lattice-P) wasn't built.** Before writing it, I estimated an optimistic bound with adaptive
>   code lengths (order-0 vs order-1 event identity, Δt vs ΔΔt timestamps). The best case was 0.6 % of the compressed
>   size, so the gate said no.
> - **Context inheritance (Lattice-C)** saves 3–21 % before general compression but only 0–3.5 % after DEFLATE. It's
>   an option, not the default.
> - The aspirational target of 30 % below the best baseline was not met.
>
> I'd like criticism of the format itself: anything underspecified, alignment or endianness choices, whether zstd as a
> block codec is worth a format bump, and what you'd want from the footer index.
>
> Spec: `specs/llog-format-v0.md`. Reports: `reports/baseline-v1.md`, `reports/loghub2-v1.md`.
> Repo: https://github.com/lreyesm1999/LatticeLog (I'm the author.)

**Notes:** r/programming removes posts that read as ads; keep the title about the design, not the product. If the post
is removed, don't repost it; ask the moderators.

---

## 3. r/ClaudeAI (alternatives: r/mcp, r/LocalLLaMA)

**Angle:** giving a coding agent your application's logs by service name over MCP, with an explicit coverage statement
and untrusted-content marking, and no model inside the tool.

**Title:** `Letting a coding agent read your local service logs by name over MCP, with "coverage" so it can tell "nothing found" from "didn't look"`

**Body:**

> I'm the author of LatticeLog, an MIT-licensed local log engine (one native executable, with Python, Rust, Node.js
> and PHP SDKs). One part of it is a read-only MCP server, and I'd like feedback from people who use agents for
> debugging.
>
> What bothered me about pointing an agent at log files:
>
> - it has to know paths and formats;
> - results get silently truncated, and the agent can't tell "no errors" from "only read the first 2,000 lines";
> - log lines are attacker-controllable text that ends up in the model's context.
>
> What the MCP server does instead:
>
> - `list_sources` finds services by name: Python, Rust and Node.js services that write through the SDK into a
>   registered folder, LatticeLog stores, plus old text/JSON logs you explicitly converted.
> - `get_error_groups`, `search_events`, `get_trace`, `get_related_events`, `get_context_pack`, `get_overview`,
>   `get_event_schema`, `get_event`. Error groups are deterministic fingerprints, not root causes.
> - Every response has a `coverage` block: matched, returned and omitted counts, `truncated`, `partial_results`,
>   `sampling`, and `exhaustive: yes/no`. Context packs and traces fit within a byte or token budget, say what they
>   left out, and can continue to the next window.
> - Every record has an `llog://` reference the agent can resolve with `get_event` to check a claim.
> - The output lists which fields contain text copied from logs, so the client can treat them as data.
> - Converting old logs (`preview_migration`, `migrate_logs`) only happens when asked; originals are never modified.
> - LatticeLog runs no model and performs no inference. It only structures, filters and retrieves.
>
> Setup is `latticelog mcp install --client claude-code` (also `claude-desktop`, `cursor`, `vscode`); it backs up the
> existing config and asks before replacing an entry. The installer can do this step for you (`latticelog setup` asks
> which clients to connect). A per-user background service serves all clients from one process.
>
> Limitations: alpha; the executables are prebuilt for Windows x64 and Linux x64 only (others build from source), the
> SDKs aren't on PyPI/npm/crates.io yet, and I haven't run a structured evaluation with external models, so I can't
> claim it makes an agent better at debugging. That's exactly what I'd like to hear about.
>
> Example flow, scripted end to end without any AI service: `examples/developer-flow` in
> https://github.com/lreyesm1999/LatticeLog

**Notes:** r/ClaudeAI and r/LocalLLaMA have specific flairs for projects/tools; r/LocalLLaMA expects relevance to
local models, so if posting there, lead with "works with any MCP client, nothing leaves the machine" and don't make it
about one vendor.
