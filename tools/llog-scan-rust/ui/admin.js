// LatticeLog console, administration (server only). Loaded after app.js and built on its helpers (h, statCard,
// toast, num, bytes, state). Everything the server returns is data: it is shown with textContent, never as markup.
// Destructive actions ask for the namespace name to be typed again; secrets are shown once and never stored.
"use strict";

const ADMIN_SECTIONS = [
  ["overview", "Infrastructure", "Server health, ingestion, capacity and alerts"],
  ["namespaces", "Namespaces", "Create, configure, disable, delete and recover namespaces"],
  ["access", "Access", "Tokens, permissions, expiry, rotation and the audit log"],
  ["retention", "Retention", "Policies per namespace, the server default, previews and legal holds"],
  ["backups", "Backup & recovery", "Backups, verification and restores"],
  ["operations", "Operations", "Scheduled jobs, runs and failures"],
  ["storage", "Storage", "Where the data lives and how much"],
  ["availability", "High availability", "Replication and its limits"],
  ["security", "Security", "Encryption, credentials and server-wide settings"],
];

const adm = {
  me: null,          // /v1/whoami
  section: loadSession("ll-admin") || "overview",
  seq: 0,
};

async function adminApi(method, path, params = {}, body) {
  const url = new URL(path, location.origin);
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") url.searchParams.set(k, v);
  const init = { method, headers: { Authorization: "Bearer " + state.token } };
  if (body !== undefined) { init.headers["Content-Type"] = "application/json"; init.body = JSON.stringify(body); }
  const resp = await fetch(url, init);
  const data = await resp.json().catch(() => ({}));
  if (!resp.ok) {
    const err = new Error(data.message || data.error || `HTTP ${resp.status}`);
    err.status = resp.status;
    err.code = data.error || "";
    throw err;
  }
  return data;
}

/** Shows the Admin tab when the token is an administrator of a server that has the administrative API. */
async function adminProbe() {
  const tab = document.querySelector('#tabs [data-view="admin"]');
  adm.me = null;
  try {
    const me = await adminApi("GET", "/v1/whoami");
    if (me.scopes?.includes("admin") && me.features?.admin_api) adm.me = me;
  } catch { /* a per-user service or an older server: no administration here */ }
  tab.hidden = !adm.me;
  if (!adm.me && state.view === "admin") switchView("sources");
}

const when = (iso) => (iso ? fmtFull(toMs(iso)) : "–");
const badge = (text, cls = "") => h("span", { class: `badge ${cls}`, text });
const STATE_CLASS = { active: "ok", disabled: "warn", deleting: "bad", deleted: "bad", revoked: "bad", expired: "warn", succeeded: "ok", failed: "bad", interrupted: "warn", cancelled: "warn", started: "live" };
const stateBadge = (s) => badge(s || "active", STATE_CLASS[s || "active"] || "");

function section(title, intro, ...body) {
  return h("section", { class: "adm-section" },
    h("div", { class: "adm-head" }, h("h2", { text: title }), intro ? h("p", { class: "muted small", text: intro }) : null),
    ...body);
}

function table(headers, rows, empty) {
  if (!rows.length) return h("div", { class: "card adm-empty muted", text: empty });
  return h("div", { class: "table-wrap card" },
    h("table", { class: "plain adm-table" },
      h("thead", {}, h("tr", {}, ...headers.map((x) => h("th", { class: x.startsWith("#") ? "num" : "", text: x.replace(/^#/, "") })))),
      h("tbody", {}, ...rows)));
}

function notAvailable(title, text) {
  return h("div", { class: "card adm-na" }, badge("not available", "warn"), h("strong", { text: title }), h("p", { class: "muted small", text }));
}

function loading(main) {
  main.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spinner" }), "Loading…"));
}

function failed(main, err) {
  main.replaceChildren(h("div", { class: "card adm-error", role: "alert" },
    h("strong", { text: "Could not load this section" }), h("p", { class: "muted", text: err.message }),
    h("button", { type: "button", onclick: () => renderAdmin() }, "Try again")));
}

/** Runs an action, reports it, and redraws the section. */
async function act(label, fn) {
  try {
    const out = await fn();
    toast(label);
    await renderAdmin(true);
    return out;
  } catch (err) {
    toast(`${label} failed: ${err.message}`);
    return null;
  }
}

// ------------------------------------------------------------------ dialogs

function dialog(title, body, actions) {
  const d = h("dialog", { class: "card adm-dialog", "aria-label": title },
    h("h2", { text: title }), body, h("div", { class: "row-end" }, ...actions));
  d.addEventListener("close", () => d.remove());
  document.body.append(d);
  d.showModal();
  return d;
}

/** Asks for the namespace (or other) name to be typed before a destructive action. */
function confirmTyped(title, text, expected, verb, run) {
  const input = h("input", { "aria-label": `Type ${expected} to confirm`, placeholder: expected, autocomplete: "off", spellcheck: "false" });
  const go = h("button", { type: "button", class: "danger", disabled: true }, verb);
  input.addEventListener("input", () => { go.disabled = input.value !== expected; });
  const d = dialog(title, h("div", { class: "adm-form" }, h("p", { text }), h("label", { class: "field" }, h("span", {}, "Type ", h("code", { text: expected }), " to confirm"), input)),
    [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, "Cancel"), go]);
  go.addEventListener("click", async () => { d.close(); await run(); });
  input.focus();
}

function confirmPlain(title, text, verb, run) {
  const go = h("button", { type: "button", class: "danger" }, verb);
  const d = dialog(title, h("p", { text }), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, "Cancel"), go]);
  go.addEventListener("click", async () => { d.close(); await run(); });
  go.focus();
}

/** A new secret, shown once. */
function showSecret(result) {
  const box = h("code", { class: "adm-secret", text: result.token });
  const d = dialog("Copy the new token now", h("div", { class: "adm-form" },
    h("p", { text: "This is the only time the token is shown. LatticeLog keeps only its SHA-256." }), box,
    h("p", { class: "muted small", text: `${result.id} · ${result.scopes.join(", ")} · ${result.namespaces.join(", ")}${result.expires ? ` · expires ${when(result.expires)}` : ""}` })),
  [h("button", { type: "button", onclick: () => navigator.clipboard?.writeText(result.token).then(() => toast("Token copied")) }, "Copy"),
    h("button", { type: "button", class: "primary", onclick: () => d.close() }, "Done")]);
}

function field(label, input, hint) {
  return h("label", { class: "field" }, h("span", { text: label }), input, hint ? h("span", { class: "muted small", text: hint }) : null);
}

function form(title, fields, submit, onsubmit) {
  const el = h("form", { class: "card adm-form", "aria-label": title }, h("h3", { text: title }), ...fields,
    h("div", { class: "row-end" }, h("button", { type: "submit", class: "primary" }, submit)));
  el.addEventListener("submit", async (e) => { e.preventDefault(); await onsubmit(); });
  return el;
}

const input = (attrs = {}) => h("input", { autocomplete: "off", spellcheck: "false", ...attrs });
const numberOrNull = (el) => (el.value.trim() === "" ? null : Number(el.value));

// ------------------------------------------------------------------ the view

function renderAdminShell() {
  const nav = h("nav", { class: "adm-nav card", "aria-label": "Administration sections" },
    ...ADMIN_SECTIONS.map(([key, label, hint]) => h("button", {
      type: "button", class: adm.section === key ? "active" : "", "aria-current": adm.section === key ? "page" : null, title: hint,
      onclick: () => { adm.section = key; saveSession("ll-admin", key); renderAdmin(); },
    }, label)));
  const main = h("div", { class: "adm-main", id: "adm-main", tabindex: "-1" });
  $("view-admin").replaceChildren(h("div", { class: "adm" }, nav, main));
  return main;
}

async function renderAdmin(quiet = false) {
  if (!adm.me) return;
  const main = quiet && $("adm-main") ? $("adm-main") : renderAdminShell();
  const seq = ++adm.seq;
  if (!quiet) loading(main);
  try {
    const content = await ADMIN_RENDER[adm.section]();
    if (seq !== adm.seq) return;
    main.replaceChildren(content);
  } catch (err) {
    if (seq === adm.seq) failed(main, err);
  }
}

// ------------------------------------------------------------------ infrastructure overview

async function renderOverview() {
  const o = await adminApi("GET", "/v1/admin/overview");
  const hot = o.storage.hot;
  const used = hot.disk_total ? 1 - hot.disk_free / hot.disk_total : null;
  const critical = o.alerts.filter((a) => a.level === "critical").length;
  const cards = h("div", { class: "cards" },
    statCard("Server", o.server.status === "ok" ? "Healthy" : "Degraded", `version ${o.server.version}`, o.server.status === "ok" ? "" : "error"),
    statCard("Ingestion", o.ingest.records_per_second === null ? "–" : `${num(Math.round(o.ingest.records_per_second))}/s`, "records per second, last minute"),
    statCard("Records", num(o.namespaces.records), `${num(o.namespaces.count)} namespaces`),
    statCard("Hot storage", bytes(o.namespaces.bytes), "segments on the local disk"),
    statCard("Disk free", hot.disk_free === null ? "–" : bytes(hot.disk_free), used === null ? "" : `${Math.round(used * 100)} % of the data disk used`, used !== null && used > 0.9 ? "warn" : ""),
    statCard("Alerts", num(o.alerts.length), critical ? `${critical} critical` : "none critical", critical ? "error" : o.alerts.length ? "warn" : ""));
  const alerts = table(["Level", "Alert", "Target"], o.alerts.map((a) => h("tr", {},
    h("td", {}, badge(a.level, a.level === "critical" ? "bad" : a.level === "warning" ? "warn" : "")),
    h("td", { text: a.message }), h("td", { class: "mono", text: a.target || "" }))), "No alerts.");
  const runs = runsTable(o.operations.recent, "No job has run yet.");
  const replication = Object.entries(o.replication || {});
  return section("Infrastructure", "The state of this server, measured now.", cards,
    h("h3", { class: "adm-sub", text: "Alerts" }), alerts,
    h("h3", { class: "adm-sub", text: "Latest jobs" }), runs,
    h("p", { class: "muted small" }, `Jobs since start: ${num(o.operations.succeeded)} succeeded, ${num(o.operations.failed)} failed, ${num(o.operations.interrupted)} interrupted by a restart. `,
      replication.length ? `Replicating ${replication.length} namespace(s).` : "No replica configured."));
}

// ------------------------------------------------------------------ namespaces

function quotaBar(ns) {
  const used = ns.usage?.quota_used;
  if (used === null || used === undefined) return h("span", { class: "muted", text: ns.quota?.max_mb ? "" : "no quota" });
  const pct = Math.min(100, Math.round(used * 100));
  return h("span", { class: "adm-quota", title: `${pct} % of ${ns.quota.max_mb} MB` },
    h("span", { class: "track" }, h("span", { class: `fill ${pct >= 100 ? "bad" : pct >= 80 ? "warn" : ""}`, style: null })), `${pct} %`);
}

function policyText(p) {
  if (!p) return "";
  return [p.max_age ? `older than ${p.max_age}` : "", p.max_mb ? `over ${num(p.max_mb)} MB` : "", p.archive ? "archived first" : ""].filter(Boolean).join(" · ");
}

async function renderNamespaces() {
  const { namespaces } = await adminApi("GET", "/v1/admin/namespaces");
  const rows = namespaces.map((ns) => {
    const row = h("tr", { class: "click", tabindex: "0", onclick: () => namespaceDialog(ns), onkeydown: (e) => { if (e.key === "Enter") namespaceDialog(ns); } },
      h("td", { class: "mono", text: ns.name }),
      h("td", {}, stateBadge(ns.state), ns.legal_hold ? badge("legal hold", "warn") : null),
      h("td", { class: "num", text: ns.usage ? num(ns.usage.records) : "" }),
      h("td", { class: "num", text: ns.usage ? bytes(ns.usage.bytes) : "" }),
      h("td", {}, quotaBar(ns)),
      h("td", { text: (ns.services || []).slice(0, 3).join(", ") + ((ns.services || []).length > 3 ? ` +${ns.services.length - 3}` : "") }),
      h("td", { class: "small", text: ns.usage?.last_time ? when(ns.usage.last_time) : "" }));
    return row;
  });
  // Draw the quota fills after creation (no inline style attributes are needed for the CSP; width is set as a property).
  for (const [i, ns] of namespaces.entries()) {
    const fill = rows[i].querySelector(".adm-quota .fill");
    if (fill) fill.style.width = `${Math.min(100, Math.round((ns.usage?.quota_used || 0) * 100))}%`;
  }
  const name = input({ placeholder: "company/project/environment", "aria-label": "Namespace name", required: true });
  const desc = input({ placeholder: "optional" });
  const create = form("Create a namespace", [
    field("Name", name, "1 to 3 segments of lowercase letters, digits, dots, dashes or underscores: company/project/environment"),
    field("Description", desc)], "Create", () => act("Namespace created", () => adminApi("POST", "/v1/admin/namespaces", {}, { name: name.value.trim(), description: desc.value })));
  return section("Namespaces", "Each namespace is a separate store. Click one to configure it.",
    table(["Namespace", "State", "#Records", "#Size", "Quota", "Services", "Last record"], rows, "No namespaces yet. Producers create one on their first batch, or create one here."),
    create);
}

function namespaceDialog(ns) {
  const desc = input({ value: ns.description || "" });
  const maxMb = input({ type: "number", min: "1", value: ns.quota?.max_mb ?? "" });
  const rate = input({ type: "number", min: "1", step: "any", value: ns.quota?.records_per_second ?? "" });
  const age = input({ placeholder: "e.g. 30d", value: ns.retention?.max_age || "" });
  const keepMb = input({ type: "number", min: "1", value: ns.retention?.max_mb ?? "" });
  const archive = h("input", { type: "checkbox" }); archive.checked = !!ns.retention?.archive;
  const hold = h("input", { type: "checkbox" }); hold.checked = !!ns.legal_hold;
  const save = async () => {
    const body = { description: desc.value, quota: { max_mb: numberOrNull(maxMb), records_per_second: numberOrNull(rate) }, legal_hold: hold.checked };
    if (age.value.trim() || keepMb.value.trim()) body.retention = { max_age: age.value.trim() || null, max_mb: numberOrNull(keepMb), archive: archive.checked };
    else body.clear_retention = true;
    for (const k of Object.keys(body.quota)) if (body.quota[k] === null) delete body.quota[k];
    if (body.retention) for (const k of ["max_age", "max_mb"]) if (body.retention[k] === null) delete body.retention[k];
    d.close();
    await act("Namespace saved", () => adminApi("PATCH", "/v1/admin/namespace", { ns: ns.name }, body));
  };
  const actions = [];
  if (ns.state === "active") actions.push(h("button", { type: "button", onclick: () => { d.close(); confirmPlain("Disable namespace", `${ns.name} will refuse new records. Reading keeps working.`, "Disable", () => act("Namespace disabled", () => adminApi("POST", "/v1/admin/namespace/disable", { ns: ns.name }))); } }, "Disable"));
  if (ns.state === "disabled") actions.push(h("button", { type: "button", onclick: () => { d.close(); act("Namespace enabled", () => adminApi("POST", "/v1/admin/namespace/enable", { ns: ns.name })); } }, "Enable"));
  if (ns.state === "active" || ns.state === "disabled") actions.push(h("button", { type: "button", class: "danger", disabled: ns.legal_hold, title: ns.legal_hold ? "Lift the legal hold first" : null, onclick: () => { d.close(); confirmTyped("Delete namespace", `${ns.name} moves to the trash and stops accepting records. It can be recovered until the trash is purged. Backups, archives and replicas keep their copies.`, ns.name, "Delete", () => act("Namespace moved to the trash", () => adminApi("POST", "/v1/admin/namespace/delete", { ns: ns.name, confirm: ns.name }))); } }, "Delete…"));
  if (ns.state === "deleted") {
    actions.push(h("button", { type: "button", onclick: () => { d.close(); act("Namespace recovered", () => adminApi("POST", "/v1/admin/namespace/recover", { ns: ns.name })); } }, "Recover"));
    actions.push(h("button", { type: "button", class: "danger", onclick: () => { d.close(); confirmTyped("Purge namespace", `Every record of ${ns.name} in the trash is removed for good. This cannot be undone.`, ns.name, "Purge", () => act("Namespace purged", () => adminApi("POST", "/v1/admin/namespace/purge", { ns: ns.name, confirm: ns.name }))); } }, "Purge…"));
  }
  const u = ns.usage || {};
  const facts = h("dl", { class: "kv" }, ...[
    ["state", ns.state], ["records", u.records !== undefined ? num(u.records) : ""], ["size", u.bytes !== undefined ? bytes(u.bytes) : ""],
    ["segments", u.segments !== undefined ? `${u.segments} (${u.sealed_segments} sealed)` : ""], ["producers", u.producers ?? ""],
    ["services", (ns.services || []).join(", ")], ["first record", when(u.first_time)], ["last record", when(u.last_time)],
    ["created", ns.created ? when(ns.created) : "on first batch"], ["deleted", ns.deleted_at ? when(ns.deleted_at) : ""],
  ].filter(([, v]) => v !== "" && v !== "–").flatMap(([k, v]) => [h("dt", { text: k }), h("dd", {}, h("span", { text: String(v) }))]));
  const editable = ns.state !== "deleted";
  const d = dialog(ns.name, h("div", { class: "adm-form adm-wide" }, facts,
    editable ? h("div", { class: "adm-grid" },
      field("Description", desc), field("Storage quota (MB)", maxMb, "ingestion is refused above it"), field("Rate quota (records/s)", rate, "for all producers together"),
      field("Delete records older than", age, "sealed segments only; e.g. 7d, 30d, 52w"), field("Keep at most (MB)", keepMb),
      h("label", { class: "check" }, archive, " Archive before deleting"), h("label", { class: "check" }, hold, " Legal hold: never delete or erase")) : null),
  [...actions, h("span", { class: "spacer" }), h("button", { type: "button", class: "ghost", onclick: () => d.close() }, "Close"),
    editable ? h("button", { type: "button", class: "primary", onclick: save }, "Save") : null].filter(Boolean));
}

// ------------------------------------------------------------------ access

async function renderAccess() {
  const [{ tokens }, audit, { namespaces }] = await Promise.all([
    adminApi("GET", "/v1/admin/tokens"), adminApi("GET", "/v1/admin/audit", { limit: 100 }), adminApi("GET", "/v1/admin/namespaces")]);
  const rows = tokens.map((t) => h("tr", {},
    h("td", { class: "mono", text: t.id }), h("td", {}, stateBadge(t.state), t.source === "file" ? badge("tokens file") : null),
    h("td", { text: t.scopes.join(", ") }), h("td", { class: "mono small", text: t.namespaces.join(", ") }),
    h("td", { class: "small", text: t.expires ? when(t.expires) : "never" }), h("td", { class: "small", text: t.description || t.note || "" }),
    h("td", { class: "row-end" }, t.source === "managed" && t.state === "active" ? [
      h("button", { type: "button", class: "small", onclick: () => confirmPlain("Rotate token", `A new secret replaces ${t.id}; the old one stops working now.`, "Rotate", async () => { const r = await act("Token rotated", () => adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/rotate`, {}, {})); if (r) showSecret(r); }) }, "Rotate"),
      h("button", { type: "button", class: "small danger", onclick: () => confirmPlain("Revoke token", `${t.id} stops working at once. This cannot be undone.`, "Revoke", () => act("Token revoked", () => adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/revoke`)))}, "Revoke")] : null)));
  const scopes = ["read", "ingest", "admin"].map((s) => { const c = h("input", { type: "checkbox", value: s }); c.checked = s === "ingest"; return [s, c]; });
  const nsInput = input({ placeholder: "acme/web/prod", list: "adm-ns-list" });
  const list = h("datalist", { id: "adm-ns-list" }, ...namespaces.map((n) => h("option", { value: n.name })));
  const producers = input({ placeholder: "* (any)" });
  const expires = input({ placeholder: "e.g. 90d (never when empty)" });
  const descr = input({ placeholder: "what uses it" });
  const create = form("Issue a token", [
    h("fieldset", { class: "adm-scopes" }, h("legend", { text: "Scopes" }), ...scopes.map(([s, c]) => h("label", { class: "check" }, c, ` ${s}`))),
    field("Namespaces (comma separated)", nsInput, "a token never reaches further than yours"), list,
    field("Producers (comma separated)", producers), field("Expires in", expires), field("Description", descr)],
  "Issue token", async () => {
    const body = {
      scopes: scopes.filter(([, c]) => c.checked).map(([s]) => s),
      namespaces: nsInput.value.split(",").map((s) => s.trim()).filter(Boolean),
      description: descr.value || undefined,
    };
    if (producers.value.trim()) body.producers = producers.value.split(",").map((s) => s.trim()).filter(Boolean);
    if (expires.value.trim()) body.expires_in = expires.value.trim();
    const r = await act("Token issued", () => adminApi("POST", "/v1/admin/tokens", {}, body));
    if (r) showSecret(r);
  });
  const auditRows = audit.entries.map((e) => h("tr", {},
    h("td", { class: "small", text: e.tampered ? "" : when(e.time) }),
    h("td", { class: "mono small", text: e.tampered ? "checksum mismatch" : e.actor || "" }),
    h("td", {}, e.tampered ? badge("tampered", "bad") : badge(e.action || `${e.method} ${e.status}`, e.status >= 400 ? "warn" : "")),
    h("td", { class: "mono small", text: e.target || e.path || "" }), h("td", { class: "mono small", text: e.namespace || e.remote || "" })));
  return section("Access", "Managed tokens are stored as SHA-256 hashes; the secret is shown only when it is issued or rotated.",
    table(["Token", "State", "Scopes", "Namespaces", "Expires", "Purpose", ""], rows, "No tokens."), create,
    h("h3", { class: "adm-sub", text: "Audit log" }),
    table(["Time", "Actor", "Action", "Target", "Namespace / client"], auditRows, "No audit entries yet."),
    audit.dropped ? h("p", { class: "error-text", text: `${audit.dropped} audit events were dropped.` }) : null);
}

// ------------------------------------------------------------------ retention

async function renderRetention() {
  const [{ namespaces }, settings] = await Promise.all([adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/settings")]);
  const rows = namespaces.filter((n) => n.state !== "deleted").map((ns) => h("tr", {},
    h("td", { class: "mono", text: ns.name }),
    h("td", { text: ns.legal_hold ? "suspended (legal hold)" : policyText(ns.retention) || (settings.default_retention ? `server default: ${policyText(settings.default_retention)}` : "keep everything") }),
    h("td", { class: "num", text: ns.usage ? bytes(ns.usage.bytes) : "" }),
    h("td", { class: "row-end" }, h("button", { type: "button", class: "small", disabled: ns.legal_hold, onclick: () => previewRetention(ns.name) }, "Preview"))));
  const age = input({ placeholder: "e.g. 30d", value: settings.default_retention?.max_age || "" });
  const mb = input({ type: "number", min: "1", value: settings.default_retention?.max_mb ?? "" });
  const defaults = form("Server default policy", [field("Delete records older than", age), field("Keep at most (MB per namespace)", mb),
    h("p", { class: "muted small", text: "Applies to namespaces without their own policy, when a retention job runs. Set a namespace's own policy from Namespaces." })],
  "Save default", () => {
    const next = { ...settings, default_retention: age.value.trim() || mb.value.trim() ? { max_age: age.value.trim() || undefined, max_mb: numberOrNull(mb) ?? undefined, archive: false } : null };
    return act("Default policy saved", () => adminApi("PUT", "/v1/admin/settings", {}, next));
  });
  return section("Retention", "Retention removes whole sealed segments whose newest record is older than the limit, or the oldest segments over a size. The segment being written is never removed, and nothing under legal hold is.",
    table(["Namespace", "Policy", "#Size", ""], rows, "No namespaces."),
    adm.me.global ? defaults : null,
    h("div", { class: "notice info" }, "Policies by severity, service or attribute are not available: they need segments split by those values first, so that no record that must be kept shares a segment with records to delete. Run retention on a schedule from Operations (job kind ", h("code", { text: "retention" }), ")."));
}

async function previewRetention(ns) {
  try {
    const r = await adminApi("POST", "/v1/admin/retention", { ns, dry_run: "true" });
    const rows = r.deleted.map((s) => h("tr", {}, h("td", { class: "mono", text: s.segment_id }), h("td", { text: s.reason }), h("td", { class: "num", text: num(s.records) }), h("td", { class: "num", text: bytes(s.bytes) }), h("td", { class: "small", text: when(s.max_time) })));
    const apply = h("button", { type: "button", class: "danger", disabled: !r.segments }, "Apply now…");
    const d = dialog(`Retention preview · ${ns}`, h("div", { class: "adm-form adm-wide" },
      h("p", { text: r.segments ? `${num(r.records)} records in ${r.segments} segment(s), ${bytes(r.bytes)}, would be removed.` : "Nothing would be removed now." }),
      r.segments ? table(["Segment", "Reason", "#Records", "#Size", "Newest record"], rows, "") : null),
    [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, "Close"), apply]);
    apply.addEventListener("click", () => { d.close(); confirmTyped("Apply retention", `${num(r.records)} records of ${ns} are deleted (archived first when the policy says so).`, ns, "Delete records", () => act("Retention applied", () => adminApi("POST", "/v1/admin/retention", { ns }))); });
  } catch (err) { toast(`Preview failed: ${err.message}`); }
}

// ------------------------------------------------------------------ backups

async function renderBackups() {
  if (!adm.me.features.backups) {
    return section("Backup & recovery", "", notAvailable("No backup directory", "Start the server with --backup-dir (or LATTICELOG_BACKUP_DIR) to take backups. Restoring by hand is described in the runbook."));
  }
  const { namespaces } = await adminApi("GET", "/v1/admin/namespaces");
  const live = namespaces.filter((n) => n.state !== "deleted");
  const pick = h("select", { "aria-label": "Namespace" }, ...live.map((n) => h("option", { value: n.name, text: n.name })));
  if (adm.backupNs && live.some((n) => n.name === adm.backupNs)) pick.value = adm.backupNs;
  const holder = h("div", {});
  const remoteNote = h("p", { class: "muted small" });
  const load = async () => {
    adm.backupNs = pick.value;
    if (!pick.value) { holder.replaceChildren(h("div", { class: "card adm-empty muted", text: "No namespaces." })); return; }
    holder.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spinner" }), "Loading…"));
    const ns = pick.value;
    const { backups, remote } = await adminApi("GET", "/v1/admin/backups", { ns });
    const verify = async (b, source) => {
      try {
        const r = await adminApi("POST", "/v1/admin/backups/verify", source === "remote" ? { ns, backup: b.backup, source, deep: true } : { ns, backup: b.backup });
        toast(!r.ok ? `Verification failed: ${r.issues.length} issue(s): ${r.issues.map((i) => i.message).join("; ")}`
          : source === "remote" ? `Remote copy verified: ${r.files} files, every SHA-256 matches`
          : r.encrypted && !r.contents_checked ? "Hashes match; the key for this backup is not loaded, so its contents were not checked" : `Verified: ${num(r.records)} records`);
      } catch (err) { toast(err.message); }
    };
    const copies = (b) => h("td", { class: "small" }, b.local ? badge("local", "ok") : null, b.remote ? badge("remote", "ok") : remote && b.local ? badge("not uploaded", "warn") : null);
    remoteNote.textContent = remote ? `Remote copy: ${remote}. Each backup is uploaded after it is verified; a failed upload is retried by the next backup.` : "No remote copy (start the server with --remote-backup to copy backups to S3-compatible storage).";
    holder.replaceChildren(table(["Backup", "Created", "Copies", "Encrypted", "#Records", "#Size", "#Reused", ""], backups.map((b) => h("tr", {},
      h("td", { class: "mono small", text: b.backup }), h("td", { class: "small", text: when(b.created) }), copies(b),
      h("td", { class: "small" }, b.key_id ? h("span", { class: "mono", title: "Key ID", text: b.key_id }) : badge("no", "warn")),
      h("td", { class: "num", text: b.records === null || b.records === undefined ? "" : num(b.records) }), h("td", { class: "num", text: bytes(b.bytes) }),
      h("td", { class: "num", text: b.reused_bytes ? bytes(b.reused_bytes) : "" }),
      h("td", { class: "row-end" },
        b.local ? h("button", { type: "button", class: "small", onclick: () => verify(b, "local") }, "Verify") : null,
        b.remote ? h("button", { type: "button", class: "small", title: "Downloads every file of the remote copy and checks its SHA-256", onclick: () => verify(b, "remote") }, "Verify remote") : null,
        h("button", { type: "button", class: "small", onclick: () => restoreDialog(ns, b.backup, b.local, b.remote) }, "Restore…")))), "No backups of this namespace yet."));
  };
  pick.addEventListener("change", () => load().catch((err) => toast(err.message)));
  const toolbar = h("div", { class: "toolbar" }, pick,
    h("button", { type: "button", class: "primary", onclick: () => act("Backup taken", () => adminApi("POST", "/v1/admin/backup", { ns: pick.value })) }, "Back up now"),
    h("span", { class: "muted small", text: "Schedule backups, checks and restore drills from Operations." }));
  queueMicrotask(() => load().catch((err) => toast(err.message)));
  return section("Backup & recovery", "Backups copy every segment and verify it by reading it back; segments already in the previous backup are shared, not copied again. Each backup is complete on its own.",
    toolbar, holder, remoteNote,
    h("p", { class: "muted small", text: "RPO without a replica is the time since the last backup (plus what producers still hold in their queues). The restore drill job measures the restore time of the newest backup." }));
}

function restoreDialog(from, backup, local = true, remote = false) {
  const target = input({ value: `${from}-restored`, "aria-label": "Restore as namespace" });
  const source = h("select", { "aria-label": "Restore from" },
    local ? h("option", { value: "local", text: "Local copy" }) : null,
    remote ? h("option", { value: "remote", text: "Remote copy (downloaded, every SHA-256 checked)" }) : null);
  const go = h("button", { type: "button", class: "primary" }, "Restore");
  // On a server that encrypts its backups, a backup that is not encrypted cannot have its manifest authenticated.
  const plain = adm.me.features.encrypted_backups ? h("input", { type: "checkbox", "aria-label": "Accept a backup that is not encrypted" }) : null;
  const d = dialog("Restore a backup", h("div", { class: "adm-form" },
    h("p", { text: `Backup ${backup} of ${from} is verified, then copied in as a new namespace. An existing namespace is never overwritten: delete it first to restore under its own name.` }),
    field("Restore as", target), field("Restore from", source),
    plain ? field("Accept a backup that is not encrypted (its manifest cannot be authenticated)", plain) : null), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, "Cancel"), go]);
  go.addEventListener("click", () => {
    const ns = target.value.trim();
    const query = source.value === "remote" ? { ns, from, backup, confirm: ns, source: "remote" } : { ns, from, backup, confirm: ns };
    if (plain && plain.checked) query.allow_plaintext = "true";
    d.close();
    confirmTyped("Restore", `${ns} is created from the backup.`, ns, "Restore", () => act("Backup restored", () => adminApi("POST", "/v1/admin/namespace/restore", query)));
  });
}

// ------------------------------------------------------------------ operations

function runsTable(runs, empty) {
  return table(["Time", "Job", "Kind", "Outcome", "#Seconds", "Detail"], runs.map((r) => h("tr", {},
    h("td", { class: "small", text: when(r.time) }), h("td", { class: "mono small", text: r.job }), h("td", { text: r.kind }),
    h("td", {}, stateBadge(r.state)), h("td", { class: "num", text: r.seconds === undefined ? "" : r.seconds.toFixed(2) }),
    h("td", { class: "small", text: r.error?.message || r.message || (r.retry_at ? `retry at ${when(r.retry_at)}` : "") }))), empty);
}

const JOB_KINDS = [["retention", "Apply retention policies"], ["backup", "Back up"], ["verify", "Verify stored data"], ["verify_backups", "Verify backups"], ["restore_test", "Restore drill"], ["compact", "Compact segments"], ["purge_trash", "Purge expired trash"]];

async function renderOperations() {
  const [{ jobs }, { runs }, { namespaces }] = await Promise.all([adminApi("GET", "/v1/admin/jobs"), adminApi("GET", "/v1/admin/runs", { limit: 50 }), adminApi("GET", "/v1/admin/namespaces")]);
  const schedule = (j) => j.schedule.cron ? `cron ${j.schedule.cron} (UTC)` : j.schedule.every ? `every ${j.schedule.every}` : "manual";
  const rows = jobs.map((j) => h("tr", {},
    h("td", { class: "mono small", text: j.id }), h("td", { text: j.kind }), h("td", { class: "mono small", text: j.namespace }),
    h("td", { class: "small", text: schedule(j) }), h("td", { class: "small", text: j.enabled ? when(j.status.next_due) : "disabled" }),
    h("td", {}, j.running ? badge("running", "live") : j.status.last_outcome ? stateBadge(j.status.last_outcome) : badge("never run"), j.status.attempts ? badge(`retry ${j.status.attempts}/${j.max_retries}`, "warn") : null),
    h("td", { class: "row-end" },
      j.running ? h("button", { type: "button", class: "small", onclick: () => act("Cancellation requested", () => adminApi("POST", `/v1/admin/jobs/${j.id}/cancel`)) }, "Cancel")
        : h("button", { type: "button", class: "small", disabled: !j.enabled, onclick: () => act("Job queued", () => adminApi("POST", `/v1/admin/jobs/${j.id}/run`)) }, "Run now"),
      h("button", { type: "button", class: "small", onclick: () => act(j.enabled ? "Job disabled" : "Job enabled", () => adminApi("PATCH", `/v1/admin/jobs/${j.id}`, {}, { enabled: !j.enabled })) }, j.enabled ? "Disable" : "Enable"),
      h("button", { type: "button", class: "small danger", disabled: j.running, onclick: () => confirmPlain("Delete job", `${j.id} (${j.kind}) is removed. Its history stays.`, "Delete", () => act("Job deleted", () => adminApi("DELETE", `/v1/admin/jobs/${j.id}`))) }, "Delete"))));
  const kind = h("select", { "aria-label": "Kind" }, ...JOB_KINDS.map(([k, l]) => h("option", { value: k, text: l })));
  const nsSel = h("select", { "aria-label": "Namespace" }, h("option", { value: "*", text: "Every namespace I administer" }), ...namespaces.filter((n) => n.state !== "deleted").map((n) => h("option", { value: n.name, text: n.name })));
  const mode = h("select", { "aria-label": "Schedule" }, h("option", { value: "every", text: "Every" }), h("option", { value: "cron", text: "Cron (UTC)" }), h("option", { value: "manual", text: "Manual only" }));
  const when_ = input({ value: "1d", "aria-label": "Interval or cron expression" });
  mode.addEventListener("change", () => { when_.disabled = mode.value === "manual"; when_.value = mode.value === "cron" ? "30 2 * * *" : mode.value === "every" ? "1d" : ""; });
  const keep = input({ type: "number", min: "1", placeholder: "backups to keep" });
  const remoteOn = adm.me.features.remote_backups;
  const drill = h("select", { "aria-label": "Restore drill source", disabled: !remoteOn }, h("option", { value: "local", text: "Local copy" }), h("option", { value: "remote", text: "Remote copy" }));
  const depth = h("select", { "aria-label": "Remote verification", disabled: !remoteOn }, h("option", { value: "sizes", text: "Every object exists with its size" }), h("option", { value: "deep", text: "Download and check every SHA-256" }));
  const create = form("Schedule a job", [h("div", { class: "adm-grid" }, field("Kind", kind), field("Namespace", nsSel), field("Schedule", mode), field("Interval or cron", when_, "1d, 6h, 15m · or five cron fields"), field("Keep (backups)", keep, "local and remote"),
    field("Restore drill from", drill, remoteOn ? "" : "no remote copy configured"), field("Remote backup check", depth, remoteOn ? "verify-backups jobs" : "no remote copy configured"))],
    "Create job", () => {
      const body = { kind: kind.value, namespace: kind.value === "purge_trash" ? "*" : nsSel.value };
      if (mode.value !== "manual") body[mode.value] = when_.value.trim();
      if (kind.value === "backup" && keep.value) body.options = { keep: Number(keep.value) };
      if (kind.value === "restore_test" && drill.value === "remote") body.options = { source: "remote" };
      if (kind.value === "verify_backups" && depth.value === "deep") body.options = { deep: true };
      return act("Job created", () => adminApi("POST", "/v1/admin/jobs", {}, body));
    });
  return section("Operations", "Jobs run one at a time by default, outside the ingestion path. A run interrupted by a restart is recorded and retried; failures retry with backoff (30 s, 1 min, 2 min…) and then raise an alert.",
    table(["Job", "Kind", "Namespace", "Schedule", "Next run", "Last outcome", ""], rows, "No jobs. Create one below."), create,
    h("h3", { class: "adm-sub", text: "Recent runs" }), runsTable(runs.filter((r) => r.state !== "started"), "No runs yet."));
}

// ------------------------------------------------------------------ storage, availability, security

async function renderStorage() {
  const [{ namespaces }, o] = await Promise.all([adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/overview")]);
  const live = namespaces.filter((n) => n.usage).sort((a, b) => b.usage.bytes - a.usage.bytes);
  const max = Math.max(1, ...live.map((n) => n.usage.bytes));
  const bars = h("div", { class: "card bars" }, ...live.map((n) => {
    const fill = h("span", { class: "fill" });
    fill.style.width = `${Math.max(1, Math.round((n.usage.bytes / max) * 100))}%`;
    return h("div", { class: "row", tabindex: "0", title: n.name }, h("span", { class: "key", text: n.name }), h("span", { class: "track" }, fill),
      h("span", { class: "n", text: bytes(n.usage.bytes) }), h("span", { class: "pct", text: `${n.usage.segments} seg` }));
  }));
  const remote = o.storage.remote;
  return section("Storage", "Only the hot tier is queried: segments on this server's disk. Backups and retention archives can also be copied to S3-compatible storage.",
    h("div", { class: "cards" },
      statCard("Hot (local disk)", bytes(o.namespaces.bytes), o.storage.hot.disk_free === null ? "" : `${bytes(o.storage.hot.disk_free)} free`),
      statCard("Archive directory", adm.me.features.archive ? "Configured" : "Off", "retention copies segments here first", adm.me.features.archive ? "" : "warn"),
      statCard("Backups", adm.me.features.backups ? "Configured" : "Off", "see Backup & recovery", adm.me.features.backups ? "" : "warn"),
      statCard("Remote copies (S3)", remote ? "Configured" : "Off", remote ? (remote.location || "set by the server administrator") : "start the server with --remote-backup", remote ? "" : "warn")),
    live.length ? bars : h("div", { class: "card adm-empty muted", text: "No data stored yet." }),
    notAvailable("Warm and cold tiers (S3-compatible object storage)", "Not implemented. Archived segments are kept in the archive directory (and copied to the remote target when one is configured) and can be read with the command-line tools, but the server does not query them. The design is in docs/enterprise."));
}

async function renderAvailability() {
  if (!adm.me.global) {
    return section("High availability", "", h("p", { class: "muted", text: "Replication status is shown to administrators of every namespace." }));
  }
  const ha = await adminApi("GET", "/v1/admin/ha");
  const rows = Object.entries(ha.replication || {}).map(([ns, r]) => h("tr", {},
    h("td", { class: "mono", text: ns }), h("td", {}, stateBadge(r.state === "Running" ? "active" : "failed")),
    h("td", { class: "num", text: r.replicated_through }), h("td", { class: "num", text: num(r.lag_records) }), h("td", { class: "small", text: r.last_error || "" })));
  const roleText = { standalone: "Standalone", primary: "Primary", replica: "Replica", fenced: "Fenced" }[ha.role] || ha.role;
  const roleHint = {
    standalone: "no replica configured (start with --replicate-to, and the replica with --replica)",
    primary: ha.control ? `control plane ${ha.control.state === "Running" ? `sent (revision ${ha.control.revision})` : `not sent: ${ha.control.last_error || "pending"}`}` : "no replica configured",
    replica: `follows epoch ${ha.epoch}; control plane revision ${ha.applied_revision} applied`,
    fenced: `replaced by the primary of epoch ${ha.fenced_by_epoch}; refuses ingestion. Run latticelog-server ha rejoin with the server stopped.`,
  }[ha.role] || "";
  const cards = h("div", { class: "cards" },
    statCard("Role", roleText, roleHint, ha.role === "fenced" ? "warn" : ""),
    statCard("Epoch", String(ha.epoch), ha.promoted_at ? `promoted ${when(ha.promoted_at)}` : "raised by each promotion"),
    statCard("Replicated acknowledgement", ha.role === "primary" && rows.length ? "Available" : "Off", `LatticeLog-Ack: replicated waits up to ${ha.replicated_ack_timeout_seconds} s for the replica`));
  const promote = ha.role === "replica" ? h("div", { class: "card" },
    h("p", { text: "Promote this replica when the primary is lost. From then on it accepts producers, and the old primary is refused as soon as it reaches this server; it has to rejoin as a replica." }),
    h("button", { type: "button", class: "danger", onclick: () => confirmTyped("Promote to primary", "This server becomes the primary with the next epoch. Point the producers here afterwards.", "promote", "Promote", () => act("Promoted", () => adminApi("POST", "/v1/admin/ha/promote", { confirm: "promote" }))) }, "Promote to primary…")) : null;
  return section("High availability", "One primary replicates every namespace and its configuration to one replica. Promotion is manual; epochs keep an old primary from writing once a replica has been promoted.",
    cards, promote,
    ha.role === "primary" || rows.length ? table(["Namespace", "State", "#Replicated through", "#Lag (records)", "Last error"], rows, "Nothing replicated yet.") : null,
    notAvailable("Automatic failover and quorum writes", "Not implemented: promotion is a manual decision, and there is one replica. An old primary that cannot reach the promoted server keeps acknowledging writes sent with the default acknowledgement until it does; writes sent with LatticeLog-Ack: replicated are never confirmed by it. See docs/operations/replication.md."));
}

async function renderSecurity() {
  const [settings, { tokens }, o] = await Promise.all([adminApi("GET", "/v1/admin/settings"), adminApi("GET", "/v1/admin/tokens"), adminApi("GET", "/v1/admin/overview")]);
  const enc = o.storage.encryption || {};
  const active = tokens.filter((t) => t.state === "active");
  const explicit = h("input", { type: "checkbox" }); explicit.checked = settings.require_explicit_namespaces;
  const trash = input({ type: "number", min: "0", max: "3650", value: settings.trash_days });
  const minFree = input({ type: "number", min: "1", value: settings.min_free_mb ?? "" });
  const jobs = input({ type: "number", min: "1", max: "8", value: settings.max_concurrent_jobs });
  const form_ = adm.me.global ? form("Server settings", [
    h("label", { class: "check" }, explicit, " Only accept records for namespaces created here"),
    h("div", { class: "adm-grid" }, field("Days a deleted namespace stays recoverable", trash), field("Alert below this free disk (MB)", minFree), field("Jobs at the same time", jobs))],
  "Save settings", () => act("Settings saved", () => adminApi("PUT", "/v1/admin/settings", {}, { ...settings, require_explicit_namespaces: explicit.checked, trash_days: Number(trash.value), min_free_mb: numberOrNull(minFree), max_concurrent_jobs: Number(jobs.value) }))) : null;
  return section("Security", "",
    h("div", { class: "cards" },
      statCard("Active tokens", num(active.length), `${active.filter((t) => t.scopes.includes("admin")).length} with admin`),
      statCard("Expiring tokens", num(active.filter((t) => t.expires).length), "have an expiry date"),
      statCard("Your token", adm.me.id, `${adm.me.scopes.join(", ")} · ${adm.me.global ? "every namespace" : adm.me.namespaces.join(", ")}`),
      statCard("Backup and archive encryption", enc.backups_and_archives ? "On" : "Off",
        enc.backups_and_archives ? `XChaCha20-Poly1305${enc.key_id ? ` · key ${enc.key_id}` : ""}${enc.keys > 1 ? ` · ${enc.keys - 1} older key(s) for reading` : ""}` : "start the server with --encryption-key-file",
        enc.backups_and_archives ? "" : "warn")),
    notAvailable("Encryption of live data", "Not implemented. Segments and indexes in the data directory are stored unencrypted: protect it with disk encryption and file permissions. Backups and retention archives are encrypted when the server has a key file. The design for live data is in ADR-0015."),
    form_);
}

const ADMIN_RENDER = {
  overview: renderOverview, namespaces: renderNamespaces, access: renderAccess, retention: renderRetention,
  backups: renderBackups, operations: renderOperations, storage: renderStorage, availability: renderAvailability, security: renderSecurity,
};
if (!ADMIN_RENDER[adm.section]) adm.section = "overview";

// app.js may have connected before this file loaded.
if (state.token && !$("app").hidden) adminProbe().then(() => { if (state.view === "admin" && adm.me) { syncTabs(); renderAdmin(); } });
