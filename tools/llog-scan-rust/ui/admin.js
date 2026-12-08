// LatticeLog console, administration core (server only). Loaded after app.js and built on its helpers (h, toast, num,
// bytes, fmtFull, ago, state, $). The sections live in admin-system.js, admin-data.js, admin-protect.js and
// admin-ops.js and register themselves with ADMIN.section(...).
//
// Rules every section follows:
// - Everything the server returns is data: shown with textContent, never as markup. No inline styles in markup (the
//   CSP forbids them); sizes that depend on data are set as properties (el.style.width).
// - Nothing is invented: a value the server does not report is shown as unknown, with the reason.
// - Destructive actions go through ui.confirm (impact first; the resource name typed for irreversible ones). The
//   server checks the same confirmations.
// - Secrets are shown once and never stored (no storage, no URL, no log).
//
// Component contract (used by the section modules):
//   ui.page({ title, scope, intro, more, actions }, ...children)  page header; intro is ONE sentence, more = longer help folded
//   ui.attention(items, { ok })                                    the page's status strip, first thing under the header:
//       items [{ tone: bad|warn|info, title, text?, action?: { label, section, arg } | { label, run } }]; none -> "All in order"
//   ui.tabs({ id, tabs: [{ key, label, count?, tone?, render: () => node|Promise<node> }] })  tabs, selection kept per page
//   ui.menu(items, label?)  "⋯" menu for a row's secondary actions: [{ label, run, danger?, hint?, disabled?: reason }]
//   ui.term(text, explanation)  a technical word with its explanation on hover and focus
//   ui.fold(summary, ...children)  folded block (for what is fine, or rarely needed)
//   ui.panel(title, { actions, note, id }, ...children)            a titled block of a page
//   ui.stats(...ui.stat(label, value, { sub, tone, hint, onclick })) compact figures; tone ok|warn|bad|info|off
//   ui.status(kind, text, { title })                               state chip with icon and word (not colour only)
//   ui.table({ id, columns, rows, search, filters, pageSize, empty, onRow, rowLabel })
//   ui.drawer(title, body, actions, { wide }) -> dialog            side panel; ui.dialog(...) centred
//   ui.confirm({ title, resource, impact, typed, verb, danger, run })
//   ui.empty({ kind, title, text, action })                        kind: none|filtered|forbidden|offline|unconfigured|unimplemented|error
//   ui.notice(kind, title, text, ...extra)                          kind: info|warn|bad|ok
//   ui.kv([[label, value, extra?], ...]); ui.meter(fraction, { tone, label }); ui.chart({ points, series, unit, height })
//   ui.time(iso) relative time with the absolute time (and UTC) on hover; ui.duration(seconds); ui.copy(text)
//   ui.field(label, control, { hint, error }); ui.input(attrs); ui.select(options, value, attrs); ui.segmented(options, value, onchange)
//   ui.poll(fn, ms) refresh while the page is shown and visible; ui.track(label, promise) the operations tray
//   adminApi(method, path, params, body) -> JSON, throws Error with .status and .code; act(label, fn) runs and refreshes
"use strict";

// h() skips null, undefined and false children; the sections rely on that when they replace a node's children
// too, so these DOM methods do the same here instead of printing "null".
{
  const real = (nodes) => nodes.filter((n) => n !== null && n !== undefined && n !== false);
  for (const name of ["replaceChildren", "append", "prepend"]) {
    const native = Element.prototype[name];
    Element.prototype[name] = function (...nodes) { return native.apply(this, real(nodes)); };
  }
}

I18N.add({
  "System": "Sistema",
  "Data": "Gestión de datos",
  "Protection": "Protección",
  "Automation": "Automatización",
  "Collapse the menu": "Contraer el menú",
  "Expand the menu": "Expandir el menú",
  "Updated {when}": "Actualizado {when}",
  "Whole server": "Todo el servidor",
  "Applies to every namespace of this server": "Se aplica a todos los namespaces de este servidor",
  "Applies only to this namespace": "Se aplica solo a este namespace",
  "Your namespaces": "Tus namespaces",
  "Your token administers only some namespaces; you see and change only those": "Tu token administra solo algunos namespaces; solo ves y cambias esos",
  "This node": "Este nodo",
  "Applies to this server process only": "Se aplica solo a este proceso del servidor",
  "Working…": "Trabajando…",
  "What is this?": "¿Qué es esto?",
  "All in order": "Todo en orden",
  "{n} thing needs your attention": "{n} cosa necesita tu atención",
  "{n} things need your attention": "{n} cosas necesitan tu atención",
  "More actions": "Más acciones",
  "to confirm": "para confirmar",
  "Resource": "Recurso",
  "What happens": "Qué ocurre",
  "Search this table": "Buscar en esta tabla",
  "All": "Todos",
  "Columns": "Columnas",
  "Show or hide columns": "Mostrar u ocultar columnas",
  "{from}–{to} of {total}": "{from}–{to} de {total}",
  "Previous page": "Página anterior",
  "Next page": "Página siguiente",
  "Rows per page": "Filas por página",
  "Sort by {column}": "Ordenar por {column}",
  "Nothing here yet": "Todavía no hay nada",
  "No results for these filters": "Ningún resultado con estos filtros",
  "Clear the search and filters": "Borra la búsqueda y los filtros",
  "Not allowed": "Sin permiso",
  "Your token cannot see this.": "Tu token no puede ver esto.",
  "Server unreachable": "Servidor inaccesible",
  "The console lost the connection. It retries on the next refresh.": "La consola perdió la conexión. Reintenta en la siguiente actualización.",
  "Not configured": "No configurado",
  "Not implemented": "No implementado",
  "Something went wrong": "Algo salió mal",
  "{n} s": "{n} s",
  "{n} min": "{n} min",
  "{n} h": "{n} h",
  "{n} d": "{n} d",
  "{h} h {m} min": "{h} h {m} min",
  "{d} d {h} h": "{d} d {h} h",
  "in {n} min": "en {n} min",
  "in {n} h": "en {n} h",
  "in {n} days": "en {n} días",
  "in a moment": "en un momento",
  "{time} (your time) · {utc} UTC": "{time} (tu hora) · {utc} UTC",
  "Operations started from this page": "Operaciones iniciadas desde esta página",
  "done": "hecho",
  "Clear finished": "Quitar las terminadas",
  "{n} running": "{n} en curso",
  "Keyboard shortcuts": "Atajos de teclado",
  "Go to a section: press g, then the letter shown next to it in the menu.": "Ir a una sección: pulsa g y luego la letra que aparece junto a ella en el menú.",
  "Focus the table search": "Ir a la búsqueda de la tabla",
  "Show this help": "Mostrar esta ayuda",
  "Collapse or expand the menu": "Contraer o expandir el menú",
  "Critical": "Crítico",
  "Disconnected": "Desconectado",
  "No information": "Sin información",
  "Not available": "No disponible",
  "Protected": "Protegido",
  "Not protected": "No protegido",
  "Not applicable": "No aplica",
  "Already running": "Ya está en curso",
});

// ------------------------------------------------------------------ server access

const adm = {
  me: null,             // /v1/whoami
  section: "overview",
  arg: "",              // the section's argument from the address (a namespace, a backup...)
  seq: 0,
  updated: 0,
  polls: [],
  pending: new Map(),   // GET requests in flight, shared by identical calls
};

/** A call to the administrative API. Identical GETs in flight share one request. */
async function adminApi(method, path, params = {}, body) {
  const url = new URL(path, location.origin);
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") url.searchParams.set(k, v);
  const key = method === "GET" ? url.toString() : null;
  if (key && adm.pending.has(key)) return adm.pending.get(key);
  const run = (async () => {
    const init = { method, headers: { Authorization: "Bearer " + state.token } };
    if (body !== undefined) { init.headers["Content-Type"] = "application/json"; init.body = JSON.stringify(body); }
    let resp;
    try { resp = await fetch(url, init); } catch (cause) {
      const err = new Error(tx("The console lost the connection. It retries on the next refresh."));
      err.status = 0; err.code = "offline"; err.cause = cause;
      throw err;
    }
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) {
      const err = new Error(data.message || data.error || `HTTP ${resp.status}`);
      err.status = resp.status;
      err.code = data.error || "";
      err.data = data;
      throw err;
    }
    return data;
  })();
  if (key) { adm.pending.set(key, run); run.finally(() => adm.pending.delete(key)).catch(() => {}); }
  return run;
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
  // An address such as #admin/namespaces/acme~web opens that page (app.js shows the view after this).
  if (adm.me && readAddress()) state.view = "admin";
}

/** Runs an action, reports it, and redraws the section. Returns the result, or null when it failed. */
async function act(label, fn) {
  try {
    const out = await ui.track(label, fn());
    toast(label);
    await renderAdmin(true);
    return out;
  } catch (err) {
    toast(tx("{action} failed: {error}", { action: label, error: err.message }));
    return null;
  }
}

// ------------------------------------------------------------------ formatting

const NBSP = " ";
const ui = {};

ui.duration = (seconds) => {
  if (seconds === null || seconds === undefined || !Number.isFinite(Number(seconds))) return "–";
  const s = Math.max(0, Number(seconds));
  if (s < 1) return `${Math.round(s * 1000)}${NBSP}ms`;
  if (s < 60) return tx("{n} s", { n: s < 10 ? s.toFixed(1) : Math.round(s) });
  if (s < 3600) return tx("{n} min", { n: Math.round(s / 60) });
  if (s < 86400) { const hh = Math.floor(s / 3600); const mm = Math.round((s % 3600) / 60); return mm ? tx("{h} h {m} min", { h: hh, m: mm }) : tx("{n} h", { n: hh }); }
  const d = Math.floor(s / 86400); const hh = Math.round((s % 86400) / 3600);
  return hh ? tx("{d} d {h} h", { d, h: hh }) : tx("{n} d", { n: d });
};

function future(ms) {
  const s = (ms - Date.now()) / 1000;
  if (s < 45) return tx("in a moment");
  if (s < 3600) return tx("in {n} min", { n: Math.round(s / 60) });
  if (s < 86400) return tx("in {n} h", { n: Math.round(s / 3600) });
  return tx("in {n} days", { n: Math.round(s / 86400) });
}

const utcText = (ms) => new Date(ms).toISOString().replace("T", " ").slice(0, 19);

/** A time: relative when recent, the absolute local time and UTC on hover (and for screen readers). */
ui.time = (iso, opts = {}) => {
  if (!iso) return h("span", { class: "muted", text: opts.none ?? "–" });
  const ms = typeof iso === "number" ? iso : toMs(iso);
  if (!Number.isFinite(ms)) return h("span", { text: String(iso) });
  const absolute = tx("{time} (your time) · {utc} UTC", { time: fmtFull(ms), utc: utcText(ms) });
  const text = opts.absolute ? fmtFull(ms) : ms > Date.now() + 1000 ? future(ms) : ago(ms);
  return h("time", { datetime: new Date(ms).toISOString(), title: absolute, "aria-label": absolute, text });
};

/** Health and protection states with one word each, the same everywhere. */
const HEALTH = {
  healthy: ["ok", tx("Healthy")], degraded: ["warn", tx("Degraded")], critical: ["bad", tx("Critical")],
  disconnected: ["bad", tx("Disconnected")], unknown: ["unknown", tx("No information")], unconfigured: ["off", tx("Not configured")],
  unavailable: ["off", tx("Not available")], unimplemented: ["off", tx("Not implemented")],
  protected: ["ok", tx("Protected")], unprotected: ["warn", tx("Not protected")], na: ["na", tx("Not applicable")],
};
/** A health or protection state chip: ui.health("degraded"), ui.health("unconfigured", "custom words"). */
ui.health = (kind, text, opts) => { const [tone, word] = HEALTH[kind] || HEALTH.unknown; return ui.status(tone, text || word, opts); };

const when = (iso) => (iso ? fmtFull(toMs(iso)) : "–");
const pct = (fraction) => `${Math.round(fraction * 100)}${NBSP}%`;

// ------------------------------------------------------------------ icons (16 px strokes, decorative unless labelled)

const ICONS = {
  server: "M2.5 3.5h11v4h-11zM2.5 8.5h11v4h-11zM5 5.5h.01M5 10.5h.01",
  bell: "M8 2.5a3.5 3.5 0 0 0-3.5 3.5v2.5L3 11h10l-1.5-2.5V6A3.5 3.5 0 0 0 8 2.5zM6.5 13a1.5 1.5 0 0 0 3 0",
  activity: "M2 8h3l2-4.5 2 9 2-4.5h3",
  nodes: "M4 4.5a1.5 1.5 0 1 0 0-.01M12 4.5a1.5 1.5 0 1 0 0-.01M8 12.5a1.5 1.5 0 1 0 0-.01M5.3 5.2l2 5.6M10.7 5.2l-2 5.6M5.5 4h5",
  box: "M2.5 5 8 2.5 13.5 5v6L8 13.5 2.5 11zM2.5 5 8 7.5 13.5 5M8 7.5v6",
  disk: "M2.5 4.5c0-1.1 2.5-2 5.5-2s5.5.9 5.5 2v7c0 1.1-2.5 2-5.5 2s-5.5-.9-5.5-2zM2.5 4.5c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2M2.5 8c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2",
  clock: "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM8 5v3.2l2 1.3",
  shield: "M8 2 3 4v3.5c0 3 2.2 5.4 5 6.5 2.8-1.1 5-3.5 5-6.5V4zM6 8l1.5 1.5L10.5 6.5",
  lock: "M4 7.5h8v6H4zM5.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2",
  key: "M10 2.5a3.5 3.5 0 1 1-2.9 5.4L2.5 12.5v1h2v-1.5H6V10.5h1.5l.6-.6",
  gear: "M8 5.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4",
  ok: "M3.5 8.5l3 3 6-7",
  warn: "M8 2.5 1.5 13.5h13zM8 6.5v3.2M8 11.6h.01",
  bad: "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4",
  info: "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM8 7.2v3.6M8 5.2h.01",
  off: "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM5 8h6",
  unknown: "M6.3 6.2a1.8 1.8 0 1 1 2.4 1.7c-.5.2-.7.6-.7 1.1v.4M8 11.6h.01",
  chevron: "M6 4l4 4-4 4",
  menu: "M2.5 4.5h11M2.5 8h11M2.5 11.5h11",
  plus: "M8 3.5v9M3.5 8h9",
  refresh: "M13 8a5 5 0 1 1-1.5-3.6M13 2.5v3h-3",
  copy: "M5.5 5.5h7v7h-7zM3.5 10.5v-7h7",
  external: "M9.5 2.5h4v4M13.5 2.5 8 8M11.5 9.5v4h-9v-9h4",
};

/** An inline icon. Decorative (aria-hidden) unless a label is given. */
function icon(name, label) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("class", "ic");
  if (label) { svg.setAttribute("role", "img"); svg.setAttribute("aria-label", label); } else svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", ICONS[name] || ICONS.unknown);
  svg.append(path);
  return svg;
}
ui.icon = icon;

// ------------------------------------------------------------------ building blocks

const STATUS_ICON = { ok: "ok", warn: "warn", bad: "bad", info: "info", live: "activity", off: "off", unknown: "unknown", na: "off" };

/** A state chip: icon plus word, so it never relies on colour alone. */
ui.status = (kind, text, opts = {}) => h("span", { class: `st st-${kind}`, title: opts.title || null }, icon(STATUS_ICON[kind] || "unknown"), h("span", { text }));

ui.page = ({ title, scope, intro, more, actions = [], crumbs = [] }, ...children) => {
  const sec = ADMIN.sections.get(adm.section);
  const group = sec ? ADMIN.groups.find((g) => g.key === sec.group) : null;
  const trail = [tx("Administration"), group?.label, ...(crumbs.length ? [h("a", { href: `#admin/${adm.section}`, text: sec?.label })] : []), ...crumbs].filter(Boolean);
  const updated = h("span", { class: "adm-updated muted", id: "adm-updated" });
  const head = h("header", { class: "adm-page-head" },
    h("nav", { class: "adm-crumbs", "aria-label": tx("Administration sections") },
      ...trail.flatMap((c, i) => [i ? h("span", { class: "sep", "aria-hidden": "true", text: "/" }) : null, typeof c === "string" ? h("span", { text: c }) : c])),
    h("div", { class: "adm-title-row" },
      h("h1", { text: title }),
      scope ? scopeChip(scope) : null,
      h("span", { class: "spacer" }),
      updated,
      h("button", { type: "button", class: "ghost icon-btn", title: tx("Refresh"), "aria-label": tx("Refresh"), onclick: () => renderAdmin(true) }, icon("refresh")),
      ...actions),
    intro || more ? h("div", { class: "adm-intro-row" },
      intro ? h("p", { class: "adm-intro", text: intro }) : null,
      more ? h("details", { class: "adm-more" }, h("summary", { text: tx("What is this?") }),
        ...(Array.isArray(more) ? more : [more]).map((m) => (m instanceof Node ? m : h("p", { text: m })))) : null) : null);
  return h("div", { class: "adm-page" }, head, ...children);
};

/** The page's status strip: what needs the reader now and the one action that fixes each thing; one quiet line when nothing does. */
ui.attention = (items = [], opts = {}) => {
  const list = items.filter(Boolean).sort((a, b) => ({ bad: 0, warn: 1, info: 2 }[a.tone] ?? 3) - ({ bad: 0, warn: 1, info: 2 }[b.tone] ?? 3));
  if (!list.length) {
    return h("div", { class: "adm-attn ok", role: "status" }, icon("ok"), h("strong", { text: tx("All in order") }), opts.ok ? h("span", { class: "muted", text: opts.ok }) : null);
  }
  const worst = list[0].tone === "bad" ? "bad" : list[0].tone === "warn" ? "warn" : "info";
  return h("section", { class: `adm-attn ${worst}`, "aria-label": txn("{n} thing needs your attention", "{n} things need your attention", list.length, { n: num(list.length) }) },
    h("div", { class: "adm-attn-head" }, icon(worst === "info" ? "info" : worst),
      h("strong", { text: txn("{n} thing needs your attention", "{n} things need your attention", list.length, { n: num(list.length) }) })),
    h("ul", {}, ...list.map((it) => {
      const a = it.action;
      const btn = !a ? null : h("button", { type: "button", class: "small", text: a.label, onclick: a.section ? () => go(a.section, a.arg || "") : a.run });
      return h("li", { class: `t-${it.tone || "info"}` }, icon(it.tone === "bad" ? "bad" : it.tone === "warn" ? "warn" : "info"),
        h("div", { class: "what" }, h("span", { class: "ttl", text: it.title }), it.text ? h("span", { class: "muted small", text: it.text }) : null),
        btn);
    })));
};

/** Tabs that split a long page; the chosen tab is kept while the console stays on that page (refreshes included). */
const TAB_CHOICE = new Map();
ui.tabs = ({ id, tabs }) => {
  const list = tabs.filter(Boolean);
  let current = list.find((t) => t.key === TAB_CHOICE.get(id)) ? TAB_CHOICE.get(id) : list[0]?.key;
  const panel = h("div", { class: "adm-tabpanel", role: "tabpanel", id: `tp-${id}`, tabindex: "0" });
  const buttons = list.map((t) => h("button", { type: "button", role: "tab", id: `tb-${id}-${t.key}`, "aria-controls": `tp-${id}`,
    onclick: () => select(t.key), onkeydown: (ev) => {
      const i = list.indexOf(t);
      const next = ev.key === "ArrowRight" ? list[(i + 1) % list.length] : ev.key === "ArrowLeft" ? list[(i - 1 + list.length) % list.length] : null;
      if (next) { ev.preventDefault(); select(next.key); bar.querySelector(`#tb-${CSS.escape(id)}-${CSS.escape(next.key)}`)?.focus(); }
    } }, t.label, t.count ? h("span", { class: `cnt ${t.tone || ""}`, text: String(t.count) }) : null));
  const bar = h("div", { class: "adm-tabs", role: "tablist" }, ...buttons);
  const select = async (key) => {
    current = key; TAB_CHOICE.set(id, key);
    buttons.forEach((b, i) => { const on = list[i].key === key; b.setAttribute("aria-selected", String(on)); b.tabIndex = on ? 0 : -1; });
    panel.setAttribute("aria-labelledby", `tb-${id}-${key}`);
    const t = list.find((x) => x.key === key);
    panel.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
    try {
      const node = await t.render();
      if (current === key) panel.replaceChildren(...(Array.isArray(node) ? node : [node]));
    } catch (err) {
      if (current === key) panel.replaceChildren(ui.empty({ kind: err.status === 403 ? "forbidden" : "error", text: err.message }));
    }
  };
  if (current) select(current);
  return h("div", { class: "adm-tabset" }, bar, panel);
};

/** A row's secondary actions behind one "⋯" button; a disabled item says why. */
ui.menu = (items, label) => {
  const list = items.filter(Boolean);
  if (!list.length) return null;
  const wrap = h("span", { class: "adm-menu" });
  const pop = h("div", { class: "adm-menu-pop", role: "menu", hidden: true });
  const btn = h("button", { type: "button", class: "ghost icon-btn small", "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": label || tx("More actions"), title: label || tx("More actions"), text: "⋯" });
  const close = () => { pop.hidden = true; btn.setAttribute("aria-expanded", "false"); document.removeEventListener("click", outside, true); };
  const outside = (ev) => { if (!wrap.contains(ev.target)) close(); };
  const entries = list.map((it) => h("button", { type: "button", role: "menuitem", class: it.danger ? "danger-text" : "",
    "aria-disabled": it.disabled ? "true" : null, title: it.disabled || it.hint || null,
    onclick: (ev) => { ev.stopPropagation(); if (it.disabled) { toast(it.disabled); return; } close(); it.run(); } }, it.label));
  pop.append(...entries);
  btn.addEventListener("click", (ev) => {
    ev.stopPropagation();
    if (!pop.hidden) { close(); return; }
    pop.hidden = false; btn.setAttribute("aria-expanded", "true");
    // fixed to the viewport so a scrolling table does not clip it; it closes when the page scrolls
    const r = btn.getBoundingClientRect();
    const below = window.innerHeight - r.bottom > pop.offsetHeight + 8;
    pop.style.top = `${below ? r.bottom + 4 : Math.max(8, r.top - pop.offsetHeight - 4)}px`;
    pop.style.left = `${Math.max(8, r.right - pop.offsetWidth)}px`;
    entries[0]?.focus({ preventScroll: true });
    document.addEventListener("click", outside, true);
    window.addEventListener("scroll", close, { once: true, capture: true });
  });
  pop.addEventListener("keydown", (ev) => {
    const i = entries.indexOf(document.activeElement);
    if (ev.key === "Escape") { ev.preventDefault(); close(); btn.focus(); }
    else if (ev.key === "ArrowDown") { ev.preventDefault(); entries[(i + 1) % entries.length].focus(); }
    else if (ev.key === "ArrowUp") { ev.preventDefault(); entries[(i - 1 + entries.length) % entries.length].focus(); }
  });
  wrap.append(btn, pop);
  return wrap;
};

/** A technical word with its plain explanation, readable with the mouse and with the keyboard. */
ui.term = (text, explanation) => h("span", { class: "adm-term", tabindex: "0", "data-tip": explanation, "aria-label": `${text}: ${explanation}` }, text);

/** A folded block: what is fine, or what is rarely needed. */
ui.fold = (summary, ...children) => h("details", { class: "adm-fold" }, h("summary", {}, summary), h("div", { class: "adm-fold-body" }, ...children));

/** What a page's settings apply to: the whole server, this node, one namespace, or the caller's namespaces. */
function scopeChip(scope) {
  const kinds = {
    server: [tx("Whole server"), tx("Applies to every namespace of this server")],
    node: [tx("This node"), tx("Applies to this server process only")],
    mine: [tx("Your namespaces"), tx("Your token administers only some namespaces; you see and change only those")],
  };
  if (typeof scope === "object" && scope.ns) return h("span", { class: "scope scope-ns", title: tx("Applies only to this namespace") }, h("span", { class: "muted", text: tx("Namespace") }), h("code", { text: scope.ns }));
  const [label, hint] = kinds[scope] || [String(scope), ""];
  return h("span", { class: `scope scope-${scope}`, title: hint }, label);
}
ui.scope = scopeChip;

ui.panel = (title, opts = {}, ...children) => h("section", { class: "adm-panel", id: opts.id || null, "aria-label": title || null },
  title || opts.actions ? h("div", { class: "adm-panel-head" }, title ? h("h2", { text: title }) : null, opts.note ? h("span", { class: "muted small", text: opts.note }) : null, h("span", { class: "spacer" }), ...(opts.actions || [])) : null,
  ...children);

ui.stats = (...items) => h("div", { class: "adm-stats" }, ...items.filter(Boolean));

ui.stat = (label, value, opts = {}) => {
  const tag = opts.onclick ? "button" : "div";
  return h(tag, { class: `adm-stat ${opts.tone ? "tone-" + opts.tone : ""}`, type: opts.onclick ? "button" : null, onclick: opts.onclick || null, title: opts.hint || null },
    h("span", { class: "label", text: label }),
    h("span", { class: "value" }, value instanceof Node ? value : String(value ?? "–")),
    opts.sub ? h("span", { class: "sub" }, opts.sub instanceof Node ? opts.sub : String(opts.sub)) : null);
};

ui.kv = (rows) => h("dl", { class: "adm-kv" }, ...rows.filter((r) => r && r[1] !== undefined && r[1] !== null && r[1] !== "")
  .flatMap(([k, v, extra]) => [h("dt", { text: k }), h("dd", {}, v instanceof Node ? v : h("span", { text: String(v) }), extra || null)]));

ui.notice = (kind, title, text, ...extra) => h("div", { class: `adm-notice n-${kind}`, role: kind === "bad" ? "alert" : null },
  icon(kind === "ok" ? "ok" : kind === "bad" ? "bad" : kind === "warn" ? "warn" : "info"),
  h("div", {}, title ? h("strong", { text: title }) : null, text ? h("p", { text }) : null, ...extra));

ui.meter = (fraction, opts = {}) => {
  const f = Math.max(0, Math.min(1, Number(fraction) || 0));
  const fill = h("span", { class: `fill ${opts.tone || (f >= 1 ? "bad" : f >= 0.8 ? "warn" : "")}` });
  fill.style.width = `${(f * 100).toFixed(1)}%`;
  return h("span", { class: "adm-meter", role: "meter", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.round(f * 100)), "aria-label": opts.label || pct(f) },
    h("span", { class: "track" }, fill), opts.text === false ? null : h("span", { class: "n", text: opts.text || pct(f) }));
};

ui.empty = ({ kind = "none", title, text, action } = {}) => {
  const defaults = {
    none: [tx("Nothing here yet"), "", "info"],
    filtered: [tx("No results for these filters"), tx("Clear the search and filters"), "info"],
    forbidden: [tx("Not allowed"), tx("Your token cannot see this."), "lock"],
    offline: [tx("Server unreachable"), tx("The console lost the connection. It retries on the next refresh."), "bad"],
    unconfigured: [tx("Not configured"), "", "off"],
    unimplemented: [tx("Not implemented"), "", "off"],
    error: [tx("Something went wrong"), "", "bad"],
  };
  const [t, x, ic] = defaults[kind] || defaults.none;
  return h("div", { class: `adm-empty e-${kind}`, role: kind === "error" || kind === "offline" ? "alert" : null },
    icon(ic), h("strong", { text: title || t }), (text ?? x) ? h("p", { text: text ?? x }) : null, action || null);
};

ui.copy = (text, label) => h("button", { type: "button", class: "ghost small copy-btn", title: tx("Copy"), "aria-label": label || tx("Copy"), onclick: async (ev) => {
  ev.stopPropagation();
  try { await navigator.clipboard.writeText(text); toast(tx("Copied")); } catch { toast(tx("Copy is not available here")); }
} }, icon("copy"));

let fieldSeq = 0;
ui.field = (label, control, opts = {}) => {
  const id = control.id || `f${++fieldSeq}`;
  control.id = id;
  const hint = opts.hint ? h("span", { class: "hint", id: `${id}-hint`, text: opts.hint }) : null;
  const error = h("span", { class: "field-error", id: `${id}-err`, role: "alert", text: opts.error || "" });
  control.setAttribute("aria-describedby", [hint ? `${id}-hint` : "", `${id}-err`].filter(Boolean).join(" "));
  const wrap = h("div", { class: "adm-field" }, h("label", { for: id, text: label }), control, hint, error);
  wrap.setError = (text) => { error.textContent = text || ""; control.setAttribute("aria-invalid", text ? "true" : "false"); };
  return wrap;
};
ui.input = (attrs = {}) => h("input", { autocomplete: "off", spellcheck: "false", ...attrs });
ui.select = (options, value, attrs = {}) => {
  const s = h("select", attrs, ...options.map(([v, label]) => h("option", { value: v, text: label })));
  if (value !== undefined && value !== null) s.value = value;
  return s;
};
ui.check = (label, checked, attrs = {}) => {
  const c = h("input", { type: "checkbox", ...attrs }); c.checked = !!checked;
  const wrap = h("label", { class: "adm-check" }, c, h("span", { text: label }));
  wrap.input = c;
  return wrap;
};
/** Buttons that pick one option (a radio group for assistive technology). */
ui.segmented = (options, value, onchange, label) => {
  const group = h("div", { class: "adm-seg", role: "radiogroup", "aria-label": label || null });
  const draw = () => group.replaceChildren(...options.map(([v, text]) => h("button", { type: "button", role: "radio", "aria-checked": String(v === group.value), class: v === group.value ? "on" : "",
    onclick: () => { group.value = v; draw(); onchange?.(v); } }, text)));
  group.value = value;
  draw();
  return group;
};

// ------------------------------------------------------------------ tables

function loadTablePrefs(id) { try { return JSON.parse(localStorage.getItem(`ll-adm-table:${id}`) || "{}"); } catch { return {}; } }
function saveTablePrefs(id, prefs) { try { localStorage.setItem(`ll-adm-table:${id}`, JSON.stringify(prefs)); } catch { /* not remembered */ } }

/**
 * A resource table: search, filters, sort, pages and column choice, remembered per table id.
 * columns: [{ key, label, num, sort (value fn or false), render (row → node|text), optional (can be hidden), hidden (by default) }]
 * filters: [{ key, label, options: [[value, label]], test: (row, value) → bool }]
 */
ui.table = ({ id, columns, rows, search, filters = [], pageSize = 25, empty, onRow, rowLabel, caption, toolbar = [] }) => {
  const prefs = { sort: null, dir: 1, hidden: columns.filter((c) => c.hidden).map((c) => c.key), size: pageSize, ...(id ? loadTablePrefs(id) : {}) };
  const st = { q: "", page: 0, filter: Object.fromEntries(filters.map((f) => [f.key, ""])) };
  const wrap = h("div", { class: "adm-table" });
  const body = h("div", {});
  const searchBox = search ? ui.input({ type: "search", class: "adm-search", placeholder: tx("Search"), "aria-label": tx("Search this table"), "data-table-search": "" }) : null;
  searchBox?.addEventListener("input", () => { st.q = searchBox.value.trim().toLowerCase(); st.page = 0; draw(); });
  const filterEls = filters.map((f) => {
    const s = ui.select([["", `${f.label}: ${tx("All")}`], ...f.options], "", { "aria-label": f.label });
    s.addEventListener("change", () => { st.filter[f.key] = s.value; st.page = 0; draw(); });
    return s;
  });
  const optional = columns.filter((c) => c.optional);
  const colBtn = optional.length ? h("details", { class: "adm-cols" }, h("summary", { title: tx("Show or hide columns"), text: tx("Columns") }),
    h("div", { class: "menu" }, ...optional.map((c) => { const ck = ui.check(c.label, !prefs.hidden.includes(c.key)); ck.input.addEventListener("change", () => {
      prefs.hidden = ck.input.checked ? prefs.hidden.filter((k) => k !== c.key) : [...prefs.hidden, c.key]; if (id) saveTablePrefs(id, prefs); draw(); }); return ck; }))) : null;
  const bar = searchBox || filterEls.length || colBtn || toolbar.length ? h("div", { class: "adm-table-bar" }, searchBox, ...filterEls, h("span", { class: "spacer" }), ...toolbar, colBtn) : null;
  wrap.append(...[bar, body].filter(Boolean));

  const visible = () => columns.filter((c) => !prefs.hidden.includes(c.key));
  const sortValue = (c, r) => (typeof c.sort === "function" ? c.sort(r) : r[c.key]);
  function draw() {
    let list = rows.filter((r) => (!st.q || (search ? search(r) : "").toLowerCase().includes(st.q)) && filters.every((f) => !st.filter[f.key] || f.test(r, st.filter[f.key])));
    const sc = columns.find((c) => c.key === prefs.sort && c.sort !== false);
    if (sc) list = [...list].sort((a, b) => { const x = sortValue(sc, a); const y = sortValue(sc, b); return (x === y ? 0 : x === undefined || x === null ? 1 : y === undefined || y === null ? -1 : x < y ? -1 : 1) * prefs.dir; });
    if (!rows.length) { body.replaceChildren(ui.empty(empty || {})); return; }
    if (!list.length) { body.replaceChildren(ui.empty({ kind: "filtered", action: h("button", { type: "button", class: "ghost", onclick: () => { st.q = ""; if (searchBox) searchBox.value = ""; for (const [i, f] of filters.entries()) { st.filter[f.key] = ""; filterEls[i].value = ""; } draw(); } }, tx("Clear filters")) })); return; }
    const size = Number(prefs.size) || pageSize;
    const pages = Math.max(1, Math.ceil(list.length / size));
    st.page = Math.min(st.page, pages - 1);
    const slice = list.slice(st.page * size, st.page * size + size);
    const cols = visible();
    const head = h("tr", {}, ...cols.map((c) => {
      const sorted = prefs.sort === c.key;
      const th = h("th", { class: c.num ? "num" : "", scope: "col", "aria-sort": sorted ? (prefs.dir > 0 ? "ascending" : "descending") : null });
      if (c.sort === false || !c.label) th.textContent = c.label || "";
      else th.append(h("button", { type: "button", class: "th-sort", title: tx("Sort by {column}", { column: c.label }), onclick: () => {
        prefs.dir = prefs.sort === c.key ? -prefs.dir : 1; prefs.sort = c.key; if (id) saveTablePrefs(id, prefs); draw(); } }, c.label, sorted ? h("span", { class: "arrow", "aria-hidden": "true", text: prefs.dir > 0 ? "▲" : "▼" }) : null));
      return th;
    }));
    const trs = slice.map((r) => {
      const tr = h("tr", onRow ? { class: "click", tabindex: "0", "aria-label": rowLabel ? rowLabel(r) : null, onclick: (ev) => { if (!ev.target.closest("button, a, input, select, summary")) onRow(r); },
        onkeydown: (ev) => { if (ev.key === "Enter" && ev.target === tr) onRow(r); } } : {},
      ...cols.map((c) => { const v = c.render ? c.render(r) : r[c.key]; return h("td", { class: c.num ? "num" : c.cls || "" }, v instanceof Node || Array.isArray(v) ? v : v === null || v === undefined ? "" : String(v)); }));
      return tr;
    });
    const table = h("table", { class: "adm-grid-table" }, caption ? h("caption", { class: "sr-only", text: caption }) : null, h("thead", {}, head), h("tbody", {}, ...trs));
    const sizeSel = ui.select([[10, "10"], [25, "25"], [50, "50"], [100, "100"]], String(size), { "aria-label": tx("Rows per page") });
    sizeSel.addEventListener("change", () => { prefs.size = Number(sizeSel.value); st.page = 0; if (id) saveTablePrefs(id, prefs); draw(); });
    const pager = list.length > 10 ? h("div", { class: "adm-pager" },
      h("span", { class: "muted", text: tx("{from}–{to} of {total}", { from: num(st.page * size + 1), to: num(st.page * size + slice.length), total: num(list.length) }) }),
      h("span", { class: "spacer" }), sizeSel,
      h("button", { type: "button", class: "ghost icon-btn", disabled: st.page === 0, "aria-label": tx("Previous page"), onclick: () => { st.page--; draw(); } }, "‹"),
      h("button", { type: "button", class: "ghost icon-btn", disabled: st.page >= pages - 1, "aria-label": tx("Next page"), onclick: () => { st.page++; draw(); } }, "›")) : null;
    body.replaceChildren(h("div", { class: "adm-scroll" }, table), pager || "");
  }
  draw();
  return wrap;
};

// ------------------------------------------------------------------ dialogs, side panels and confirmations

function openDialog(cls, title, body, actions = []) {
  const titleId = `dlg${++fieldSeq}`;
  const closeBtn = h("button", { type: "button", class: "ghost icon-btn dlg-x", "aria-label": tx("Close") }, "×");
  const d = h("dialog", { class: cls, "aria-labelledby": titleId },
    h("div", { class: "dlg-head" }, h("h2", { id: titleId, text: title }), closeBtn),
    h("div", { class: "dlg-body" }, body),
    actions.length ? h("div", { class: "dlg-actions" }, ...actions.filter(Boolean)) : null);
  closeBtn.addEventListener("click", () => d.close());
  d.addEventListener("close", () => d.remove());
  d.addEventListener("click", (ev) => { if (ev.target === d) d.close(); }); // the backdrop
  document.body.append(d);
  d.showModal();
  return d;
}
ui.dialog = (title, body, actions) => openDialog("adm-dialog", title, body, actions);
ui.drawer = (title, body, actions, opts = {}) => openDialog(`adm-drawer${opts.wide ? " wide" : ""}`, title, body, actions);

/** Runs `run` once even if the button is pressed twice; the button shows that it is working. */
function once(button, run) {
  let busy = false;
  return async () => {
    if (busy) { toast(tx("Already running")); return; }
    busy = true; button.disabled = true; const label = button.textContent; button.textContent = tx("Working…");
    try { await run(); } finally { busy = false; button.disabled = false; button.textContent = label; }
  };
}
ui.once = once;

/**
 * A confirmation that says what will happen before it happens.
 * impact: lines describing the consequence; typed: a word (the resource name) to type for irreversible actions.
 */
ui.confirm = ({ title, resource, impact = [], typed, verb, danger = true, run }) => {
  const go = h("button", { type: "button", class: danger ? "danger" : "primary", disabled: !!typed }, verb);
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const typedInput = typed ? ui.input({ placeholder: typed, "aria-label": tx("Type {expected} to confirm", { expected: typed }) }) : null;
  typedInput?.addEventListener("input", () => { go.disabled = typedInput.value !== typed; });
  const body = h("div", { class: "adm-confirm" },
    resource ? h("div", { class: "res" }, h("span", { class: "muted", text: tx("Resource") }), h("code", { text: resource })) : null,
    impact.length ? h("div", {}, h("span", { class: "muted small", text: tx("What happens") }), h("ul", { class: "impact" }, ...impact.filter(Boolean).map((l) => h("li", { text: l })))) : null,
    typedInput ? ui.field("", typedInput, {}) : null);
  if (typedInput) body.lastChild.querySelector("label").replaceChildren(tx("Type"), " ", h("code", { text: typed }), " ", tx("to confirm"));
  const d = ui.dialog(title, body, [cancel, go]);
  cancel.addEventListener("click", () => d.close());
  go.addEventListener("click", once(go, async () => { await run(); d.close(); }));
  (typedInput || cancel).focus();
  return d;
};

/** A new secret, shown once: copy it now; it is never shown again. */
ui.secret = (title, secret, summary = []) => {
  const box = h("code", { class: "adm-secret", text: secret });
  const d = ui.dialog(title, h("div", { class: "adm-form" }, box, ...summary), [
    h("button", { type: "button", onclick: async () => { try { await navigator.clipboard.writeText(secret); toast(tx("Copied")); } catch { toast(tx("Copy is not available here")); } } }, icon("copy"), " ", tx("Copy")),
    h("button", { type: "button", class: "primary", onclick: () => d.close() }, tx("Close"))]);
  // The secret leaves the page with the dialog.
  d.addEventListener("close", () => { box.textContent = ""; });
  return d;
};

// ------------------------------------------------------------------ charts

/**
 * A time chart drawn as SVG lines: points [{t, ...}], series [{key, label, tone}]. No invented values: gaps stay gaps.
 */
ui.chart = ({ points, series, height = 120, unit = "", format = (v) => num(Math.round(v)), label }) => {
  const ns = "http://www.w3.org/2000/svg";
  const w = 600; const pad = 4;
  const ts = points.map((p) => toMs(p.t));
  const t0 = Math.min(...ts); const t1 = Math.max(...ts);
  const values = series.flatMap((s) => points.map((p) => p[s.key]).filter((v) => Number.isFinite(v)));
  const max = Math.max(1e-9, ...values);
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${w} ${height}`);
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("class", "adm-chart-svg");
  svg.setAttribute("role", "img");
  const last = series.map((s) => { const p = [...points].reverse().find((q) => Number.isFinite(q[s.key])); return p ? `${s.label}: ${format(p[s.key])}${unit}` : ""; }).filter(Boolean).join(", ");
  svg.setAttribute("aria-label", `${label || ""} ${last}`.trim());
  for (const frac of [0.5, 1]) {
    const y = height - pad - frac * (height - 2 * pad);
    const g = document.createElementNS(ns, "line");
    for (const [k, v] of Object.entries({ x1: 0, x2: w, y1: y, y2: y, class: "grid" })) g.setAttribute(k, v);
    svg.append(g);
  }
  for (const s of series) {
    let d = ""; let pen = false;
    for (const p of points) {
      const v = p[s.key];
      if (!Number.isFinite(v)) { pen = false; continue; }
      const x = t1 === t0 ? w : ((toMs(p.t) - t0) / (t1 - t0)) * w;
      const y = height - pad - (v / max) * (height - 2 * pad);
      d += `${pen ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`; pen = true;
    }
    const path = document.createElementNS(ns, "path");
    path.setAttribute("d", d || "M0 0");
    path.setAttribute("class", `line tone-${s.tone || "accent"}`);
    svg.append(path);
  }
  return h("figure", { class: "adm-chart" },
    h("div", { class: "adm-chart-legend" }, ...series.map((s) => { const p = [...points].reverse().find((q) => Number.isFinite(q[s.key]));
      return h("span", { class: `lg tone-${s.tone || "accent"}` }, h("span", { class: "sw", "aria-hidden": "true" }), s.label, h("b", { text: p ? `${format(p[s.key])}${unit}` : "–" })); }),
    h("span", { class: "spacer" }), h("span", { class: "muted small", text: `max ${format(max)}${unit}` })),
    svg,
    h("div", { class: "adm-chart-axis muted small" }, ui.time(points[0]?.t, { absolute: true }), h("span", { class: "spacer" }), ui.time(points[points.length - 1]?.t, { absolute: true })));
};

// ------------------------------------------------------------------ refresh and the operations tray

/** Calls fn every ms while this page is shown and the browser tab is visible. */
ui.poll = (fn, ms) => {
  const seq = adm.seq;
  const handle = { timer: 0 };
  const tick = async () => {
    if (seq !== adm.seq) return;
    if (!document.hidden) { try { await fn(); } catch { /* the next tick retries */ } }
    if (seq === adm.seq) handle.timer = setTimeout(tick, ms);
  };
  handle.timer = setTimeout(tick, ms);
  adm.polls.push(handle);
  return handle;
};

const tray = { items: [], el: null };

/** Follows an operation started here; it stays visible while you move between sections. */
ui.track = (label, promise) => {
  const item = { label, state: "running", start: Date.now(), end: 0, error: "" };
  tray.items.unshift(item);
  tray.items = tray.items.slice(0, 20);
  drawTray();
  Promise.resolve(promise).then(() => { item.state = "done"; }, (err) => { item.state = "failed"; item.error = err?.message || ""; })
    .finally(() => { item.end = Date.now(); drawTray(); });
  return promise;
};

function drawTray() {
  if (!tray.el) {
    tray.el = h("aside", { class: "adm-tray", "aria-label": tx("Operations started from this page"), "aria-live": "polite" });
    document.body.append(tray.el);
  }
  const running = tray.items.filter((i) => i.state === "running").length;
  tray.el.hidden = !tray.items.length || state.view !== "admin";
  const open = tray.el.querySelector("details")?.open ?? running > 0;
  tray.el.replaceChildren(h("details", { open },
    h("summary", {}, icon(running ? "activity" : "ok"), running ? tx("{n} running", { n: running }) : tx("Operations")),
    h("ul", {}, ...tray.items.map((i) => h("li", { class: `ti-${i.state}` },
      ui.status(i.state === "running" ? "live" : i.state === "done" ? "ok" : "bad", i.state === "running" ? tx("running") : i.state === "done" ? tx("done") : tx("failed")),
      h("span", { class: "lbl", text: i.label }),
      h("span", { class: "muted small", text: ui.duration(((i.end || Date.now()) - i.start) / 1000) }),
      i.error ? h("span", { class: "err small", text: i.error }) : null))),
    h("div", { class: "row-end" }, h("button", { type: "button", class: "ghost small", onclick: () => { tray.items = tray.items.filter((i) => i.state === "running"); drawTray(); } }, tx("Clear finished")))));
}

// ------------------------------------------------------------------ sections, navigation and the address

const ADMIN = {
  groups: [
    { key: "system", label: tx("System") },
    { key: "data", label: tx("Data") },
    { key: "protection", label: tx("Protection") },
    { key: "automation", label: tx("Automation") },
  ],
  sections: new Map(),
  /** Registers a section: { key, group, label, icon, hotkey, render(arg) → node, badge() → number|null }. */
  section(def) { this.sections.set(def.key, def); },
};

function readAddress() {
  const m = /^#admin(?:\/([a-z-]+))?(?:\/(.+))?$/.exec(location.hash);
  if (!m) return false;
  adm.section = m[1] && ADMIN.sections.has(m[1]) ? m[1] : adm.section;
  adm.arg = m[2] ? decodeURIComponent(m[2]) : "";
  return true;
}

/** Opens a section (and an optional argument such as a namespace); the address can be bookmarked and shared. */
function go(section, arg = "") {
  const hash = `#admin/${section}${arg ? "/" + encodeURIComponent(arg) : ""}`;
  if (location.hash !== hash) history.pushState(null, "", hash);
  adm.section = section; adm.arg = arg;
  saveSession("ll-admin", section);
  if (state.view !== "admin") switchView("admin"); else renderAdmin();
}
ui.go = go;
ui.link = (section, arg, text) => h("a", { href: `#admin/${section}${arg ? "/" + encodeURIComponent(arg) : ""}`, text });

window.addEventListener("popstate", () => { if (readAddress() && adm.me) { if (state.view !== "admin") switchView("admin"); else renderAdmin(); } });

function collapsed() { try { return localStorage.getItem("ll-adm-nav") === "collapsed"; } catch { return false; } }

function renderAdminShell() {
  const nav = h("nav", { class: "adm-nav", id: "adm-nav", "aria-label": tx("Administration sections") });
  const main = h("div", { class: "adm-main", id: "adm-main", tabindex: "-1" });
  const root = h("div", { class: `adm${collapsed() ? " nav-collapsed" : ""}`, id: "adm-root" }, nav, main);
  $("view-admin").replaceChildren(root);
  drawNav();
  return main;
}

function drawNav() {
  const nav = $("adm-nav");
  if (!nav) return;
  const isCollapsed = $("adm-root").classList.contains("nav-collapsed");
  const toggle = h("button", { type: "button", class: "ghost icon-btn adm-nav-toggle", "aria-label": isCollapsed ? tx("Expand the menu") : tx("Collapse the menu"), title: isCollapsed ? tx("Expand the menu") : tx("Collapse the menu"),
    "aria-expanded": String(!isCollapsed), onclick: toggleNav }, icon("menu"));
  nav.replaceChildren(toggle, ...ADMIN.groups.map((g) => {
    const items = [...ADMIN.sections.values()].filter((s) => s.group === g.key && (!s.visible || s.visible()));
    if (!items.length) return null;
    return h("div", { class: "adm-nav-group", role: "group", "aria-label": g.label },
      h("span", { class: "adm-nav-label", text: g.label }),
      ...items.map((s) => {
        const count = s.badge ? s.badge() : null;
        return h("a", { href: `#admin/${s.key}`, class: adm.section === s.key ? "active" : "", "aria-current": adm.section === s.key ? "page" : null, title: s.label,
          onclick: (ev) => { ev.preventDefault(); go(s.key); } },
        icon(s.icon), h("span", { class: "lbl", text: s.label }),
        count ? h("span", { class: `cnt ${count.tone || ""}`, text: String(count.n), title: count.title || null }) : null,
        s.hotkey ? h("kbd", { class: "hk", "aria-hidden": "true", text: s.hotkey }) : null);
      }));
  }));
}

function toggleNav() {
  const root = $("adm-root");
  root.classList.toggle("nav-collapsed");
  try { localStorage.setItem("ll-adm-nav", root.classList.contains("nav-collapsed") ? "collapsed" : "open"); } catch { /* not remembered */ }
  drawNav();
}

async function renderAdmin(quiet = false) {
  if (!adm.me) return;
  if (!ADMIN.sections.has(adm.section)) adm.section = "overview";
  for (const p of adm.polls) clearTimeout(p.timer);
  adm.polls = [];
  const main = quiet && $("adm-main") ? $("adm-main") : renderAdminShell();
  if (quiet) drawNav();
  const seq = ++adm.seq;
  if (!quiet) main.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
  drawTray();
  try {
    const content = await ADMIN.sections.get(adm.section).render(adm.arg);
    if (seq !== adm.seq) return;
    const scrollTop = main.scrollTop;
    main.replaceChildren(content);
    if (quiet) main.scrollTop = scrollTop;
    adm.updated = Date.now();
    const u = $("adm-updated");
    if (u) u.replaceChildren(tx("Updated {when}", { when: "" }), ui.time(adm.updated, { absolute: true }));
    document.title = `${ADMIN.sections.get(adm.section).label} · LatticeLog`;
  } catch (err) {
    if (seq !== adm.seq) return;
    const kind = err.status === 0 ? "offline" : err.status === 403 ? "forbidden" : "error";
    main.replaceChildren(h("div", { class: "adm-page" }, ui.empty({ kind, title: kind === "error" ? tx("Could not load this section") : undefined, text: err.message,
      action: h("button", { type: "button", onclick: () => renderAdmin() }, tx("Try again")) })));
  }
}

// Keyboard: g then a section letter; / focuses the table search; [ collapses the menu; ? shows the help.
let chord = 0;
document.addEventListener("keydown", (ev) => {
  if (state.view !== "admin" || !adm.me || ev.ctrlKey || ev.metaKey || ev.altKey) return;
  if (ev.target.closest?.("input, textarea, select, [contenteditable], dialog")) return;
  if (chord && Date.now() - chord < 1500) {
    chord = 0;
    const s = [...ADMIN.sections.values()].find((x) => x.hotkey === ev.key.toLowerCase());
    if (s) { ev.preventDefault(); go(s.key); }
    return;
  }
  if (ev.key === "g") { chord = Date.now(); return; }
  if (ev.key === "/") { const box = document.querySelector("#adm-main [data-table-search]"); if (box) { ev.preventDefault(); box.focus(); } }
  if (ev.key === "[") { ev.preventDefault(); toggleNav(); }
  if (ev.key === "?") {
    ev.preventDefault();
    ui.dialog(tx("Keyboard shortcuts"), h("div", { class: "adm-form" },
      h("p", { text: tx("Go to a section: press g, then the letter shown next to it in the menu.") }),
      ui.kv([["/", tx("Focus the table search")], ["[", tx("Collapse or expand the menu")], ["?", tx("Show this help")]])), []);
  }
});

// The sections register after this file; open the section in the address once they have.
document.addEventListener("DOMContentLoaded", () => {
  const fromAddress = readAddress();
  if (!fromAddress) { const saved = loadSession("ll-admin"); if (saved) adm.section = saved; }
  // app.js may have connected before this file loaded.
  if (state.token && !$("app").hidden) adminProbe().then(() => {
    if (!adm.me) return;
    if (fromAddress && state.view !== "admin") switchView("admin");
    else if (state.view === "admin") { syncTabs(); renderAdmin(); }
  });
});
