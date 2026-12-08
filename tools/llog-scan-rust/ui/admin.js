// LatticeLog console, administration (server only). Loaded after app.js and built on its helpers (h, statCard,
// toast, num, bytes, state). Everything the server returns is data: it is shown with textContent, never as markup.
// Destructive actions ask for the namespace name to be typed again; secrets are shown once and never stored.
"use strict";

const ADMIN_SECTIONS = [
  ["overview", tx("Infrastructure"), tx("Server health, ingestion, capacity and alerts")],
  ["namespaces", tx("Namespaces"), tx("Create, configure, disable, delete and recover namespaces")],
  ["access", tx("Access"), tx("Tokens, permissions, expiry, rotation and the audit log")],
  ["retention", tx("Retention"), tx("Policies per namespace, the server default, previews and legal holds")],
  ["backups", tx("Backup & recovery"), tx("Backups, verification and restores")],
  ["operations", tx("Operations"), tx("Scheduled jobs, runs and failures")],
  ["storage", tx("Storage"), tx("Where the data lives and how much")],
  ["availability", tx("High availability"), tx("Replication and its limits")],
  ["security", tx("Security"), tx("Encryption, credentials and server-wide settings")],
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
// States come from the server as fixed words; anything else is shown as it came.
const STATE_LABEL = { active: tx("active"), disabled: tx("disabled"), deleting: tx("deleting"), deleted: tx("deleted"), revoked: tx("revoked"), expired: tx("expired"), succeeded: tx("succeeded"), failed: tx("failed"), interrupted: tx("interrupted"), cancelled: tx("cancelled"), started: tx("started") };
const stateBadge = (s) => badge(STATE_LABEL[s || "active"] || s, STATE_CLASS[s || "active"] || "");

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
  return h("div", { class: "card adm-na" }, badge(tx("not available"), "warn"), h("strong", { text: title }), h("p", { class: "muted small", text }));
}

function loading(main) {
  main.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spinner" }), tx("Loading…")));
}

function failed(main, err) {
  main.replaceChildren(h("div", { class: "card adm-error", role: "alert" },
    h("strong", { text: tx("Could not load this section") }), h("p", { class: "muted", text: err.message }),
    h("button", { type: "button", onclick: () => renderAdmin() }, tx("Try again"))));
}

/** Runs an action, reports it, and redraws the section. */
async function act(label, fn) {
  try {
    const out = await fn();
    toast(label);
    await renderAdmin(true);
    return out;
  } catch (err) {
    toast(tx("{action} failed: {error}", { action: label, error: err.message }));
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
  const input = h("input", { "aria-label": tx("Type {expected} to confirm", { expected }), placeholder: expected, autocomplete: "off", spellcheck: "false" });
  const go = h("button", { type: "button", class: "danger", disabled: true }, verb);
  input.addEventListener("input", () => { go.disabled = input.value !== expected; });
  const d = dialog(title, h("div", { class: "adm-form" }, h("p", { text }), h("label", { class: "field" }, h("span", {}, tx("Type "), h("code", { text: expected }), tx(" to confirm")), input)),
    [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go]);
  go.addEventListener("click", async () => { d.close(); await run(); });
  input.focus();
}

function confirmPlain(title, text, verb, run) {
  const go = h("button", { type: "button", class: "danger" }, verb);
  const d = dialog(title, h("p", { text }), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go]);
  go.addEventListener("click", async () => { d.close(); await run(); });
  go.focus();
}

/** A new secret, shown once. */
function showSecret(result) {
  const box = h("code", { class: "adm-secret", text: result.token });
  const d = dialog(tx("Copy the new token now"), h("div", { class: "adm-form" },
    h("p", { text: tx("This is the only time the token is shown. LatticeLog keeps only its SHA-256.") }), box,
    h("p", { class: "muted small", text: `${result.id} · ${result.scopes.join(", ")} · ${result.namespaces.join(", ")}${result.expires ? tx(" · expires {when}", { when: when(result.expires) }) : ""}` })),
  [h("button", { type: "button", onclick: () => navigator.clipboard?.writeText(result.token).then(() => toast(tx("Token copied"))) }, tx("Copy")),
    h("button", { type: "button", class: "primary", onclick: () => d.close() }, tx("Done"))]);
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
  const nav = h("nav", { class: "adm-nav card", "aria-label": tx("Administration sections") },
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
    statCard(tx("Server"), o.server.status === "ok" ? tx("Healthy") : tx("Degraded"), tx("version {version}", { version: o.server.version }), o.server.status === "ok" ? "" : "error"),
    statCard(tx("Ingestion"), o.ingest.records_per_second === null ? "–" : `${num(Math.round(o.ingest.records_per_second))}/s`, tx("records per second, last minute")),
    statCard(tx("Records"), num(o.namespaces.records), txn("{n} namespace", "{n} namespaces", o.namespaces.count, { n: num(o.namespaces.count) })),
    statCard(tx("Hot storage"), bytes(o.namespaces.bytes), tx("segments on the local disk")),
    statCard(tx("Disk free"), hot.disk_free === null ? "–" : bytes(hot.disk_free), used === null ? "" : tx("{pct} % of the data disk used", { pct: Math.round(used * 100) }), used !== null && used > 0.9 ? "warn" : ""),
    statCard(tx("Alerts"), num(o.alerts.length), critical ? tx("{n} critical", { n: critical }) : tx("none critical"), critical ? "error" : o.alerts.length ? "warn" : ""));
  const alerts = table([tx("Level"), tx("Alert"), tx("Target")], o.alerts.map((a) => h("tr", {},
    h("td", {}, badge(a.level, a.level === "critical" ? "bad" : a.level === "warning" ? "warn" : "")),
    h("td", { text: a.message }), h("td", { class: "mono", text: a.target || "" }))), tx("No alerts."));
  const runs = runsTable(o.operations.recent, tx("No job has run yet."));
  const replication = Object.entries(o.replication || {});
  return section(tx("Infrastructure"), tx("The state of this server, measured now."), cards,
    h("h3", { class: "adm-sub", text: tx("Alerts") }), alerts,
    h("h3", { class: "adm-sub", text: tx("Latest jobs") }), runs,
    h("p", { class: "muted small" }, tx("Jobs since start: {ok} succeeded, {failed} failed, {interrupted} interrupted by a restart.", { ok: num(o.operations.succeeded), failed: num(o.operations.failed), interrupted: num(o.operations.interrupted) }) + " ",
      replication.length ? tx("Replicating {n} namespace(s).", { n: replication.length }) : tx("No replica configured.")));
}

// ------------------------------------------------------------------ namespaces

function quotaBar(ns) {
  const used = ns.usage?.quota_used;
  if (used === null || used === undefined) return h("span", { class: "muted", text: ns.quota?.max_mb ? "" : tx("no quota") });
  const pct = Math.min(100, Math.round(used * 100));
  return h("span", { class: "adm-quota", title: tx("{pct} % of {mb} MB", { pct, mb: ns.quota.max_mb }) },
    h("span", { class: "track" }, h("span", { class: `fill ${pct >= 100 ? "bad" : pct >= 80 ? "warn" : ""}`, style: null })), `${pct} %`);
}

function policyText(p) {
  if (!p) return "";
  return [p.max_age ? tx("older than {age}", { age: p.max_age }) : "", p.max_mb ? tx("over {mb} MB", { mb: num(p.max_mb) }) : "", p.archive ? tx("archived first") : ""].filter(Boolean).join(" · ");
}

async function renderNamespaces() {
  const { namespaces } = await adminApi("GET", "/v1/admin/namespaces");
  const rows = namespaces.map((ns) => {
    const row = h("tr", { class: "click", tabindex: "0", onclick: () => namespaceDialog(ns), onkeydown: (e) => { if (e.key === "Enter") namespaceDialog(ns); } },
      h("td", { class: "mono", text: ns.name }),
      h("td", {}, stateBadge(ns.state), ns.legal_hold ? badge(tx("legal hold"), "warn") : null),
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
  const name = input({ placeholder: tx("company/project/environment"), "aria-label": tx("Namespace name"), required: true });
  const desc = input({ placeholder: tx("optional") });
  const create = form(tx("Create a namespace"), [
    field(tx("Name"), name, tx("1 to 3 segments of lowercase letters, digits, dots, dashes or underscores: company/project/environment")),
    field(tx("Description"), desc)], tx("Create"), () => act(tx("Namespace created"), () => adminApi("POST", "/v1/admin/namespaces", {}, { name: name.value.trim(), description: desc.value })));
  return section(tx("Namespaces"), tx("Each namespace is a separate store. Click one to configure it."),
    table([tx("Namespace"), tx("State"), "#" + tx("Records"), "#" + tx("Size"), tx("Quota"), tx("Services"), tx("Last record")], rows, tx("No namespaces yet. Producers create one on their first batch, or create one here.")),
    create);
}

function namespaceDialog(ns) {
  const desc = input({ value: ns.description || "" });
  const maxMb = input({ type: "number", min: "1", value: ns.quota?.max_mb ?? "" });
  const rate = input({ type: "number", min: "1", step: "any", value: ns.quota?.records_per_second ?? "" });
  const age = input({ placeholder: tx("e.g. 30d"), value: ns.retention?.max_age || "" });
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
    await act(tx("Namespace saved"), () => adminApi("PATCH", "/v1/admin/namespace", { ns: ns.name }, body));
  };
  const actions = [];
  if (ns.state === "active") actions.push(h("button", { type: "button", onclick: () => { d.close(); confirmPlain(tx("Disable namespace"), tx("{ns} will refuse new records. Reading keeps working.", { ns: ns.name }), tx("Disable"), () => act(tx("Namespace disabled"), () => adminApi("POST", "/v1/admin/namespace/disable", { ns: ns.name }))); } }, tx("Disable")));
  if (ns.state === "disabled") actions.push(h("button", { type: "button", onclick: () => { d.close(); act(tx("Namespace enabled"), () => adminApi("POST", "/v1/admin/namespace/enable", { ns: ns.name })); } }, tx("Enable")));
  if (ns.state === "active" || ns.state === "disabled") actions.push(h("button", { type: "button", class: "danger", disabled: ns.legal_hold, title: ns.legal_hold ? tx("Lift the legal hold first") : null, onclick: () => { d.close(); confirmTyped(tx("Delete namespace"), tx("{ns} moves to the trash and stops accepting records. It can be recovered until the trash is purged. Backups and archives keep their copies; a replica moves its copy to its own trash.", { ns: ns.name }), ns.name, tx("Delete"), () => act(tx("Namespace moved to the trash"), () => adminApi("POST", "/v1/admin/namespace/delete", { ns: ns.name, confirm: ns.name }))); } }, tx("Delete…")));
  if (ns.state === "deleted") {
    actions.push(h("button", { type: "button", onclick: () => { d.close(); act(tx("Namespace recovered"), () => adminApi("POST", "/v1/admin/namespace/recover", { ns: ns.name })); } }, tx("Recover")));
    actions.push(h("button", { type: "button", class: "danger", onclick: () => { d.close(); confirmTyped(tx("Purge namespace"), tx("Every record of {ns} in the trash is removed for good. This cannot be undone.", { ns: ns.name }), ns.name, tx("Purge"), () => act(tx("Namespace purged"), () => adminApi("POST", "/v1/admin/namespace/purge", { ns: ns.name, confirm: ns.name }))); } }, tx("Purge…")));
  }
  const u = ns.usage || {};
  const facts = h("dl", { class: "kv" }, ...[
    [tx("state"), STATE_LABEL[ns.state] || ns.state], [tx("records"), u.records !== undefined ? num(u.records) : ""], [tx("size"), u.bytes !== undefined ? bytes(u.bytes) : ""],
    [tx("segments"), u.segments !== undefined ? tx("{n} ({sealed} sealed)", { n: u.segments, sealed: u.sealed_segments }) : ""], [tx("producers"), u.producers ?? ""],
    [tx("services"), (ns.services || []).join(", ")], [tx("first record"), when(u.first_time)], [tx("last record"), when(u.last_time)],
    [tx("created"), ns.created ? when(ns.created) : tx("on first batch")], [tx("deleted"), ns.deleted_at ? when(ns.deleted_at) : ""],
  ].filter(([, v]) => v !== "" && v !== "–").flatMap(([k, v]) => [h("dt", { text: k }), h("dd", {}, h("span", { text: String(v) }))]));
  const editable = ns.state !== "deleted";
  const d = dialog(ns.name, h("div", { class: "adm-form adm-wide" }, facts,
    editable ? h("div", { class: "adm-grid" },
      field(tx("Description"), desc), field(tx("Storage quota (MB)"), maxMb, tx("ingestion is refused above it")), field(tx("Rate quota (records/s)"), rate, tx("for all producers together")),
      field(tx("Delete records older than"), age, tx("sealed segments only; e.g. 7d, 30d, 52w")), field(tx("Keep at most (MB)"), keepMb),
      h("label", { class: "check" }, archive, " " + tx("Archive before deleting")), h("label", { class: "check" }, hold, " " + tx("Legal hold: never delete or erase"))) : null),
  [...actions, h("span", { class: "spacer" }), h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Close")),
    editable ? h("button", { type: "button", class: "primary", onclick: save }, tx("Save")) : null].filter(Boolean));
}

// ------------------------------------------------------------------ access

async function renderAccess() {
  const [{ tokens }, audit, { namespaces }] = await Promise.all([
    adminApi("GET", "/v1/admin/tokens"), adminApi("GET", "/v1/admin/audit", { limit: 100 }), adminApi("GET", "/v1/admin/namespaces")]);
  const rows = tokens.map((t) => h("tr", {},
    h("td", { class: "mono", text: t.id }), h("td", {}, stateBadge(t.state), t.source === "file" ? badge(tx("tokens file")) : null),
    h("td", { text: t.scopes.join(", ") }), h("td", { class: "mono small", text: t.namespaces.join(", ") }),
    h("td", { class: "small", text: t.expires ? when(t.expires) : tx("never") }), h("td", { class: "small", text: t.description || (t.source === "file" ? tx("Defined in the tokens file; change it there.") : t.note || "") }),
    h("td", { class: "row-end" }, t.source === "managed" && t.state === "active" ? [
      h("button", { type: "button", class: "small", onclick: () => confirmPlain(tx("Rotate token"), tx("A new secret replaces {id}; the old one stops working now.", { id: t.id }), tx("Rotate"), async () => { const r = await act(tx("Token rotated"), () => adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/rotate`, {}, {})); if (r) showSecret(r); }) }, tx("Rotate")),
      h("button", { type: "button", class: "small danger", onclick: () => confirmPlain(tx("Revoke token"), tx("{id} stops working at once. This cannot be undone.", { id: t.id }), tx("Revoke"), () => act(tx("Token revoked"), () => adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/revoke`)))}, tx("Revoke"))] : null)));
  const scopes = ["read", "ingest", "admin"].map((s) => { const c = h("input", { type: "checkbox", value: s }); c.checked = s === "ingest"; return [s, c]; });
  const nsInput = input({ placeholder: "acme/web/prod", list: "adm-ns-list" });
  const list = h("datalist", { id: "adm-ns-list" }, ...namespaces.map((n) => h("option", { value: n.name })));
  const producers = input({ placeholder: tx("* (any)") });
  const expires = input({ placeholder: tx("e.g. 90d (never when empty)") });
  const descr = input({ placeholder: tx("what uses it") });
  const create = form(tx("Issue a token"), [
    h("fieldset", { class: "adm-scopes" }, h("legend", { text: tx("Scopes") }), ...scopes.map(([s, c]) => h("label", { class: "check" }, c, ` ${s}`))),
    field(tx("Namespaces (comma separated)"), nsInput, tx("a token never reaches further than yours")), list,
    field(tx("Producers (comma separated)"), producers), field(tx("Expires in"), expires), field(tx("Description"), descr)],
  tx("Issue token"), async () => {
    const body = {
      scopes: scopes.filter(([, c]) => c.checked).map(([s]) => s),
      namespaces: nsInput.value.split(",").map((s) => s.trim()).filter(Boolean),
      description: descr.value || undefined,
    };
    if (producers.value.trim()) body.producers = producers.value.split(",").map((s) => s.trim()).filter(Boolean);
    if (expires.value.trim()) body.expires_in = expires.value.trim();
    const r = await act(tx("Token issued"), () => adminApi("POST", "/v1/admin/tokens", {}, body));
    if (r) showSecret(r);
  });
  const auditRows = audit.entries.map((e) => h("tr", {},
    h("td", { class: "small", text: e.tampered ? "" : when(e.time) }),
    h("td", { class: "mono small", text: e.tampered ? tx("checksum mismatch") : e.actor || "" }),
    h("td", {}, e.tampered ? badge(tx("tampered"), "bad") : badge(e.action || `${e.method} ${e.status}`, e.status >= 400 ? "warn" : "")),
    h("td", { class: "mono small", text: e.target || e.path || "" }), h("td", { class: "mono small", text: e.namespace || e.remote || "" })));
  return section(tx("Access"), tx("Managed tokens are stored as SHA-256 hashes; the secret is shown only when it is issued or rotated."),
    table([tx("Token"), tx("State"), tx("Scopes"), tx("Namespaces"), tx("Expires"), tx("Purpose"), ""], rows, tx("No tokens.")), create,
    h("h3", { class: "adm-sub", text: tx("Audit log") }),
    table([tx("Time"), tx("Actor"), tx("Action"), tx("Target"), tx("Namespace / client")], auditRows, tx("No audit entries yet.")),
    audit.dropped ? h("p", { class: "error-text", text: tx("{n} audit events were dropped.", { n: audit.dropped }) }) : null);
}

// ------------------------------------------------------------------ retention

async function renderRetention() {
  const [{ namespaces }, settings] = await Promise.all([adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/settings")]);
  const rows = namespaces.filter((n) => n.state !== "deleted").map((ns) => h("tr", {},
    h("td", { class: "mono", text: ns.name }),
    h("td", { text: ns.legal_hold ? tx("suspended (legal hold)") : policyText(ns.retention) || (settings.default_retention ? tx("server default: {policy}", { policy: policyText(settings.default_retention) }) : tx("keep everything")) }),
    h("td", { class: "num", text: ns.usage ? bytes(ns.usage.bytes) : "" }),
    h("td", { class: "row-end" }, h("button", { type: "button", class: "small", disabled: ns.legal_hold, onclick: () => previewRetention(ns.name) }, tx("Preview")))));
  const age = input({ placeholder: tx("e.g. 30d"), value: settings.default_retention?.max_age || "" });
  const mb = input({ type: "number", min: "1", value: settings.default_retention?.max_mb ?? "" });
  const defaults = form(tx("Server default policy"), [field(tx("Delete records older than"), age), field(tx("Keep at most (MB per namespace)"), mb),
    h("p", { class: "muted small", text: tx("Applies to namespaces without their own policy, when a retention job runs. Set a namespace's own policy from Namespaces.") })],
  tx("Save default"), () => {
    const next = { ...settings, default_retention: age.value.trim() || mb.value.trim() ? { max_age: age.value.trim() || undefined, max_mb: numberOrNull(mb) ?? undefined, archive: false } : null };
    return act(tx("Default policy saved"), () => adminApi("PUT", "/v1/admin/settings", {}, next));
  });
  return section(tx("Retention"), tx("Retention removes whole sealed segments whose newest record is older than the limit, or the oldest segments over a size. The segment being written is never removed, and nothing under legal hold is."),
    table([tx("Namespace"), tx("Policy"), "#" + tx("Size"), ""], rows, tx("No namespaces.")),
    adm.me.global ? defaults : null,
    h("div", { class: "notice info" }, tx("Policies by severity, service or attribute are not available: they need segments split by those values first, so that no record that must be kept shares a segment with records to delete. Run retention on a schedule from Operations (job kind "), h("code", { text: "retention" }), ")."));
}

async function previewRetention(ns) {
  try {
    const r = await adminApi("POST", "/v1/admin/retention", { ns, dry_run: "true" });
    const rows = r.deleted.map((s) => h("tr", {}, h("td", { class: "mono", text: s.segment_id }), h("td", { text: s.reason }), h("td", { class: "num", text: num(s.records) }), h("td", { class: "num", text: bytes(s.bytes) }), h("td", { class: "small", text: when(s.max_time) })));
    const apply = h("button", { type: "button", class: "danger", disabled: !r.segments }, tx("Apply now…"));
    const d = dialog(tx("Retention preview · {ns}", { ns }), h("div", { class: "adm-form adm-wide" },
      h("p", { text: r.segments ? tx("{records} records in {segments} segment(s), {size}, would be removed.", { records: num(r.records), segments: r.segments, size: bytes(r.bytes) }) : tx("Nothing would be removed now.") }),
      r.segments ? table([tx("Segment"), tx("Reason"), "#" + tx("Records"), "#" + tx("Size"), tx("Newest record")], rows, "") : null),
    [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Close")), apply]);
    apply.addEventListener("click", () => { d.close(); confirmTyped(tx("Apply retention"), tx("{records} records of {ns} are deleted (archived first when the policy says so).", { records: num(r.records), ns }), ns, tx("Delete records"), () => act(tx("Retention applied"), () => adminApi("POST", "/v1/admin/retention", { ns }))); });
  } catch (err) { toast(tx("Preview failed: {error}", { error: err.message })); }
}

// ------------------------------------------------------------------ backups

async function renderBackups() {
  if (!adm.me.features.backups) {
    return section(tx("Backup & recovery"), "", notAvailable(tx("No backup directory"), tx("Start the server with --backup-dir (or LATTICELOG_BACKUP_DIR) to take backups. Restoring by hand is described in the runbook.")));
  }
  const { namespaces } = await adminApi("GET", "/v1/admin/namespaces");
  const live = namespaces.filter((n) => n.state !== "deleted");
  const pick = h("select", { "aria-label": tx("Namespace") }, ...live.map((n) => h("option", { value: n.name, text: n.name })));
  if (adm.backupNs && live.some((n) => n.name === adm.backupNs)) pick.value = adm.backupNs;
  const holder = h("div", {});
  const remoteNote = h("p", { class: "muted small" });
  const load = async () => {
    adm.backupNs = pick.value;
    if (!pick.value) { holder.replaceChildren(h("div", { class: "card adm-empty muted", text: tx("No namespaces.") })); return; }
    holder.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spinner" }), tx("Loading…")));
    const ns = pick.value;
    const { backups, remote } = await adminApi("GET", "/v1/admin/backups", { ns });
    const verify = async (b, source) => {
      try {
        const r = await adminApi("POST", "/v1/admin/backups/verify", source === "remote" ? { ns, backup: b.backup, source, deep: true } : { ns, backup: b.backup });
        toast(!r.ok ? tx("Verification failed: {n} issue(s): {issues}", { n: r.issues.length, issues: r.issues.map((i) => i.message).join("; ") })
          : source === "remote" ? tx("Remote copy verified: {n} files, every SHA-256 matches", { n: r.files })
          : r.encrypted && !r.contents_checked ? tx("Hashes match; the key for this backup is not loaded, so its contents were not checked") : tx("Verified: {n} records", { n: num(r.records) }));
      } catch (err) { toast(err.message); }
    };
    const copies = (b) => h("td", { class: "small" }, b.local ? badge(tx("local"), "ok") : null, b.remote ? badge(tx("remote"), "ok") : remote && b.local ? badge(tx("not uploaded"), "warn") : null);
    remoteNote.textContent = remote ? tx("Remote copy: {target}. Each backup is uploaded after it is verified; a failed upload is retried by the next backup.", { target: remote }) : tx("No remote copy (start the server with --remote-backup to copy backups to S3-compatible storage).");
    holder.replaceChildren(table([tx("Backup"), tx("Created"), tx("Copies"), tx("Encrypted"), "#" + tx("Records"), "#" + tx("Size"), "#" + tx("Reused"), ""], backups.map((b) => h("tr", {},
      h("td", { class: "mono small", text: b.backup }), h("td", { class: "small", text: when(b.created) }), copies(b),
      h("td", { class: "small" }, b.key_id ? h("span", { class: "mono", title: tx("Key ID"), text: b.key_id }) : badge(tx("no"), "warn")),
      h("td", { class: "num", text: b.records === null || b.records === undefined ? "" : num(b.records) }), h("td", { class: "num", text: bytes(b.bytes) }),
      h("td", { class: "num", text: b.reused_bytes ? bytes(b.reused_bytes) : "" }),
      h("td", { class: "row-end" },
        b.local ? h("button", { type: "button", class: "small", onclick: () => verify(b, "local") }, tx("Verify")) : null,
        b.remote ? h("button", { type: "button", class: "small", title: tx("Downloads every file of the remote copy and checks its SHA-256"), onclick: () => verify(b, "remote") }, tx("Verify remote")) : null,
        h("button", { type: "button", class: "small", onclick: () => restoreDialog(ns, b.backup, b.local, b.remote) }, tx("Restore…"))))), tx("No backups of this namespace yet.")));
  };
  pick.addEventListener("change", () => load().catch((err) => toast(err.message)));
  const toolbar = h("div", { class: "toolbar" }, pick,
    h("button", { type: "button", class: "primary", onclick: () => act(tx("Backup taken"), () => adminApi("POST", "/v1/admin/backup", { ns: pick.value })) }, tx("Back up now")),
    h("span", { class: "muted small", text: tx("Schedule backups, checks and restore drills from Operations.") }));
  queueMicrotask(() => load().catch((err) => toast(err.message)));
  return section(tx("Backup & recovery"), tx("Backups copy every segment and verify it by reading it back; segments already in the previous backup are shared, not copied again. Each backup is complete on its own."),
    toolbar, holder, remoteNote,
    h("p", { class: "muted small", text: tx("RPO without a replica is the time since the last backup (plus what producers still hold in their queues). The restore drill job measures the restore time of the newest backup.") }));
}

function restoreDialog(from, backup, local = true, remote = false) {
  const target = input({ value: `${from}-restored`, "aria-label": tx("Restore as namespace") });
  const source = h("select", { "aria-label": tx("Restore from") },
    local ? h("option", { value: "local", text: tx("Local copy") }) : null,
    remote ? h("option", { value: "remote", text: tx("Remote copy (downloaded, every SHA-256 checked)") }) : null);
  const go = h("button", { type: "button", class: "primary" }, tx("Restore"));
  // On a server that encrypts its backups, a backup that is not encrypted cannot have its manifest authenticated.
  const plain = adm.me.features.encrypted_backups ? h("input", { type: "checkbox", "aria-label": tx("Accept a backup that is not encrypted") }) : null;
  const d = dialog(tx("Restore a backup"), h("div", { class: "adm-form" },
    h("p", { text: tx("Backup {backup} of {from} is verified, then copied in as a new namespace. An existing namespace is never overwritten: delete it first to restore under its own name.", { backup, from }) }),
    field(tx("Restore as"), target), field(tx("Restore from"), source),
    plain ? field(tx("Accept a backup that is not encrypted (its manifest cannot be authenticated)"), plain) : null), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go]);
  go.addEventListener("click", () => {
    const ns = target.value.trim();
    const query = source.value === "remote" ? { ns, from, backup, confirm: ns, source: "remote" } : { ns, from, backup, confirm: ns };
    if (plain && plain.checked) query.allow_plaintext = "true";
    d.close();
    confirmTyped(tx("Restore"), tx("{ns} is created from the backup.", { ns }), ns, tx("Restore"), () => act(tx("Backup restored"), () => adminApi("POST", "/v1/admin/namespace/restore", query)));
  });
}

// ------------------------------------------------------------------ operations

function runsTable(runs, empty) {
  return table([tx("Time"), tx("Job"), tx("Kind"), tx("Outcome"), "#" + tx("Seconds"), tx("Detail")], runs.map((r) => h("tr", {},
    h("td", { class: "small", text: when(r.time) }), h("td", { class: "mono small", text: r.job }), h("td", { text: r.kind }),
    h("td", {}, stateBadge(r.state)), h("td", { class: "num", text: r.seconds === undefined ? "" : r.seconds.toFixed(2) }),
    h("td", { class: "small", text: r.error?.message || r.message || (r.retry_at ? tx("retry at {when}", { when: when(r.retry_at) }) : "") }))), empty);
}

const JOB_KINDS = [["retention", tx("Apply retention policies")], ["backup", tx("Back up")], ["verify", tx("Verify stored data")], ["verify_backups", tx("Verify backups")], ["restore_test", tx("Restore drill")], ["compact", tx("Compact segments")], ["purge_trash", tx("Purge expired trash")]];

async function renderOperations() {
  const [{ jobs }, { runs }, { namespaces }] = await Promise.all([adminApi("GET", "/v1/admin/jobs"), adminApi("GET", "/v1/admin/runs", { limit: 50 }), adminApi("GET", "/v1/admin/namespaces")]);
  const schedule = (j) => j.schedule.cron ? `cron ${j.schedule.cron} (UTC)` : j.schedule.every ? tx("every {interval}", { interval: j.schedule.every }) : tx("manual");
  const rows = jobs.map((j) => h("tr", {},
    h("td", { class: "mono small", text: j.id }), h("td", { text: j.kind }), h("td", { class: "mono small", text: j.namespace }),
    h("td", { class: "small", text: schedule(j) }), h("td", { class: "small", text: j.enabled ? when(j.status.next_due) : tx("disabled") }),
    h("td", {}, j.running ? badge(tx("running"), "live") : j.status.last_outcome ? stateBadge(j.status.last_outcome) : badge(tx("never run")), j.status.attempts ? badge(tx("retry {n}/{max}", { n: j.status.attempts, max: j.max_retries }), "warn") : null),
    h("td", { class: "row-end" },
      j.running ? h("button", { type: "button", class: "small", onclick: () => act(tx("Cancellation requested"), () => adminApi("POST", `/v1/admin/jobs/${j.id}/cancel`)) }, tx("Cancel"))
        : h("button", { type: "button", class: "small", disabled: !j.enabled, onclick: () => act(tx("Job queued"), () => adminApi("POST", `/v1/admin/jobs/${j.id}/run`)) }, tx("Run now")),
      h("button", { type: "button", class: "small", onclick: () => act(j.enabled ? tx("Job disabled") : tx("Job enabled"), () => adminApi("PATCH", `/v1/admin/jobs/${j.id}`, {}, { enabled: !j.enabled })) }, j.enabled ? tx("Disable") : tx("Enable")),
      h("button", { type: "button", class: "small danger", disabled: j.running, onclick: () => confirmPlain(tx("Delete job"), tx("{id} ({kind}) is removed. Its history stays.", { id: j.id, kind: j.kind }), tx("Delete"), () => act(tx("Job deleted"), () => adminApi("DELETE", `/v1/admin/jobs/${j.id}`))) }, tx("Delete")))));
  const kind = h("select", { "aria-label": tx("Kind") }, ...JOB_KINDS.map(([k, l]) => h("option", { value: k, text: l })));
  const nsSel = h("select", { "aria-label": tx("Namespace") }, h("option", { value: "*", text: tx("Every namespace I administer") }), ...namespaces.filter((n) => n.state !== "deleted").map((n) => h("option", { value: n.name, text: n.name })));
  const mode = h("select", { "aria-label": tx("Schedule") }, h("option", { value: "every", text: tx("Every") }), h("option", { value: "cron", text: "Cron (UTC)" }), h("option", { value: "manual", text: tx("Manual only") }));
  const when_ = input({ value: "1d", "aria-label": tx("Interval or cron expression") });
  mode.addEventListener("change", () => { when_.disabled = mode.value === "manual"; when_.value = mode.value === "cron" ? "30 2 * * *" : mode.value === "every" ? "1d" : ""; });
  const keep = input({ type: "number", min: "1", placeholder: tx("backups to keep") });
  const remoteOn = adm.me.features.remote_backups;
  const drill = h("select", { "aria-label": tx("Restore drill source"), disabled: !remoteOn }, h("option", { value: "local", text: tx("Local copy") }), h("option", { value: "remote", text: tx("Remote copy") }));
  const depth = h("select", { "aria-label": tx("Remote verification"), disabled: !remoteOn }, h("option", { value: "sizes", text: tx("Every object exists with its size") }), h("option", { value: "deep", text: tx("Download and check every SHA-256") }));
  const create = form(tx("Schedule a job"), [h("div", { class: "adm-grid" }, field(tx("Kind"), kind), field(tx("Namespace"), nsSel), field(tx("Schedule"), mode), field(tx("Interval or cron"), when_, tx("1d, 6h, 15m · or five cron fields")), field(tx("Keep (backups)"), keep, tx("local and remote")),
    field(tx("Restore drill from"), drill, remoteOn ? "" : tx("no remote copy configured")), field(tx("Remote backup check"), depth, remoteOn ? tx("verify-backups jobs") : tx("no remote copy configured")))],
    tx("Create job"), () => {
      const body = { kind: kind.value, namespace: kind.value === "purge_trash" ? "*" : nsSel.value };
      if (mode.value !== "manual") body[mode.value] = when_.value.trim();
      if (kind.value === "backup" && keep.value) body.options = { keep: Number(keep.value) };
      if (kind.value === "restore_test" && drill.value === "remote") body.options = { source: "remote" };
      if (kind.value === "verify_backups" && depth.value === "deep") body.options = { deep: true };
      return act(tx("Job created"), () => adminApi("POST", "/v1/admin/jobs", {}, body));
    });
  return section(tx("Operations"), tx("Jobs run one at a time by default, outside the ingestion path. A run interrupted by a restart is recorded and retried; failures retry with backoff (30 s, 1 min, 2 min…) and then raise an alert."),
    table([tx("Job"), tx("Kind"), tx("Namespace"), tx("Schedule"), tx("Next run"), tx("Last outcome"), ""], rows, tx("No jobs. Create one below.")), create,
    h("h3", { class: "adm-sub", text: tx("Recent runs") }), runsTable(runs.filter((r) => r.state !== "started"), tx("No runs yet.")));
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
      h("span", { class: "n", text: bytes(n.usage.bytes) }), h("span", { class: "pct", text: tx("{n} seg", { n: n.usage.segments }) }));
  }));
  const remote = o.storage.remote;
  return section(tx("Storage"), tx("Only the hot tier is queried: segments on this server's disk. Backups and retention archives can also be copied to S3-compatible storage."),
    h("div", { class: "cards" },
      statCard(tx("Hot (local disk)"), bytes(o.namespaces.bytes), o.storage.hot.disk_free === null ? "" : tx("{size} free", { size: bytes(o.storage.hot.disk_free) })),
      statCard(tx("Archive directory"), adm.me.features.archive ? tx("Configured") : tx("Off"), tx("retention copies segments here first"), adm.me.features.archive ? "" : "warn"),
      statCard(tx("Backups"), adm.me.features.backups ? tx("Configured") : tx("Off"), tx("see Backup & recovery"), adm.me.features.backups ? "" : "warn"),
      statCard(tx("Remote copies (S3)"), remote ? tx("Configured") : tx("Off"), remote ? (remote.location || tx("set by the server administrator")) : tx("start the server with --remote-backup"), remote ? "" : "warn")),
    live.length ? bars : h("div", { class: "card adm-empty muted", text: tx("No data stored yet.") }),
    notAvailable(tx("Warm and cold tiers (S3-compatible object storage)"), tx("Not implemented. Archived segments are kept in the archive directory (and copied to the remote target when one is configured) and can be read with the command-line tools, but the server does not query them. The design is in docs/enterprise.")));
}

async function renderAvailability() {
  if (!adm.me.global) {
    return section(tx("High availability"), "", h("p", { class: "muted", text: tx("Replication status is shown to administrators of every namespace.") }));
  }
  const ha = await adminApi("GET", "/v1/admin/ha");
  const rows = Object.entries(ha.replication || {}).map(([ns, r]) => h("tr", {},
    h("td", { class: "mono", text: ns }), h("td", {}, stateBadge(r.state === "Running" ? "active" : "failed")),
    h("td", { class: "num", text: r.replicated_through }), h("td", { class: "num", text: num(r.lag_records) }), h("td", { class: "small", text: r.last_error || "" })));
  const roleText = { standalone: tx("Standalone"), primary: tx("Primary"), replica: tx("Replica"), fenced: tx("Fenced") }[ha.role] || ha.role;
  const roleHint = {
    standalone: tx("no replica configured (start with --replicate-to, and the replica with --replica)"),
    primary: ha.control ? (ha.control.state === "Running" ? tx("control plane sent (revision {revision})", { revision: ha.control.revision }) : tx("control plane not sent: {error}", { error: ha.control.last_error || tx("pending") })) : tx("no replica configured"),
    replica: tx("follows epoch {epoch}; control plane revision {revision} applied", { epoch: ha.epoch, revision: ha.applied_revision }),
    fenced: tx("replaced by the primary of epoch {epoch}; refuses ingestion. Run latticelog-server ha rejoin with the server stopped.", { epoch: ha.fenced_by_epoch }),
  }[ha.role] || "";
  const cards = h("div", { class: "cards" },
    statCard(tx("Role"), roleText, roleHint, ha.role === "fenced" ? "warn" : ""),
    statCard(tx("Epoch"), String(ha.epoch), ha.promoted_at ? tx("promoted {when}", { when: when(ha.promoted_at) }) : tx("raised by each promotion")),
    statCard(tx("Replicated acknowledgement"), ha.role === "primary" && rows.length ? tx("Available") : tx("Off"), tx("LatticeLog-Ack: replicated waits up to {seconds} s for the replica", { seconds: ha.replicated_ack_timeout_seconds })));
  const promote = ha.role === "replica" ? h("div", { class: "card" },
    h("p", { text: tx("Promote this replica when the primary is lost. From then on it accepts producers, and the old primary is refused as soon as it reaches this server; it has to rejoin as a replica.") }),
    h("button", { type: "button", class: "danger", onclick: () => confirmTyped(tx("Promote to primary"), tx("This server becomes the primary with the next epoch. Point the producers here afterwards."), "promote", tx("Promote"), () => act(tx("Promoted"), () => adminApi("POST", "/v1/admin/ha/promote", { confirm: "promote" }))) }, tx("Promote to primary…"))) : null;
  return section(tx("High availability"), tx("One primary replicates every namespace and its configuration to one replica. Promotion is manual; epochs keep an old primary from writing once a replica has been promoted."),
    cards, promote,
    ha.role === "primary" || rows.length ? table([tx("Namespace"), tx("State"), "#" + tx("Replicated through"), "#" + tx("Lag (records)"), tx("Last error")], rows, tx("Nothing replicated yet.")) : null,
    notAvailable(tx("Automatic failover and quorum writes"), tx("Not implemented: promotion is a manual decision, and there is one replica. An old primary that cannot reach the promoted server keeps acknowledging writes sent with the default acknowledgement until it does; writes sent with LatticeLog-Ack: replicated are never confirmed by it. See docs/operations/replication.md.")));
}

async function renderSecurity() {
  const [settings, { tokens }, o] = await Promise.all([adminApi("GET", "/v1/admin/settings"), adminApi("GET", "/v1/admin/tokens"), adminApi("GET", "/v1/admin/overview")]);
  const enc = o.storage.encryption || {};
  const active = tokens.filter((t) => t.state === "active");
  const explicit = h("input", { type: "checkbox" }); explicit.checked = settings.require_explicit_namespaces;
  const trash = input({ type: "number", min: "0", max: "3650", value: settings.trash_days });
  const minFree = input({ type: "number", min: "1", value: settings.min_free_mb ?? "" });
  const jobs = input({ type: "number", min: "1", max: "8", value: settings.max_concurrent_jobs });
  const form_ = adm.me.global ? form(tx("Server settings"), [
    h("label", { class: "check" }, explicit, " " + tx("Only accept records for namespaces created here")),
    h("div", { class: "adm-grid" }, field(tx("Days a deleted namespace stays recoverable"), trash), field(tx("Alert below this free disk (MB)"), minFree), field(tx("Jobs at the same time"), jobs))],
  tx("Save settings"), () => act(tx("Settings saved"), () => adminApi("PUT", "/v1/admin/settings", {}, { ...settings, require_explicit_namespaces: explicit.checked, trash_days: Number(trash.value), min_free_mb: numberOrNull(minFree), max_concurrent_jobs: Number(jobs.value) }))) : null;
  return section(tx("Security"), "",
    h("div", { class: "cards" },
      statCard(tx("Active tokens"), num(active.length), tx("{n} with admin", { n: active.filter((t) => t.scopes.includes("admin")).length })),
      statCard(tx("Expiring tokens"), num(active.filter((t) => t.expires).length), tx("have an expiry date")),
      statCard(tx("Your token"), adm.me.id, `${adm.me.scopes.join(", ")} · ${adm.me.global ? tx("every namespace") : adm.me.namespaces.join(", ")}`),
      statCard(tx("Backup and archive encryption"), enc.backups_and_archives ? tx("On") : tx("Off"),
        enc.backups_and_archives ? `XChaCha20-Poly1305${enc.key_id ? tx(" · key {id}", { id: enc.key_id }) : ""}${enc.keys > 1 ? tx(" · {n} older key(s) for reading", { n: enc.keys - 1 }) : ""}` : tx("start the server with --encryption-key-file"),
        enc.backups_and_archives ? "" : "warn")),
    notAvailable(tx("Encryption of live data"), tx("Not implemented. Segments and indexes in the data directory are stored unencrypted: protect it with disk encryption and file permissions. Backups and retention archives are encrypted when the server has a key file. The design for live data is in ADR-0015.")),
    form_);
}

const ADMIN_RENDER = {
  overview: renderOverview, namespaces: renderNamespaces, access: renderAccess, retention: renderRetention,
  backups: renderBackups, operations: renderOperations, storage: renderStorage, availability: renderAvailability, security: renderSecurity,
};
if (!ADMIN_RENDER[adm.section]) adm.section = "overview";

// app.js may have connected before this file loaded.
if (state.token && !$("app").hidden) adminProbe().then(() => { if (state.view === "admin" && adm.me) { syncTabs(); renderAdmin(); } });
