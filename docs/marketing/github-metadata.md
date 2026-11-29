# GitHub metadata to set by hand

These settings live on GitHub, not in the repository, so they need the owner's account. "Current" values were read
with `gh repo view` on 2026-11-29.

**Applied on 2026-11-21:** description, website, 8 added topics, Discussions on (default categories, including Q&A
and Ideas, linked from the issue chooser and `SUPPORT.md`), Wiki off (it had no pages), and the labels below. Private
vulnerability reporting was already enabled. The social preview has been uploaded since.

**To do now:** LatticeLog became native (Rust) in 0.2.0-alpha.1, but the description and topics applied on 2026-11-21
still describe the removed .NET implementation. Replace them with the values below. Also still to do: the author
profile and the release notes.

## Description (About → Description)

Current (applied 2026-11-21, now wrong: there is no .NET library any more):

> Typed, local-first structured logging for .NET: an open binary log format, indexed queries and an MCP server for agents.

Proposed (117 characters, the words people search for first):

> Typed, local-first structured logs: an open binary format, indexed queries and an MCP server for agents. Native Rust.

```bash
gh repo edit lreyesm1999/LatticeLog --description "Typed, local-first structured logs: an open binary format, indexed queries and an MCP server for agents. Native Rust."
```

## Website (About → Website)

Set to the tutorial, which still fits:
`https://github.com/lreyesm1999/LatticeLog/blob/main/docs/guides/getting-started.md`.

## Topics (About → Topics)

Current: `binary-format`, `csharp`, `developer-tools`, `dotnet`, `local-first`, `log-analysis`, `log-compression`,
`logging`, `mcp`, `model-context-protocol`, `observability`, `opentelemetry`, `php`, `python`, `source-generator`,
`structured-logging`.

| Topic | Keep / add / remove | Why |
|---|---|---|
| `dotnet`, `csharp` | **remove** | the .NET implementation and SDK were removed in 0.2.0-alpha.1 |
| `source-generator` | **remove** | it was the `[LatticeEvent]` Roslyn generator, also removed |
| `rust` | **add** | the engine, CLI, MCP server and server are Rust, and there is a Rust SDK |
| `nodejs`, `typescript` | **add** | the TypeScript/Node.js SDK (local and server mode) |
| `python`, `php` | keep | SDKs exist (PHP: server mode only) |
| `logging`, `structured-logging` | keep | core purpose |
| `log-analysis` | keep | `errors`, `stats`, `trace`, context packs |
| `log-compression` | keep | Lattice-S structural encoding; measured in `reports/` |
| `binary-format` | keep | the `.llog` spec |
| `mcp`, `model-context-protocol` | keep | built-in read-only MCP server |
| `developer-tools` | keep | CLI, local console, editor integration |
| `local-first` | keep | no server needed |
| `opentelemetry` | keep | OTLP/JSON export and import (`latticelog export --format otlp-json`, `latticelog import --format otlp-json`) |
| `observability` | keep, with care | true for logs; there are no metrics or tracing backend |

GitHub allows 20 topics; this list has 16.

```bash
gh repo edit lreyesm1999/LatticeLog --remove-topic dotnet,csharp,source-generator --add-topic rust,nodejs,typescript
```

Not recommended: `ai`, `llm` (LatticeLog runs no model; it would attract the wrong expectations), `apm`, `tracing`,
`metrics`, `elasticsearch-alternative` (not what it does).

## Social preview (Settings → General → Social preview)

Uploaded (the repository reports a custom image on 2026-11-29). The source is
[`docs/assets/social-preview.png`](../assets/social-preview.png) (1280×640, PNG), rendered from
[`social-preview.svg`](../assets/social-preview.svg) by `pwsh scripts/render-assets.ps1`. The SVG does not mention
.NET. Check that the uploaded image matches it before a launch; to change it, edit the SVG, re-render and upload again
in the web UI (GitHub does not read it from the repository).

## Features

| Setting | Today | Suggestion |
|---|---|---|
| Discussions | on | keep; the issue chooser links to it |
| Wiki | off | keep off; docs live in `docs/` where they are versioned and reviewed |
| Issues | on | keep |
| Private vulnerability reporting | linked from `SECURITY.md` | Check it is enabled (Settings → Code security) |

## Labels

Existing: `bug`, `documentation`, `duplicate`, `enhancement`, `good first issue`, `help wanted`, `invalid`,
`question`, `wontfix`, `accessibility`, `dependencies`, `github_actions`, `rust`, `javascript`, `.NET`,
`data-integrity`, `area: storage`, `area: cli`, `area: mcp`, `area: console`, `area: sdk-python`, `area: sdk-php`,
`area: release`, `benchmarks`.

`rust`, `javascript` and `.NET` are the labels Dependabot adds per ecosystem ("Pull requests that update … code").
`.github/dependabot.yml` no longer has a NuGet entry, so `.NET` matches no code any more. Suggested changes:

```bash
gh label delete ".NET" --yes      # owner decision: only if no open issue or PR still uses it
gh label create "area: sdk-rust"       --color 1D76DB --description "Rust SDK"
gh label create "area: sdk-typescript" --color 1D76DB --description "TypeScript / Node.js SDK"
gh label create "area: server"         --color 1D76DB --description "latticelog-server: ingest, read API, admin"
```

## Releases

The latest release (`v0.2.0-alpha.5`) is a pre-release whose notes are the generic install line only. Before
promoting the project, edit the latest release notes to list what changed (`CHANGELOG.md` now has one section per
release) and link the tutorial. The release workflow could copy the matching `CHANGELOG.md` section into the notes.

## Author profile

- **Pin** the repository on the profile.
- A profile README (`lreyesm1999/lreyesm1999`) with one line about LatticeLog and a link to the tutorial helps people
  who arrive from a post.
- Use the same one-sentence description everywhere (repo, profile, posts).

## Keywords already used in the README and docs

`structured logging`, `typed`, `local-first`, `open binary format`, `indexed queries`, `MCP server`, `coding agents`,
`Claude Code`, `Cursor`, `Rust`, `Python`, `structlog`, `tracing`, `Node.js`, `pino`, `winston`, `PHP`,
`OpenTelemetry (OTLP)`, `log compression`, `migrating from text logs`. Headings use the terms people search for
("MCP: give Claude Code, Cursor, Claude Desktop or VS Code your logs", "Migrating from traditional logging without
losing information").
