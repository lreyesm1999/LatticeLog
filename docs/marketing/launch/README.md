# Launch materials

Drafts for announcing LatticeLog publicly. **Nothing here has been posted.** Each piece is to be reviewed, adapted and
published by the maintainer, from their own accounts, after the checklist below is green.

The drafts describe the native build (Rust) that shipped in 0.2.0-alpha.1 on 2026-11-28; the latest pre-release is
`v0.2.0-alpha.5`. The earlier .NET implementation was removed, so no post may mention its SDK, its source generator,
its `ILogger` bridge, NuGet packages or its benchmarks as if they were current.

| file | what it is |
|---|---|
| [`show-hn.md`](show-hn.md) | Show HN title options, post body, and prepared answers to likely questions |
| [`reddit.md`](reddit.md) | Three distinct technical posts (r/rust, r/programming, r/ClaudeAI) with community notes |
| [`devto-building-a-local-first-logging-engine.md`](devto-building-a-local-first-logging-engine.md) | Long-form DEV article: architecture, decisions, results, negative results, limitations |
| [`linkedin-x.md`](linkedin-x.md) | Three LinkedIn posts and five X posts, each tied to one feature and one linked source |
| [`integration-strategy.md`](integration-strategy.md) | How to find OSS projects where LatticeLog genuinely helps, and how to approach them |

## Recommended sequencing

1. **Fix the blockers** in the checklist below, at least the ones marked *before any launch*.
2. **Soft launch** (week 1–2): share the repository with a few Python, Rust or Node.js developers and MCP users you
   know personally. Ask them to install the executable, run `latticelog demo` on a clean machine and write down every
   point where they got stuck. Fix those.
3. **DEV article** (week 3): publish the long-form article first. It carries the full context and the caveats, so later
   short posts can link to it.
4. **One Reddit post** (week 3–4): the r/rust angle first, since the engine and one of the SDKs are Rust. Wait at
   least a week before the next angle, and only post the next one if the first led to useful discussion.
5. **Show HN** (week 4+): once the demo has been run by people other than the maintainer, issues from the soft launch
   are answered, and the maintainer can stay in the thread for several hours.
6. **LinkedIn / X**: alongside each of the above, linking to it. Not on their own.
7. **Integrations with other projects**: only after the readiness gates in
   [`integration-strategy.md`](integration-strategy.md) are met. That is months, not weeks.

Measure each step by what matters: issues opened by people who tried it, questions about the design, contributors. Stars
are a weak signal.

## Pre-launch checklist

### Before any launch

- [x] **Social preview image set** in the repository settings (checked 2026-11-29).
- [x] **GitHub Discussions enabled** and linked from the issue chooser and `SUPPORT.md`.
- [ ] **Repository description and topics updated**: on 2026-11-29 they still said ".NET" and listed `dotnet`,
      `csharp` and `source-generator`. New values are in [`../github-metadata.md`](../github-metadata.md).
- [ ] **README Quick Start re-run on a clean machine** (Windows with the MSI or the one-line installer, and Linux with
      `install.sh`), from install to `latticelog errors demo-store`, by someone who hasn't used LatticeLog before.
- [ ] **Release notes** of the latest pre-release list what changed. Today they hold only the generic install line;
      `CHANGELOG.md` now has one section per release to copy from.
- [ ] **Every link in these drafts resolves on `main`.**
- [ ] **Numbers re-checked** against `reports/` on the day of posting.
- [ ] **Version wording consistent**: the drafts say `0.2.0-alpha`; check the latest tag on the day.

### Known blockers to state openly (not to hide)

- **No packages** on PyPI, npm, crates.io or Packagist. The CLI, MCP server, service and server install as one
  prebuilt executable (Windows x64, Linux x64) or build from source; the SDKs are used from a clone of the repository.
  This is the biggest adoption barrier for library users and blocks the integration strategy entirely.
- **P14 (local v1.0) is NOT PASSED** in [`ROADMAP.md`](../../../ROADMAP.md). Its earlier evidence was measured on the
  removed .NET SDK. Crash tests with real process kills now run for the collector and for local indexing; the native
  build still needs fixed-rate latency on another disk, signed executables and MSI, N-1 compatibility checks and a
  release candidate.
- **The executables and the MSI are not signed**, so Windows SmartScreen may warn. The installers check `SHA256SUMS`.
- **Prebuilt executables only for Windows x64 and Linux x64.** macOS and Linux ARM64 are tested in CI but need a build
  from source.
- **All measurements come from one machine**, whose CPU is unstable under all-core load. Runs were pinned to 4 or 8
  logical CPUs. The Loghub-2.0 sizes are the native engine's (`reports/loghub2-native.md`); the synthetic sizes in
  `docs/benchmarks.md` are still the former .NET build's. Native timings are in `reports/ingest-native-alpha4.md`,
  `reports/durable-ingest-group-commit.md`, `reports/rust-sdk-v1.md`, `reports/typescript-sdk-v1.md` and
  `docs/next-generation/BENCHMARKS.md`. Durable ingest depends mostly on the disk: on Docker's slow volume the results
  stay inconclusive, and Windows has not been re-measured since the flush moved outside the writer lock.
- **Single maintainer.** Be clear about response expectations; don't promise support levels that aren't established.
- **No encryption at rest, no external security review**, no cluster.
- **No structured evaluation with external AI models** yet, so no claim that MCP access improves agent debugging.

### Wording rules for every post

- No "blazing fast", "revolutionary", "next-generation" or similar.
- Every number links to the report it comes from, with its hardware caveat nearby. Never quote a timing measured on
  the former .NET build as a property of today's LatticeLog.
- Say what LatticeLog is not: not a hosted observability platform, not a cluster, not production-hardened, and it runs
  no AI.
- Disclose authorship in every community post.
- No invented users, quotes, adoption figures or testimonials.
