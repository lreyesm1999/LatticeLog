# Administration console: redesign record

Status: implemented on branch `ui/admin-console` (December 2026). This record keeps the audit, the plan, what was
built, how it was checked and what is still missing. The console is the **Admin** tab of the web console; it is plain
JavaScript and CSS compiled into the server (no build step, no new dependency).

## 1. Audit of the previous console

The previous Admin tab (`git show 3ed18a5:tools/llog-scan-rust/ui/admin.js`, one 1,900-line file) exposed every
administrative API, but as a set of forms that mirrored the API parameters.

| # | Deficiency | Where |
|---|---|---|
| D1 | Flat navigation: nine tabs with no grouping, no deep links, the page reset on reload | all |
| D2 | No overall health: the overview listed numbers without saying whether they were good or bad | overview |
| D3 | Alerts were a list of server strings: no explanation, impact or next step | overview |
| D4 | Scope invisible: a restricted admin could not tell server-wide figures from their namespaces' | all |
| D5 | Tables without search, filters, sort, paging or column choice | namespaces, tokens, jobs, runs, audit |
| D6 | No namespace detail page: usage, segments, settings and protection of one namespace were spread out | namespaces |
| D7 | Retention could be applied without seeing what it would delete first in the same flow | retention |
| D8 | Backups listed per namespace only; no view of which namespaces are unprotected | backups |
| D9 | Restore was a single form; nothing explained that it never overwrites | backups |
| D10 | Token creation asked for raw scopes; no profiles, no preview of the effective access, no last use | access |
| D11 | Rotation did not explain the grace period, which the server already supported | access |
| D12 | Job schedules were raw text; no preview of the next runs, UTC not explained | operations |
| D13 | Runs history without filters or detail; failures without the action that fixes them | operations |
| D14 | Audit log limited to the newest N lines, filtered only in the browser | access |
| D15 | Security state not summarised; startup-only options looked editable or were missing | security |
| D16 | Settings PUT replaced the whole object; a partial form could reset a field | security |
| D17 | No history of ingest rate or refused requests; no uptime, TLS state or directory sizes | overview, storage |
| D18 | Legal hold was a bare flag: who set it, when and why were not recorded | namespaces |
| D19 | No check of the remote backup target from the console | backups |
| D20 | Not usable below 1024 px; no keyboard shortcuts; status shown by colour alone in places | all |
| D21 | Admin styles mixed into `app.css`; one file per page impossible to work on in parallel | code |

## 2. Inventory of the backend (what the console may show)

Verified in `src/server/*` before the design; the console shows nothing else.

- Available before: overview (version, status, ingest rate when the scheduler runs, namespaces by state, hot disk,
  encryption, replication per namespace, job counters since start, live alerts), namespaces CRUD and lifecycle,
  catalog of segments, tokens (create, rotate with optional grace, revoke), audit (newest N), settings (five runtime
  fields), jobs and runs, backups (list, create, verify local/remote, restore into a new namespace), retention with
  dry run, compact, erase by filter with dry run, verify, HA state and manual promotion.
- Not available and **not shown as available**: index sizes, object storage tiers, encryption of live data, automatic failover, rejoin from the
  API (CLI only), retention by severity or attribute, a remote last-transfer state before this work.

## 3. Plan

- **P0**: design system and navigation (D1, D4, D20, D21); overview health (D2); alerts center (D3); reusable table
  (D5); namespace detail (D6); retention preview flow (D7); protection summary and guided restore (D8, D9); token
  profiles, scope preview and rotation choice (D10, D11); safe settings save (D16); security matrix (D15).
- **P1**: backend facts the console needed (D14, D17, D18, D19, last token use for D10, schedule preview for D12);
  operations diagnostics and runs detail (D13); activity center with server filters (D14).
- **P2**: shortcuts, column choice persisted, reduced motion, mobile layout, light theme review.

All three levels were implemented; the gaps are in section 8.

## 4. What was built

### Console architecture

- `ui/admin.js`: the core. Section registry with four groups (System; Data management; Protection; Automation),
  hash routing `#admin/<section>/<arg>` with history (shared with the other tabs: `remember()` in `ui/app.js`), menus and
  tooltips in the browser's top layer (`openLayer()` in `ui/app.js`, never a `z-index` in a page), collapsible sidebar (remembered), breadcrumbs, scope chips,
  keyboard chords (`g` + key per section, `/` search, `[` sidebar, `?` help), and the component library: page,
  panel, figures, health and status chips (icon and word, never colour alone), notices, empty states by kind
  (none, filtered, forbidden, offline, unconfigured, unimplemented, error), table (search, filters, sort, paging,
  column choice remembered per table), drawers and dialogs with focus handling, typed confirmation, secret display
  (shown once, cleared on close), SVG charts that leave gaps as gaps, polling that pauses in hidden tabs and stops on
  navigation, an operations tray for actions in progress.
- `ui/admin-system.js`, `admin-data.js`, `admin-protect.js`, `admin-ops.js`: one file per group, each with its own
  Spanish catalog. `ui/admin.css`: the admin design system (tokens, light and dark, breakpoints at 1180, 1024 and
  720 px, `prefers-reduced-motion`).
- The server serves the console files from one table (`ops::CONSOLE_FILES`); debug builds can read them from
  `LATTICELOG_CONSOLE_DIR` to iterate without recompiling.

### Sections

| Section | Key | Shows and does |
|---|---|---|
| Overview | `i` | Health per component with the reason and a link; figures with context, including the server process's CPU and memory; ingest, refused-request, CPU and memory charts (5 min to 7 d, in memory since start); top alerts; recent activity; getting-started steps computed from real state |
| Alerts | `l` | Alerts that need attention by severity, with why it matters, what to do and the section that fixes it; acknowledge (with a note) or silence (an alert or a whole kind, 1 h to 30 d, with a reason) from each alert's menu; tabs for acknowledged or silenced alerts, active silences and the history (raised, cleared, acknowledged, silenced), paged |
| Activity | `c` | Audit log with server-side filters (kind, action prefix, actor, namespace, time) and paging; tampered and dropped entries highlighted |
| High availability | `h` | Role, epoch, topology, replication per namespace, control-plane state; promotion with typed confirmation and split-brain warning; rejoin shown as the CLI command |
| Namespaces | `n` | Table with state, usage, quota, retention, hold; creation drawer with the server's validation; detail page with summary, settings, segments and protection tabs; lifecycle actions with risk-appropriate confirmation |
| Storage | `s` | Hot disk against the alert threshold, largest namespaces, backup/archive/trash directory sizes, remote copy, honest encryption state |
| Retention | `r` | Lifecycle diagram, effective policy per namespace and its origin, policy editor, dry-run preview before applying, retention jobs |
| Backup and recovery | `b` | Protection by namespace, backups with verify, backup now, three-step restore into a new namespace, remote target and connection check, protection jobs |
| Security | `y` | Matrix of real controls, recommendations computed from them, runtime settings saved after a before/after review, startup-only options listed read-only |
| Access | `a` | Tokens with last use; creation by profile with an effective-access sentence; rotation now or with grace; revocation with typed id |
| Operations | `o` | Scheduler state, jobs with enable switch and actions, creation with a schedule builder and next-run preview, runs history with detail, diagnostics with the fix for each failure |

### Clarity pass

After the first version the owner found the pages too dense: what was fine took as much room as what needed action,
facts were repeated, tables were wide and every page opened with a paragraph. Every page now follows one pattern:

- **Status strip first** (`ui.attention`): what on this page needs action, worst first, each with the one action
  that fixes it; one quiet "All in order" line otherwise. The overview also collects what the other sections flag,
  so it never says "all in order" while the menu shows a problem.
- **What is fine is folded** (`ui.fold`): healthy components, controls in order, features not available here.
  Each fact is said once, where it can be acted on (the security matrix and its recommendations became one list).
- **Tabs on long pages** (`ui.tabs`): Security, Backup and recovery, Retention, Operations.
- **Narrow tables**: about six visible columns, technical columns optional, one visible action per row and the
  rest in a `⋯` menu (`ui.menu`); destructive actions never as visible buttons in lists.
- **One primary button per page; one-sentence intros**, the longer explanation folded under "What is this?", and
  technical words explained on hover and focus (`ui.term`).
- **Menu badges** count only what needs action in that section and agree with its status strip.

### New server APIs (all additive; existing fields unchanged)

- `GET /v1/admin/overview`: `server.{started, uptime_seconds, tls, insecure_http_allowed, scheduler}`,
  `ingest.{accepted_records, rejected}` (global admins), alert `id`, `since`, `section`, `storage.dirs` (measured
  every 5 minutes), `storage.remote.last_upload`.
- `GET /v1/admin/metrics/history?range=5m|1h|24h|7d`: in-memory rings (2,376 points at most), lost on restart.
- `GET /v1/admin/schedule/preview?cron=|every=&count=`: next runs computed by the scheduler's own code.
- `GET /v1/admin/audit`: filters `kind`, `action`, `actor`, `namespace`, `since`, `until`, cursor `before` →
  `next_before`.
- Tokens: `last_used` (rewritten at most once a minute per token) and `last_used_since`.
- Legal hold: `legal_hold_reason` on PATCH; `legal_hold_since`, `legal_hold_by`, `legal_hold_reason` stored and shown.
- `POST /v1/admin/remote/check`: tests the remote backup target without exposing credentials.
- Alerts: evaluated every 30 s by the server, changes kept in `data/ops/alerts.jsonl`; `POST /v1/admin/alerts/ack`,
  `/unack`, `/silences`, `/silences/{id}/remove`, `GET /v1/admin/alerts/history`; acknowledgements and silences live
  in `control.json` and are replicated with it.
- `GET /v1/admin/namespace`: `producers` (last producer sequence, plus batches, records and last batch since start)
  and `compression` (measured on up to 512 block headers).
- `overview.server.process` and `cpu_percent`, `memory_bytes` in the metrics history (Linux and Windows).
- `GET /v1/admin/runs?before=` → `next_before`: the console loads older runs on request.
- `PATCH /v1/admin/jobs/{id}` with `manual: true` turns a scheduled job into a manual-only one.

Documented in `specs/server-api.md` and `docs/operations/administration.md`.

## 5. Traceability

| Deficiency | Solution | Implementation | Test | Evidence | State |
|---|---|---|---|---|---|
| D1 | Grouped sidebar, deep links, history, remembered state | `admin.js` registry and router | visual, keyboard | `after-*.png` | Done |
| D2 | Health table with reason and link | `admin-system.js` overview | visual | `after-overview.png` | Done |
| D3 | Alerts center with why/what/where | `admin-system.js` alerts | visual | alerts page | Done |
| D4 | Scope chip on every page; restricted admins see only their data | `ui.page({scope})`, per-section checks | review | all pages | Done |
| D5 | Reusable table | `ui.table` | visual, i18n test | namespaces, jobs, tokens | Done |
| D6 | Namespace detail with tabs | `admin-data.js` | visual | namespace detail page | Done |
| D7 | Dry run, then apply with the preview as impact | `admin-data.js` retention | review against API | retention page | Done |
| D8 | Protection by namespace | `admin-protect.js` | visual | `after-backups.png` | Done |
| D9 | Three-step restore, typed target | `admin-protect.js` | fake-DOM smoke test, review | backups page | Done (not run against a server) |
| D10 | Profiles, scope sentence, last use | `admin-protect.js`, `auth.rs` | `tests/admin.rs` | `after-token-new.png` | Done |
| D11 | Rotate now or with grace | `admin-protect.js` | review against API | access page | Done |
| D12 | Schedule builder with preview | `admin-ops.js`, `operations::upcoming` | `tests/admin.rs` | job drawer | Done |
| D13 | Diagnostics and run detail | `admin-ops.js` | visual | `after-operations.png` | Done |
| D14 | Server-side audit filters and paging | `admin.rs`, `admin-system.js` | `tests/admin.rs` | activity page | Done |
| D15 | Security matrix and startup-only list | `admin-protect.js` | visual | `after-security.png` | Done |
| D16 | Full object merged, before/after review | `admin-protect.js` | review | security page | Done |
| D17 | History, uptime, TLS, dirs | `insight.rs` | `tests/admin.rs` | overview chart | Done |
| D18 | Hold metadata | `control.rs`, `admin.rs` | `tests/admin.rs`, rollback check | namespace protection tab | Done |
| D19 | Remote check | `insight.rs`, `admin-protect.js` | `tests/admin.rs` with SeaweedFS | backups page | Done |
| D20 | Breakpoints, shortcuts, icon+word states | `admin.css`, `admin.js` | screenshots at six sizes | `after-overview-390.png` | Done (see 7) |
| D21 | `admin.css` and one module per group | files above | `console_text` test | — | Done |

## 6. Verification

- Rust: `cargo fmt`, clippy with `-D warnings` for `server-pilot` and `server-pilot,encryption`; `--lib` 62 passed;
  `--test admin` 24 passed (also with SeaweedFS for the S3 test); `--test native_service` 3 passed.
- `console_text` test: every text of the console has its Spanish entry in exactly one catalog, none unused,
  placeholders match.
- Visual: every section captured with headless Chrome against a seeded server at 1920×1080, 1440×900, 1280×800,
  1024×768, 768×1024 and 390×844 (dark, Spanish) and 1440×900 and 390×844 (light, English), plus the main drawers;
  no JavaScript errors in any capture. Defects found this way and fixed: "null" printed by DOM methods, action
  columns scrolled out of view (now sticky), ligatures turning `--flag` into a dash, a lone figure on its own row,
  crushed tables on phones (now scroll), Spanish agreement in counts.
- Performance (ingest benchmark in Docker, 2 CPUs, tmpfs, 4 producers × 150 batches × 200 records, median of 5
  alternating runs): records/s −0.4 % (os ack) and −1.6 % (fsync ack) against the previous build, inside the 2–6 %
  noise measured between two identical builds. No slowdown is measurable. The console polls no faster than every
  10 s and pauses in hidden tabs.
- End to end in a browser, every action driven through the console as an operator would (headless Chrome over
  CDP against a seeded server): namespaces, data, retention, backups, restore, tokens, jobs, settings, Activity
  and a restricted token, 63 checks. Then, against a server with a remote copy on SeaweedFS and a replica:
  - Compaction: three sealed segments merged into one, every record kept, `namespace.compact` in the audit.
  - Remote copy: Check connection; Back up now uploads; the last upload shown; deep verify (every SHA-256);
    restore from the remote copy with the same record count and `source: remote` in the audit; no S3 credential
    in the page, the overview, the audit or the backup list.
  - Remote copy down: the check and the backup explain it, the local backups stay listed and restorable
    (`remote_error`, covered by a Rust test), and the next backup after it returns uploads the pending ones.
  - High availability: replication with no lag and the same counts on both servers; promotion from the
    replica's console behind a typed confirmation (epoch 1 → 2, `ha.promote` audited); the old primary fenced
    within seconds, refusing ingestion and changes (409) and explaining how to rejoin.
  Defects found this way and fixed: the local backups hidden while the remote copy was unreachable, a backup
  count shown as files, and the explorer showing 0 events for every namespace of a server.

## 7. Accessibility

Labels on every control through `ui.field`; states with icon and word; visible focus; tabs follow the ARIA tab
pattern; dialogs and drawers trap and return focus; refused actions use `aria-disabled` so the reason stays
reachable; `prefers-reduced-motion` removes transitions. Not done: an automated contrast audit and a screen-reader
pass; contrast was checked by eye in both themes only.

## 8. Not implemented, and why

- Index size: not measured by the server; not shown.
- Alert notifications (e-mail, webhooks): alerts are shown in the console and recorded in the history only.
- CPU and memory on systems other than Linux and Windows: shown as not measured.
- Object storage tiers, live-data encryption, automatic failover: not implemented (ADR-0015 to ADR-0017).
- Server messages (errors, alert texts) stay in English by design.

## 9. Risks and notes for deployment

- The metrics history is in memory and starts empty after every restart; the console says so.
- `storage.dirs` on Windows counts hard-linked backup files once per link, so backups look larger than on Unix.
- A server older than this branch works with the new console: every new field and endpoint is feature-detected and
  shown as "No information" or hidden.
- Rolling back to the previous build keeps working data; rewriting `control.json` with it drops the three legal-hold
  metadata fields.
- No migration step. No new dependency. No new configuration.

Screenshots: `docs/assets/screenshots/admin-console/` (`before-*` and `after-*`).
