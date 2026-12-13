# MCP: give Claude Code, Cursor, Claude Desktop or VS Code your logs

`latticelog mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio (revision
2026-07-28 without a session, and 2025-11-25, 2025-06-18 and 2025-03-26 with `initialize`). It lets a coding
agent list your log sources **by service name** and query them with the same tools as the CLI. It is read-only, with
one exception you must ask for (`migrate_logs`, which writes a *new* source and never modifies the original files).
LatticeLog runs no model; the agent does the reasoning, LatticeLog supplies the records and says what it covered.

## 1. Have the `latticelog` command

Either install the single executable (recommended, [Install](install.md)):

```powershell
.\latticelog-win-x64.exe setup --clients claude-code,cursor --yes   # also starts the per-user service
```

or build from source and let `mcp install` point the client at the executable you built:

```bash
cargo build --release --features server-pilot --bin latticelog --manifest-path tools/llog-scan-rust/Cargo.toml
tools/llog-scan-rust/target/release/latticelog mcp install --client cursor --dry-run
```

## 2. Tell LatticeLog where your services write

```bash
latticelog roots add ./logs          # per-user; every service folder or LatticeLog store under it is a source
latticelog sources                   # what the agent will see
```

Or commit a `latticelog.toml` to your project (`roots = ["logs"]`); see
[`specs/local-sources.md`](../../specs/local-sources.md#project-file-latticelogtoml-optional).

## 3. Register the server with your client

`--dry-run` prints the file and the entry without writing anything. Existing files are backed up, and an existing
`latticelog` entry is replaced only after you confirm (or with `--yes`).

| Client | Command | File written (default scope) |
|---|---|---|
| Claude Code | `latticelog mcp install --client claude-code` | `.mcp.json` in the current folder (project). `--scope user` writes `~/.claude.json` |
| Cursor | `latticelog mcp install --client cursor` | `~/.cursor/mcp.json` (user). `--scope project` writes `.cursor/mcp.json` |
| Claude Desktop | `latticelog mcp install --client claude-desktop` | the app's `claude_desktop_config.json` (user) |
| VS Code | `latticelog mcp install --client vscode` | `.vscode/mcp.json` (project) |

The entry it writes looks like this (from a `--dry-run` with the installed executable; a source build points at
`tools/llog-scan-rust/target/release/latticelog` instead):

```json
{
  "mcpServers": {
    "latticelog": {
      "command": "C:\Users\you\AppData\Local\Programs\LatticeLog\latticelog.exe",
      "args": ["mcp"]
    }
  }
}
```

When `LATTICELOG_CONFIG_DIR` or `LATTICELOG_DATA_DIR` is set, the entry also carries them in `"env"`.

VS Code files use a top-level `"servers"` key instead of `"mcpServers"`; `mcp install` writes the right one. Restart the client (or reload its MCP servers). To remove the entry: `latticelog mcp uninstall --client <name>`.

## 4. The tools

| Tool | What it returns |
|---|---|
| `list_sources` | Sources by name with type, record counts and time range |
| `search_events` | Events matching a typed filter, merged across sources, with refs, coverage and a cursor |
| `get_event` | One event by `llog://` reference, with provenance |
| `get_trace` | A trace's timeline across sources, with operation relations and coverage |
| `get_related_events` | Events explicitly related (same trace, operation, parent/child, correlation id); never "nearby in time" |
| `get_error_groups` | Errors grouped by deterministic fingerprint, with counts and sample refs |
| `get_context_pack` | A budgeted evidence pack: errors first, then bounds, warnings, neighbours, samples |
| `get_evidence_delta` | The same pack without the events already delivered in a chain of calls, within a total budget for the chain |
| `explain_query_cost` | What a query would read (blocks, records at most, bytes) and which index rules out what; reads no event |
| `get_rare_events` | The kinds of event seen at most `max_count` times (default 3) in a scope, first occurrence and count of each: one-offs such as a configuration change among routine traffic |
| `get_event_schema` | Declared event contracts: ids, names, field types, sensitivity |
| `get_overview` | Counts by severity, event and service, plus top error groups |
| `preview_migration` | What converting a text/JSON log file would keep (read-only) |
| `migrate_logs` | Converts a log file into a new source (writes; only on explicit request) |

Every tool takes `source` (a name, a list, or `'*'`). Results carry a `coverage` object (`truncated`,
`partial_results`, `sampling`…) so an agent can tell "not found" from "not looked at", and they list which fields hold
text copied from logs, so the client treats them as data and not as instructions.

## 5. Ask

For `get_context_pack` and `get_trace`, pass `budget_bytes` or
`budget_tokens` for a ceiling on the full structured evidence. The token
ceiling uses an explicit UTF-8 byte estimate. Use `detail_level: "summary"`
for counts and groups, `"investigation"` for a selected timeline, or
`"evidence"` to see how to look up exact records by reference. `max_events`
and `max_groups` narrow the selection. If coverage returns a
`continuation_token`, repeat the same request with that token to inspect the
next candidate window. See the [evidence protocol](../../specs/evidence-protocol.md).

To investigate step by step without paying twice for the same events, use `get_evidence_delta` and pass each reply's
`delivery.delivered_token` to the next call. The scope may change between calls (first the errors, then a trace, then
everything): an event already delivered is never put in a timeline again, and `total_budget_bytes` (default 256 KiB)
caps the whole chain. Before a broad query, `explain_query_cost` says how many blocks and bytes it would read.

Every tool that returns events also takes `compact: true`: the same evidence in fewer bytes (the store's reference prefix once, in `ref_prefix`; no repeated fields; only the untrusted paths the reply has). Context packs, traces and deltas compact before spending their budget, so the same budget holds more events. With one source selected, a compact `ref` can be passed to `get_event` as it is.

In your editor's agent chat, for example:

> Which errors did `orders-api` log in the last hour? Group them and show me one full event per group.

A typical agent calls `list_sources`, then `get_error_groups(source='orders-api', since='1h')`, then `get_event` for
each group's sample ref. A scripted version of that conversation, with real output, is in
[Investigating an incident with an agent](investigate-with-an-agent.md).

## How it runs

`latticelog mcp` is a thin shim. When the per-user service is installed it forwards to it (one index shared by every
editor; the service is started if it is not running) and falls back to serving in-process if the service does not
answer within about 30 seconds. While it serves in-process it looks for the service every 20 seconds and moves the
session to it once it answers, between two calls: at logon an editor often starts before the service has opened its
stores. `--no-service` forces in-process mode; `latticelog mcp <dir>` binds the server to a single store. Design:
[`specs/local-sources.md` §6](../../specs/local-sources.md#6-background-service).

Problems: [Troubleshooting](troubleshooting.md#mcp).

## From another machine

By default only the machine that runs LatticeLog can connect. To let another machine read its logs, from the console
or over MCP:

1. **On the machine that runs LatticeLog**, open the console (`latticelog ui`) and go to the **Access** tab, or use the
   command line:

   ```sh
   latticelog access allow add 192.168.1.0/24     # an address or a network
   latticelog access keys create ana-laptop       # prints the key once; store it
   latticelog access                              # addresses, keys, certificate fingerprint
   ```

   With the first allowed address, the service also listens on the network, on the same port (7462 by default). The
   firewall must let that port in; on Windows it may ask once.
2. **On the other machine**, connect over HTTPS with the key. The console is `https://HOST:7462/ui`; paste the key.
   For an MCP client, install `latticelog` there and register the bridge, which pins the certificate:

   ```json
   {
     "mcpServers": {
       "latticelog-remote": {
         "command": "latticelog",
         "args": ["mcp", "--url", "https://HOST:7462", "--fingerprint", "5F:E0:…"],
         "env": { "LATTICELOG_KEY": "llk_…" }
       }
     }
   }
   ```

   A client that speaks MCP over HTTP can also connect directly to `https://HOST:7462/mcp` with the header
   `Authorization: Bearer llk_…`, as long as it trusts the certificate: your own (load it with
   `latticelog access certificate pfx file.pfx`, password in `LATTICELOG_PFX_PASSWORD`), or the self-signed one, whose
   PEM the console downloads (Node-based clients read it from `NODE_EXTRA_CA_CERTS`).

The Access tab shows these snippets filled in. A key only reads: the remote catalog has no `migrate_logs`, and the
allowlist, keys and certificate are managed only on the machine that runs LatticeLog. Revoking a key takes effect on
its next request. Details: [`specs/local-sources.md`, Remote access](../../specs/local-sources.md#remote-access).
