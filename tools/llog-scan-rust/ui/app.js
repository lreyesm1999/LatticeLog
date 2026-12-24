// LatticeLog console (P23): a thin client of the read API. Log content is untrusted: everything is built with
// createElement/textContent, never parsed as markup. The token lives only in sessionStorage of this tab.
"use strict";
const $ = (id) => document.getElementById(id);

// "latticelog service ui" opens /ui#token=...: the fragment never reaches the server; it is moved to sessionStorage and
// removed from the address bar.
function takeHashToken() {
  const token = new URLSearchParams(location.hash.slice(1)).get("token");
  if (!token) return null;
  sessionStorage.setItem("ll-token", token);
  history.replaceState(null, "", location.pathname + location.search);
  return token;
}
takeHashToken();

// "latticelog-server open-console" (run by the Windows installer) opens /ui#setup=<code> while the server has no
// administrator: the one-time code fills the first-run form and is removed from the address bar. Kept in memory only.
function takeHashSetupCode() {
  const code = new URLSearchParams(location.hash.slice(1)).get("setup");
  if (!code) return "";
  history.replaceState(null, "", location.pathname + location.search);
  return code;
}
const linkedSetupCode = takeHashSetupCode();

// Every page has its address (#search/<source>, #sources/<folder>, #admin/<section>...): a reload, Back and Forward and
// a bookmark open that page. The last one is also kept in sessionStorage, like the token, for an address without a
// page (a new #token= link); a new tab starts in the explorer.
const VIEWS = ["sources", "search", "stats", "catalog", "admin", "access"];
const SOURCE_VIEWS = ["search", "stats", "catalog"]; // these show one source, named in their address
function loadSession(key) { try { return sessionStorage.getItem(key) || ""; } catch { return ""; } }
function saveSession(key, value) { try { sessionStorage.setItem(key, value || ""); } catch { /* blocked storage: not remembered */ } }

function loadPrefs() { try { return JSON.parse(localStorage.getItem("ll-prefs") || "{}"); } catch { return {}; } }
function savePrefs() { try { localStorage.setItem("ll-prefs", JSON.stringify({ range: state.range, order: $("order").value, by: state.statsBy })); } catch { /* private mode */ } }
const prefs = loadPrefs();

/** The page in the address: { view, arg } (arg: a source or a folder), or null when it names none. */
function readPlace() {
  const m = /^#([a-z]+)(?:\/(.*))?$/.exec(location.hash);
  if (!m || !VIEWS.includes(m[1])) return null;
  let arg = "";
  try { arg = decodeURIComponent(m[2] || ""); } catch { /* a malformed address: the page without its argument */ }
  return { view: m[1], arg };
}
const firstPlace = readPlace();

const state = {
  token: sessionStorage.getItem("ll-token") || "",
  ns: (firstPlace && SOURCE_VIEWS.includes(firstPlace.view) && firstPlace.arg) || sessionStorage.getItem("ll-ns") || "",
  namespaces: [],     // names of the sources that hold data (can be opened)
  sources: [],        // every source as /v1/sources describes it
  roots: [],          // registered folders, also the ones without sources yet
  fallback: false,    // talking to a server or an older service without /v1/sources
  manage: false,      // this page may manage remote access (opened on the service's machine with its token)
  view: firstPlace?.view || (VIEWS.includes(loadSession("ll-view")) ? loadSession("ll-view") : "sources"),
  cursor: null,
  loadingMore: false, // the next page of the current search is being fetched (infinite scroll)
  events: [],
  selected: -1,
  level: "",
  chips: [],          // extra filters: { expr }
  range: prefs.range || "24h",
  zoom: null,         // { from, to } in ms, set by clicking the histogram
  span: null,         // what the source holds: { min, max, records, bytes, segments, sealed, services }
  statsBy: prefs.by || "event",
  searchedWhere: "",  // the query text of the last search (a live refresh never runs one still being typed)
  seq: 0,
};

// ------------------------------------------------------------------ helpers

function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === null || v === undefined || v === false) continue;
    if (k === "class") el.className = v;
    else if (k === "text") el.textContent = v;
    else if (k === "title") el.title = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) if (c !== null && c !== undefined && c !== false) el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return el;
}

async function api(path, params = {}) {
  const url = new URL(path, location.origin);
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") url.searchParams.set(k, v);
  if (state.ns && !url.searchParams.has("ns")) url.searchParams.set("ns", state.ns);
  const resp = await fetch(url, { headers: { Authorization: "Bearer " + state.token } });
  const body = await resp.json().catch(() => ({}));
  if (!resp.ok) {
    const err = new Error(body.message || body.error || `HTTP ${resp.status}`);
    err.status = resp.status;
    err.code = body.error || "";
    throw err;
  }
  return body;
}

// Counts (/v1/stats) are reused for a short while, so going back and forth between views does not count again.
// Search, Refresh and anything that changes the query bypass it (a different query is a different key).
const statsCache = new Map();
const STATS_TTL = 20e3;
function cachedApi(path, params = {}) {
  const key = JSON.stringify([state.ns, path, Object.entries(params).filter(([, v]) => v !== undefined && v !== null && v !== "")]);
  const hit = statsCache.get(key);
  if (hit && Date.now() - hit.at < STATS_TTL) return hit.promise;
  const promise = api(path, params);
  statsCache.set(key, { at: Date.now(), promise });
  promise.catch(() => statsCache.delete(key));
  if (statsCache.size > 80) statsCache.delete(statsCache.keys().next().value);
  return promise;
}
const dropStatsCache = () => statsCache.clear();

const toMs = (iso) => Date.parse(String(iso).replace(/(\.\d{3})\d+/, "$1"));
const NUM = new Intl.NumberFormat(I18N.lang); // one formatter: toLocaleString() builds a new one on every call
const num = (n) => NUM.format(Number(n ?? 0));
const pad = (n, w = 2) => String(n).padStart(w, "0");
const baseLevel = (s) => String(s || "").replace(/\d+$/, "");
const DAY = 864e5;

function isToday(d) { const n = new Date(); return d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate(); }
function fmtDate(d) { return d.toLocaleDateString(I18N.lang, { month: "short", day: "numeric", year: d.getFullYear() === new Date().getFullYear() ? undefined : "numeric" }); }
function fmtClock(d, ms = true) { return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}` + (ms ? `.${pad(d.getMilliseconds(), 3)}` : ""); }
function fmtShort(ms) { const d = new Date(ms); return isToday(d) ? fmtClock(d, false).slice(0, 5) : `${fmtDate(d)} ${fmtClock(d, false).slice(0, 5)}`; }
function fmtFull(ms) { const d = new Date(ms); return `${fmtDate(d)} ${fmtClock(d)}`; }
function ago(ms) {
  const s = Math.round((Date.now() - ms) / 1000);
  if (s < 0) return tx("in the future");
  if (s < 45) return tx("just now");
  if (s < 3600) return tx("{n} min ago", { n: Math.round(s / 60) });
  if (s < 86400) return tx("{n} h ago", { n: Math.round(s / 3600) });
  const d = Math.round(s / 86400);
  return d === 1 ? tx("yesterday") : tx("{n} days ago", { n: d });
}
function duration(ms) {
  const s = ms / 1000;
  if (s < 60) return `${Math.round(s)} s`;
  if (s < 3600) return `${Math.round(s / 60)} min`;
  if (s < 2 * 86400) return tx("{n} hours", { n: Math.round(s / 3600) });
  return tx("{n} days", { n: Math.round(s / 86400) });
}
function bytes(n) {
  if (n === undefined || n === null) return "";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0; let v = n;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return `${v < 10 && i ? v.toFixed(1) : Math.round(v)} ${u[i]}`;
}
function toast(text) {
  const t = $("toast");
  t.textContent = text;
  raise(t); // over an open dialog too
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => lower(t), 1800);
}

// ------------------------------------------------------------------ menus and tooltips over the page

// They open in the browser's top layer (popover), so no table, sticky header or dialog covers or clips them. A browser
// without popovers shows them as fixed boxes above the page.
function raise(el) {
  el.classList.add("layer");
  el.hidden = false;
  if (!el.showPopover) return;
  el.popover = "manual";
  if (el.matches(":popover-open")) el.hidePopover(); // shown again, it goes over what opened since
  el.showPopover();
}
function lower(el) {
  if (el.hidePopover && el.matches(":popover-open")) el.hidePopover();
  el.hidden = true;
}

/** Puts a raised box under its anchor (side "top": over it), on the other side when it only fits there, inside the window. */
function place(el, anchor, { align = "start", side = "bottom", gap = 6 } = {}) {
  const a = anchor.getBoundingClientRect();
  const edge = 8;
  const scrolled = el.scrollTop;
  el.style.maxHeight = "";
  const { offsetWidth: w, offsetHeight: height } = el;
  const above = a.top - gap - edge;
  const below = window.innerHeight - a.bottom - gap - edge;
  const up = side === "top" ? above >= height || above >= below : below < height && above > below;
  const fit = Math.min(height, Math.max(80, up ? above : below));
  if (fit < height) { el.style.maxHeight = `${fit}px`; el.scrollTop = scrolled; }
  const x = align === "end" ? a.right - w : align === "center" ? a.left + a.width / 2 - w / 2 : a.left;
  el.style.left = `${Math.max(edge, Math.min(x, document.documentElement.clientWidth - w - edge))}px`;
  el.style.top = `${Math.max(edge, up ? a.top - gap - fit : a.bottom + gap)}px`;
}

/**
 * Opens a menu next to its button. It follows the button while the page scrolls or the menu changes size, and calls
 * onclose for a click elsewhere, Escape, or when the button leaves the screen. Returns the function that closes it.
 */
function openLayer(el, anchor, { onclose, ...where }) {
  const events = new AbortController();
  const { signal } = events;
  const close = () => { events.abort(); sizes.disconnect(); lower(el); };
  const dismiss = () => { close(); onclose?.(); };
  const follow = () => {
    const a = anchor.getBoundingClientRect();
    const gone = !el.isConnected || !a.width || a.bottom < 0 || a.top > window.innerHeight;
    if (gone) dismiss(); else place(el, anchor, where);
  };
  const sizes = new ResizeObserver(follow);
  raise(el);
  place(el, anchor, where);
  sizes.observe(el);
  document.addEventListener("pointerdown", (ev) => { if (!el.contains(ev.target) && !anchor.contains(ev.target)) dismiss(); }, { capture: true, signal });
  document.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape") return;
    ev.preventDefault(); ev.stopPropagation(); // only the menu closes, not the dialog or panel it is in
    dismiss(); anchor.focus();
  }, { capture: true, signal });
  window.addEventListener("scroll", (ev) => { if (!el.contains(ev.target)) follow(); }, { capture: true, passive: true, signal });
  window.addEventListener("resize", follow, { signal });
  return close;
}

// Explanations of terms: an element with data-tip shows it on hover and on keyboard focus.
const tip = { el: null, of: null };
function showTip(of) {
  if (tip.of === of) return;
  hideTip();
  if (!tip.el) { tip.el = h("div", { class: "tip-box", "aria-hidden": "true", hidden: true }); document.body.append(tip.el); } // the term's label already says it
  tip.of = of;
  tip.el.textContent = of.dataset.tip;
  raise(tip.el);
  place(tip.el, of);
}
function hideTip() { if (tip.of) { tip.of = null; lower(tip.el); } }
document.addEventListener("pointerover", (ev) => { const of = ev.target.closest?.("[data-tip]"); if (of) showTip(of); else hideTip(); });
document.addEventListener("focusin", (ev) => { const of = ev.target.closest?.("[data-tip]"); if (of?.matches(":focus-visible")) showTip(of); else hideTip(); });
document.addEventListener("focusout", hideTip);
document.documentElement.addEventListener("pointerleave", hideTip);
document.addEventListener("keydown", (ev) => { if (ev.key === "Escape") hideTip(); });
window.addEventListener("scroll", hideTip, { capture: true, passive: true });

// The top bar wraps to more rows in a narrow window: what sticks or scrolls under it needs its real height.
new ResizeObserver(() => document.documentElement.style.setProperty("--topbar-h", `${document.querySelector(".topbar").offsetHeight}px`)).observe(document.querySelector(".topbar"));

// ------------------------------------------------------------------ filters

const RANGES = { "15m": 15 * 60e3, "1h": 3600e3, "6h": 6 * 3600e3, "24h": DAY, "7d": 7 * DAY, "30d": 30 * DAY };
const RANGE_LABEL = { "15m": tx("the last 15 minutes"), "1h": tx("the last hour"), "6h": tx("the last 6 hours"), "24h": tx("the last 24 hours"), "7d": tx("the last 7 days"), "30d": tx("the last 30 days"), all: tx("all time") };

function parseSince(text) {
  const m = /^(\d+(?:\.\d+)?)([smhd])$/.exec(text.trim());
  if (m) return Date.now() - Number(m[1]) * { s: 1e3, m: 60e3, h: 3600e3, d: DAY }[m[2]];
  const t = toMs(text.trim());
  return Number.isNaN(t) ? null : t;
}

/** The time window as API params plus its bounds in ms (from may be null = since the beginning). */
function timeScope() {
  if (state.zoom) return { params: { since: new Date(state.zoom.from).toISOString(), until: new Date(state.zoom.to).toISOString() }, from: state.zoom.from, to: state.zoom.to };
  if (state.range === "all") return { params: {}, from: state.span?.min ?? null, to: null };
  if (state.range === "custom") {
    const text = $("since-custom").value.trim();
    return { params: { since: text }, from: text ? parseSince(text) : null, to: null };
  }
  return { params: { since: state.range }, from: Date.now() - RANGES[state.range], to: null };
}

function rangeText() {
  if (state.zoom) return `${fmtShort(state.zoom.from)} – ${fmtShort(state.zoom.to)}`;
  if (state.range === "custom") return tx("since {when}", { when: $("since-custom").value.trim() || tx("the beginning") });
  return RANGE_LABEL[state.range];
}

const quote = (s) => `'${String(s).replace(/'/g, "''")}'`;
/** A group key as shown: the server names a missing value "(none)" or "(missing)"; anything else is log data, shown as it is. */
function groupLabel(key) {
  return key === "(none)" || key === "(missing)" ? tx("(none)") : key;
}

const fieldName = (k) => (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k) ? k : "`" + k.replace(/`/g, "") + "`");
function literal(v) {
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  if (v === null) return "null";
  return quote(typeof v === "string" ? v : JSON.stringify(v));
}

// A filter expression has an operator or an upper-case keyword; anything else is searched as plain text.
function looksLikeFilter(text) {
  return /[=<>~]/.test(text) || /\b(AND|OR|NOT|CONTAINS|STARTSWITH|EXISTS|IN\s*\(|IS\s+(NOT\s+)?NULL|TRUE)\b/.test(text);
}
function textFilter(text) {
  const words = [];
  for (const m of text.matchAll(/"([^"]+)"|(\S+)/g)) words.push(m[1] ?? m[2]);
  return words.map((w) => `text CONTAINS ${quote(w)}`).join(" AND ");
}

function buildWhere({ withLevel = true } = {}) {
  const parts = [];
  const text = $("where").value.trim();
  const typed = text && looksLikeFilter(text);
  if (text) parts.push(typed ? text : textFilter(text));
  if (withLevel && state.level) parts.push(`level >= ${state.level}`);
  for (const c of state.chips) parts.push(c.expr);
  // The typed filter is parenthesized only when combined, so error positions match what the user typed.
  if (typed && parts.length > 1) parts[0] = `(${text})`;
  return parts.join(" AND ");
}
const hasFilters = () => Boolean($("where").value.trim() || state.level || state.chips.length);

function addChip(expr) {
  if (!state.chips.some((c) => c.expr === expr)) state.chips.push({ expr });
  renderChips();
}
function renderChips() {
  const box = $("chips");
  box.replaceChildren();
  if (state.zoom) {
    box.append(h("span", { class: "chip", title: tx("Time window picked on the chart") }, tx("time {range}", { range: rangeText() }),
      h("button", { type: "button", "aria-label": tx("Remove time window"), onclick: () => { state.zoom = null; renderChips(); runSearch(); } }, "×")));
  }
  for (const c of state.chips) {
    const [field, value] = chipLabel(c.expr);
    box.append(h("span", { class: "chip", title: c.expr }, field ? h("span", { class: "chip-k", text: field }) : null, h("span", { class: value === c.expr ? "chip-x" : "chip-v", text: value }),
      h("button", { type: "button", "aria-label": tx("Remove filter {expr}", { expr: c.expr }), onclick: () => { state.chips = state.chips.filter((x) => x !== c); renderChips(); refreshView(); } }, "×")));
  }
}
/** A filter in words: "service = 'gateway'" → ["Service", "gateway"]; anything else is shown as written. */
const FIELD_LABEL = { service: tx("Service"), event: tx("Event"), level: tx("Level"), "exception.type": tx("Exception"), trace_id: tx("Trace"), message: tx("Message"), text: tx("Text") };
function chipLabel(expr) {
  if (/^EXISTS\(trace_id\)$/i.test(expr)) return ["", tx("Has a trace")];
  if (/^EXISTS\(exception\.type\)$/i.test(expr)) return ["", tx("Has an exception")];
  let m = /^([A-Za-z_][\w.]*|`[^`]+`) = '((?:[^']|'')*)'$/.exec(expr);
  if (m) { const f = m[1].replace(/`/g, ""); return [FIELD_LABEL[f] || f, m[2].replace(/''/g, "'")]; }
  m = /^([A-Za-z_][\w.]*|`[^`]+`) IS NULL$/.exec(expr);
  if (m) { const f = m[1].replace(/`/g, ""); return [FIELD_LABEL[f] || f, tx("(none)")]; }
  m = /^level (=|>=) (\w+)$/.exec(expr);
  if (m) return [tx("Level"), m[1] === "=" ? m[2] : tx("{level} and above", { level: m[2] })];
  return ["", expr];
}

function clearFilters() {
  $("where").value = "";
  state.chips = [];
  state.zoom = null;
  setLevel("");
  renderChips();
  syncClear();
}
function setLevel(level) {
  state.level = level;
  for (const b of $("levels").children) b.classList.toggle("active", b.dataset.level === level);
}
function setRange(range) {
  state.range = range;
  state.zoom = null;
  $("range").value = range;
  $("since-custom").hidden = range !== "custom";
  renderChips();
  savePrefs();
}
function syncClear() { $("clear-where").hidden = !$("where").value; }

// ------------------------------------------------------------------ connection and sources

function setStatus(text, kind) {
  $("status-text").textContent = text;
  $("status").className = "conn" + (kind ? " " + kind : "");
}

function showConnect(message, cancellable = false) {
  stopLive();
  $("connect").hidden = false;
  $("app").hidden = true;
  $("tabs").hidden = true;
  $("source-btn").hidden = true;
  closePalette();
  $("change-token").hidden = true;
  $("cancel-token").hidden = !cancellable;
  $("connect-error").textContent = message || "";
  closeDetail();
  $("token").focus();
}

function showApp() {
  $("connect").hidden = true;
  $("app").hidden = false;
  $("tabs").hidden = false;
  $("change-token").hidden = false;
  $("source-btn").hidden = state.sources.length === 0;
}

/** Every source with where it comes from (/v1/sources); a server or an older service only lists names. */
async function loadSources(refresh = false) {
  try {
    const res = await api("/v1/sources", refresh ? { refresh: 1, ns: "" } : { ns: "" });
    state.sources = Array.isArray(res.sources) ? res.sources : [];
    state.roots = Array.isArray(res.roots) ? res.roots : [];
    state.fallback = false;
  } catch (err) {
    if (err.status !== 404) throw err;
    const { namespaces } = await api("/v1/namespaces", { ns: "" });
    state.sources = namespaces.map((n) => ({ name: n, kind: "store", status: "ok", origin: "" }));
    state.roots = [];
    state.fallback = true;
  }
  state.namespaces = state.sources.filter(hasData).map((s) => s.name);
  buildTree();
  if (state.fallback) fillFromCatalog(state.sources);
}

/** A server lists only names: each namespace's events, size and dates come from its catalog, a few at a time.
 *  Until they arrive the explorer leaves those cells empty rather than showing 0. */
async function fillFromCatalog(sources) {
  const queue = [...sources];
  const one = async () => {
    for (let s = queue.shift(); s; s = queue.shift()) {
      try {
        const res = await api("/v1/catalog", { ns: s.name });
        let records = 0; let size = 0; let min = Infinity; let max = -Infinity;
        for (const g of res.segments || []) {
          records += g.records || 0; size += g.bytes || 0;
          if (g.min_time) min = Math.min(min, toMs(g.min_time));
          if (g.max_time) max = Math.max(max, toMs(g.max_time));
        }
        Object.assign(s, { records, bytes: size, first_time: Number.isFinite(min) ? new Date(min).toISOString() : null, last_time: Number.isFinite(max) ? new Date(max).toISOString() : null });
      } catch { /* no access or gone: keep the cells empty */ }
    }
  };
  await Promise.all(Array.from({ length: Math.min(4, queue.length) }, one));
  if (state.sources === sources && state.view === "sources") renderExplorerParts();
}

async function connect() {
  try {
    await loadSources();
    const n = state.namespaces;
    if (!n.includes(state.ns)) state.ns = n.length === 1 ? n[0] : "";
    sessionStorage.setItem("ll-ns", state.ns);
    if (state.ns) touchRecent(state.ns);
    state.manage = await api("/v1/status", { ns: "" }).then((s) => s.access?.manage === true, () => false);
    $("tab-access").hidden = !state.manage;
    if (state.view === "access" && !state.manage) state.view = "sources";
    connectedStatus();
    showApp();
    renderSourceButton();
    // Administration (admin.js) appears only for an administrator of a server.
    if (typeof adminProbe === "function") await adminProbe();
    if (state.view === "admin" && $("tabs").querySelector('[data-view="admin"]').hidden) state.view = "sources";
    // Search, Overview and Storage show one source: with none chosen in this tab, start in the explorer instead.
    if (!state.ns && SOURCE_VIEWS.includes(state.view)) state.view = "sources";
    syncTabs();
    if (state.view === "sources") await renderExplorer();
    remember(true);
    if (state.view === "access") renderAccess();
    else if (state.view === "admin") { renderAdmin(); if (state.ns) loadSpan(); } // Administration needs no source
    else if (state.view !== "sources") await sourceChanged(restored);
    restored = false; // only the first page comes from the history
    startLive();
  } catch (err) {
    setStatus(tx("Not connected"), "bad");
    showConnect(err.status === 401 || err.status === 403 ? tx("That key or token was not accepted. Check it and try again.") : tx("Could not reach LatticeLog: {error}", { error: err.message }));
  }
}

let spanLoad = null;
function loadSpan() {
  const ns = state.ns;
  const token = state.token;
  if (spanLoad?.ns === ns && spanLoad.token === token) return spanLoad.promise;
  const request = { ns, token };
  spanLoad = request;
  request.promise = readSpan(ns, () => spanLoad === request && state.ns === ns && state.token === token).finally(() => {
    if (spanLoad === request) spanLoad = null;
  });
  return request.promise;
}

async function readSpan(ns, isCurrent) {
  state.span = null;
  state.spanError = null;
  $("source-span").textContent = "";
  if (!ns) return true;
  try {
    const res = await api("/v1/catalog", { ns });
    if (!isCurrent()) return false;
    let min = Infinity; let max = -Infinity; let records = 0; let size = 0; let sealed = 0;
    const services = new Set();
    for (const s of res.segments) {
      if (s.sealed) sealed++;
      size += s.bytes || 0;
      records += s.records || 0;
      if (s.min_time) min = Math.min(min, toMs(s.min_time));
      if (s.max_time) max = Math.max(max, toMs(s.max_time));
      for (const v of s.services || []) services.add(v);
    }
    state.span = { min: Number.isFinite(min) ? min : null, max: Number.isFinite(max) ? max : null, records, bytes: size, segments: res.segments.length, sealed, services, raw: res };
    const sp = state.span;
    $("source-span").textContent = sp.max === null
      ? tx("{ns}: no indexed events yet (events still being written appear in searches).", { ns })
      : tx("{ns}: {count} events from {from} to {to} · newest {ago} · {size} on disk", { ns, count: num(sp.records), from: fmtShort(sp.min), to: fmtShort(sp.max), ago: ago(sp.max), size: bytes(sp.bytes) });
  } catch (err) { state.spanError = err; /* optional context for Search; Storage explains it */ }
  return isCurrent();
}

/** When the chosen preset holds nothing, widen it to the smallest one that reaches the newest event. */
function fitRange() {
  const sp = state.span;
  if (!sp || sp.max === null || !(state.range in RANGES)) return null;
  const age = Date.now() - sp.max;
  if (age <= RANGES[state.range]) return null;
  const before = state.range;
  const fit = Object.keys(RANGES).find((k) => RANGES[k] >= age) || "all";
  setRange(fit);
  return tx("Nothing in {before} (newest event {ago}), so this shows {fit}.", { before: RANGE_LABEL[before], ago: ago(sp.max), fit: RANGE_LABEL[fit] });
}

/** keep: the search came back from the browser's history, so its time range stays as it was. */
async function sourceChanged(keep = false) {
  if (!keep) state.zoom = null;
  renderChips();
  if (!state.ns) { showNoSource(); return; }
  if (!await loadSpan()) return;
  const note = keep ? null : fitRange();
  remember(true);
  await refreshView(note);
}

function showNoSource() {
  $("events").tBodies[0].replaceChildren();
  $("histogram").hidden = true;
  $("summary-count").textContent = "";
  $("summary-meta").textContent = "";
  $("notice").hidden = true;
  state.cursor = null;
  state.events = [];
  feedEnd();
  $("loading").hidden = true;
  if (state.namespaces.length) {
    showEmpty(tx("Choose a source"), txn("{n} source has logs. Pick it in the explorer, or press Ctrl+K and type its name.", "{n} sources have logs. Pick one in the explorer, or press Ctrl+K and type its name.", state.namespaces.length, { n: num(state.namespaces.length) }),
      [[tx("Browse sources"), () => switchView("sources"), true], [tx("Jump to one…"), openPalette]]);
    return;
  }
  showEmpty(tx("No logs yet"),
    tx("No source has data. On this PC, register the folder your services log into (llog roots add <folder>) or convert an old log file (llog migrate <file> --name <name>), then reload this page."), []);
}

/**
 * What Overview and Storage show instead of their content: no source chosen, the chosen one is gone (deleted, or the
 * server restarted with other data), or it could not be read. A picture, what happened, and where to go next.
 */
function viewState(err) {
  const gone = err && (err.status === 404 || /does not exist|not found/i.test(err.message || ""));
  const isAdmin = !$("tabs").querySelector('[data-view="admin"]').hidden;
  const choose = () => { state.ns = ""; sessionStorage.setItem("ll-ns", ""); renderSourceButton(); switchView("sources"); };
  let icon; let title; let text; let actions;
  if (gone) {
    icon = "dotnet";
    title = tx("{ns} is no longer here", { ns: state.ns });
    text = tx("It was deleted, or the server now holds other data. Choose another source to continue.");
    actions = [[tx("Choose another source"), choose, true]];
  } else if (err) {
    icon = "alert";
    title = tx("Could not read {ns}", { ns: state.ns });
    text = err.message;
    actions = [[tx("Try again"), () => refreshView(), true], [tx("Browse sources"), () => switchView("sources")]];
  } else if (state.namespaces.length) {
    icon = "all";
    title = tx("Choose a source");
    text = txn("{n} source has logs. Pick it in the explorer, or press Ctrl+K and type its name.", "{n} sources have logs. Pick one in the explorer, or press Ctrl+K and type its name.", state.namespaces.length, { n: num(state.namespaces.length) });
    actions = [[tx("Browse sources"), () => switchView("sources"), true]];
  } else {
    icon = "dotnet";
    title = tx("No logs yet");
    text = isAdmin ? tx("No namespace holds events yet. Create one and give a service a token to send its logs.") : tx("No source has data yet. Events appear here as soon as a service sends them.");
    actions = isAdmin && typeof ui !== "undefined" ? [[tx("Create a namespace"), () => ui.go("namespaces"), true]] : [];
  }
  return h("div", { class: "empty view-state", role: "status" }, appIcon(icon), h("h2", { text: title }), h("p", { class: "muted", text }),
    actions.length ? h("div", { class: "empty-actions" }, ...actions.map(([label, fn, primary]) => h("button", { type: "button", class: primary ? "primary" : "", onclick: fn }, label))) : null);
}

// ------------------------------------------------------------------ search

function showEmpty(title, text, actions) {
  $("empty").hidden = false;
  $("empty-title").textContent = title;
  $("empty-text").textContent = text;
  $("empty-actions").replaceChildren(...actions.map(([label, fn, primary]) => h("button", { type: "button", class: primary ? "primary" : "", onclick: fn }, label)));
}

function notice(text, kind = "") {
  $("notice").hidden = !text;
  $("notice").className = "notice " + kind;
  $("notice").textContent = text || "";
}

/**
 * A new search (more = false) or the next page of the current one (more = true). Pages load by themselves as the
 * list scrolls near its end (infinite scroll), shown meanwhile as placeholder rows at the bottom.
 */
async function runSearch(more = false, note = null, quiet = false) {
  if (!state.ns) { showNoSource(); return; }
  if (more && (state.loadingMore || !state.cursor)) return;
  const seq = more ? state.seq : ++state.seq;
  const tbody = $("events").tBodies[0];
  let pending = [];
  if (!more) {
    if (!quiet) remember();
    $("live-pill").hidden = true;
    state.searchedWhere = $("where").value;
  }
  if (!more && !quiet) {
    state.cursor = null;
    state.events = [];
    state.selected = -1;
    tbody.replaceChildren(...skeletonRows(8));
    $("empty").hidden = true;
    notice(note, "info");
    $("summary-count").textContent = "";
    $("summary-meta").textContent = "";
  } else if (more) {
    state.loadingMore = true;
    pending = skeletonRows(3);
    tbody.append(...pending);
  }
  feedEnd();
  $("loading").hidden = true;
  const where = buildWhere();
  const scope = timeScope();
  if (!more) histogram(where, scope, seq);
  try {
    const res = await api("/v1/search", { where, ...scope.params, order: $("order").value, limit: 100, cursor: more ? state.cursor : null });
    if (seq !== state.seq) return;
    if (!more) tbody.replaceChildren();
    // A live refresh keeps the old rows on screen until the new ones are here (no placeholder flash).
    if (quiet) { state.events = []; state.selected = -1; $("empty").hidden = true; }
    for (const r of pending) r.remove();
    const rows = res.events.map((e) => eventRow(e, state.events.push(e) - 1));
    tbody.append(...rows);
    const c = res.coverage;
    state.cursor = c.next_cursor || null;
    if (!state.histTotal) $("summary-count").textContent = txn("{n} event", "{n} events", state.events.length, { n: num(state.events.length) + (state.cursor ? "+" : "") });
    $("summary-meta").textContent = `${rangeText()} · ${res.stats.elapsed_ms} ms`;
    const warn = [];
    if (c.partial_results) warn.push(tx("Results may be incomplete: {reason}.", { reason: c.partial_reason }));
    if (c.storage_issues) warn.push(tx("{n} storage issue(s) while reading.", { n: c.storage_issues }));
    if (warn.length) notice(warn.join(" "));
    if (!more && state.events.length === 0) emptyResults();
    if (state.selected >= 0 && more) selectEvent(state.selected + 1);
    feedEnd();
  } catch (err) {
    if (seq !== state.seq) return;
    for (const r of pending) r.remove();
    if (more) { feedEnd(tx("Could not load more events: {error}", { error: err.message })); return; }
    tbody.replaceChildren();
    if (err.status === 401) { showConnect(tx("The token is no longer accepted.")); return; }
    const text = $("where").value.trim();
    const actions = [];
    if (text && looksLikeFilter(text)) actions.push([tx("Search “{text}” as plain text", { text: text.length > 40 ? text.slice(0, 40) + "…" : text }), () => { $("where").value = `text CONTAINS ${quote(text)}`; runSearch(); }]);
    actions.push([tx("Syntax help"), () => { $("help").hidden = false; }, true]);
    showEmpty(tx("This search could not run"), err.message, actions);
  } finally {
    if (more) state.loadingMore = false;
    // The page may still not fill the screen (or the user kept scrolling): keep going while the end is in view.
    requestAnimationFrame(checkSentinel);
  }
}

/** The line under the results: the end of the list, or why the next page did not load (with a retry). */
function feedEnd(error = null) {
  const box = $("feed-end");
  box.classList.toggle("error", Boolean(error));
  if (error) {
    box.replaceChildren(h("span", { text: error }), h("button", { type: "button", class: "small", onclick: () => { feedEnd(); runSearch(true); } }, tx("Retry")));
    return;
  }
  const n = state.events.length;
  if (state.cursor || n < 30 || state.loadingMore) { box.replaceChildren(); return; }
  box.replaceChildren(h("span", { class: "end-line", text: txn("End of results · {n} event", "End of results · {n} events", n, { n: num(n) }) }),
    h("button", { type: "button", class: "ghost small", onclick: scrollToTop }, tx("Back to top")));
}

/** Loads the next page when the end of the list is within about a screen of the viewport. */
function checkSentinel() {
  if (state.view !== "search" || !state.cursor || state.loadingMore || $("app").hidden || $("feed-end").classList.contains("error")) return;
  if ($("more-sentinel").getBoundingClientRect().top < window.innerHeight + 900) runSearch(true);
}

function scrollToTop() { window.scrollTo({ top: 0, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" }); }

/** Grey shimmering rows shaped like results, shown while a new search runs. */
function skeletonRows(n) {
  const bar = (w) => { const s = h("span"); s.style.width = w; return s; };
  return Array.from({ length: n }, (_, i) => h("tr", { class: "skel", "aria-hidden": "true" },
    h("td", {}, bar("80%")), h("td", {}, bar("70%")), h("td", {}, bar("75%")), h("td", {}, bar("85%")), h("td", {}, bar(`${45 + ((i * 37) % 50)}%`))));
}

function emptyResults() {
  const sp = state.span;
  const scope = timeScope();
  const actions = [];
  if (sp && sp.max === null && sp.records === 0) {
    showEmpty(tx("This source has no events yet"), tx("Events appear here as soon as your service writes them."), []);
    return;
  }
  if (sp && sp.max !== null && scope.from !== null && sp.max < scope.from) {
    actions.push([tx("Search all time"), () => { setRange("all"); runSearch(); }, true]);
    if (hasFilters()) actions.push([tx("Clear filters"), () => { clearFilters(); runSearch(); }]);
    showEmpty(tx("No events in {range}", { range: rangeText() }), tx("The newest event in {ns} is from {date} ({ago}).", { ns: state.ns, date: fmtFull(sp.max), ago: ago(sp.max) }), actions);
    return;
  }
  if (hasFilters()) actions.push([tx("Clear filters"), () => { clearFilters(); runSearch(); }, true]);
  if (state.range !== "all" || state.zoom) actions.push([tx("Search all time"), () => { setRange("all"); runSearch(); }, !hasFilters()]);
  showEmpty(hasFilters() ? tx("No events match") : tx("No events in {range}", { range: rangeText() }),
    hasFilters() ? tx("Try fewer filters or a wider time range.") : tx("Try a wider time range."), actions);
}

function eventText(e) {
  if (e.message) return e.message;
  if (typeof e.body === "string") return e.body;
  if (e.body !== undefined) return JSON.stringify(e.body);
  return "";
}
// Without a message (structlog-style events) the row shows the attributes instead of an empty cell.
function rowText(e) {
  if (eventText(e)) return eventText(e);
  if (e.exception?.message) return e.exception.message;
  return attributePairs(e.attributes).filter(([, v]) => v !== null && v !== undefined).map(([k, v]) => `${k}=${display(v)}`).join("  ");
}

function eventRow(e, i) {
  const t = toMs(e.time);
  const d = new Date(t);
  const lvl = baseLevel(e.severity);
  const clock = fmtClock(d);
  const time = h("td", { class: "t", title: e.time }, isToday(d) ? null : h("span", { class: "d", text: fmtDate(d) + " " }),
    h("b", { text: clock.slice(0, 8) }), h("span", { class: "ms", text: clock.slice(8) }));
  const text = rowText(e);
  const plain = eventText(e) || e.exception?.message;
  const msg = h("td", { class: plain ? "m" : "m dim", title: text.slice(0, 2000) },
    e.exception?.type ? h("span", { class: "exc" }, e.exception.type) : null, text);
  const tr = h("tr", { class: `r-${lvl}`, onclick: () => selectEvent(i) },
    time,
    // Plain-text logs often carry no level: a dash keeps the narrow column readable ("UNSPECIFIED" does not fit).
    h("td", {}, e.severity === "UNSPECIFIED"
      ? h("span", { class: "pill none", title: tx("No level in the source"), text: "—" })
      : h("span", { class: `pill ${lvl}`, text: e.severity })),
    h("td", { class: "s", title: e.service || "" }, e.service || ""),
    h("td", { class: "e", title: e.event || "" }, e.event || ""),
    msg);
  return tr;
}

// ------------------------------------------------------------------ histogram

const BUCKETS = [[1e3, "1s", tx("1 second")], [5e3, "5s", tx("5 seconds")], [10e3, "10s", tx("10 seconds")], [30e3, "30s", tx("30 seconds")],
  [60e3, "1m", tx("1 minute")], [300e3, "5m", tx("5 minutes")], [600e3, "10m", tx("10 minutes")], [900e3, "15m", tx("15 minutes")],
  [1800e3, "30m", tx("30 minutes")], [3600e3, "1h", tx("1 hour")], [3 * 3600e3, "3h", tx("3 hours")], [6 * 3600e3, "6h", tx("6 hours")],
  [12 * 3600e3, "12h", tx("12 hours")], [DAY, "1d", tx("1 day")], [7 * DAY, "7d", tx("7 days")], [30 * DAY, "30d", tx("30 days")]];

async function histogram(where, scope, seq) {
  state.histTotal = false;
  const box = $("histogram");
  const to = scope.to ?? (state.range === "all" ? state.span?.max : Date.now());
  const from = scope.from ?? state.span?.min;
  if (from === null || from === undefined || to === null || to === undefined || to <= from) { box.hidden = true; return; }
  const [width, param, label] = BUCKETS.find(([w]) => w >= (to - from) / 60) || BUCKETS[BUCKETS.length - 1];
  // Errors drawn over the events, in red: when things went wrong, not only how busy it was. Not needed when the
  // search already shows errors only. Counted in parallel; the bars appear first.
  const errorsOnly = state.level === "ERROR" || state.level === "FATAL";
  const errP = errorsOnly ? null : cachedApi("/v1/stats", { where: where ? `(${where}) AND level >= ERROR` : "level >= ERROR", ...scope.params, bucket: param });
  errP?.catch(() => { /* the overlay is optional */ });
  try {
    const res = await cachedApi("/v1/stats", { where, ...scope.params, bucket: param });
    if (seq !== state.seq) return;
    if (!String(res.group_by).startsWith("time")) { box.hidden = true; return; } // an older service without buckets
    const counts = new Map(res.groups.map((g) => [toMs(g.key), g.count]));
    const start = Math.floor(from / width) * width;
    const bars = [];
    for (let t = start; t <= to && bars.length < 400; t += width) bars.push({ t, n: counts.get(t) || 0, e: 0 });
    const max = Math.max(1, ...bars.map((b) => b.n));
    const nonzero = bars.filter((b) => b.n).map((b) => b.n).sort((a, b) => a - b);
    // One huge spike flattens everything else into a line: switch to a log scale so small periods stay visible.
    const log = nonzero.length > 1 && max / nonzero[Math.floor(nonzero.length / 2)] > 40;
    const axis = histAxis(max, log);
    const peak = bars.reduce((a, b) => (b.n > a.n ? b : a), bars[0]);
    hist.bars = bars; hist.width = width; hist.errors = errorsOnly ? null : undefined;
    // Each bar: a thin column (events) whose lower part, after a 2px gap, is the errors' share in red.
    $("hist-bars").replaceChildren(...bars.map((b, i) => {
      const col = h("span", { class: "col" }, h("span", { class: "ok" }), h("span", { class: "err" }));
      col.style.height = `${axis.pos(b.n)}%`;
      return h("div", { class: b.n ? "b" : "b zero", "data-i": i }, col);
    }));
    $("hist-grid").replaceChildren(...[...new Set([0, ...axis.ticks])].map((v) => {
      const line = h("div", { class: "gl" + (v === 0 ? " base" : "") }, v === 0 && log ? null : h("span", { text: compact(v) }));
      line.style.bottom = `${axis.pos(v)}%`;
      return line;
    }));
    // About six dates along the bottom, at the bars they name.
    const step = Math.max(1, Math.ceil(bars.length / 6));
    $("hist-xaxis").replaceChildren(...bars.map((b, i) => [b, i]).filter(([, i]) => i % step === 0).map(([b, i]) => {
      const tick = h("span", { text: fmtBucket(b.t, width) });
      tick.style.left = `${((i + 0.5) / bars.length) * 100}%`;
      return tick;
    }));
    $("hist-title").textContent = tx("Events over time · {label} per bar", { label });
    $("hist-scale").hidden = !log;
    $("hist-peak").textContent = peak.n ? tx("Busiest: {when} ({n})", { when: fmtBucket(peak.t, width), n: compact(peak.n) }) : "";
    $("hist-errors").textContent = errorsOnly ? "" : tx("Errors: counting…");
    $("hist-errors").className = "hist-errors";
    $("hist-legend").hidden = errorsOnly;
    box.hidden = false;
    state.histTotal = true;
    $("summary-count").textContent = txn("{n} matching event", "{n} matching events", res.total, { n: num(res.total) });
    if (!errP) return;
    const errs = await errP;
    if (seq !== state.seq) return;
    const ec = new Map(errs.groups.map((g) => [toMs(g.key), g.count]));
    let total = 0;
    const cells = $("hist-bars").children;
    bars.forEach((b, i) => {
      b.e = Math.min(ec.get(b.t) || 0, b.n);
      total += b.e;
      // The red part is the errors' share of the bar; flex-grow splits the column (minus the gap) by count.
      const [ok, err] = cells[i].firstChild.children;
      ok.style.flexGrow = String(b.n - b.e);
      err.style.flexGrow = String(b.e);
      cells[i].classList.toggle("has-err", b.e > 0);
      cells[i].classList.toggle("all-err", b.e > 0 && b.e === b.n);
    });
    hist.errors = total;
    $("hist-errors").textContent = total ? tx("Errors: {n}", { n: compact(total) }) : tx("No errors");
    $("hist-errors").className = "hist-errors " + (total ? "bad" : "ok");
  } catch { if (seq === state.seq) box.hidden = true; }
}

// Hover details for the histogram (one shared tooltip instead of a title per bar) and click to zoom.
const hist = { bars: [], width: 0, errors: undefined, scale: null };
/**
 * The value axis: clean ticks and a position (0–100 %) for any count. Linear: 0 up to a round 1/2/5 step above the
 * maximum. Log: powers of ten (1, 10, 100, …) up to the first one above the maximum.
 */
function histAxis(max, log) {
  if (log) {
    const top = 10 ** Math.ceil(Math.log10(max + 1));
    const pos = (n) => (n <= 0 ? 0 : (100 * Math.log10(n + 1)) / Math.log10(top + 1));
    const ticks = [];
    for (let v = 1; v <= top; v *= 10) ticks.push(v);
    // Keep the axis quiet: at most four labels.
    const keep = Math.ceil(ticks.length / 4);
    return { pos, ticks: ticks.filter((_, i) => (ticks.length - 1 - i) % keep === 0) };
  }
  const mag = 10 ** Math.floor(Math.log10(max));
  const top = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((v) => v >= max) || 10 * mag;
  return { pos: (n) => (100 * Math.max(0, n)) / top, ticks: [0, top / 2, top] };
}

// Day (and longer) bars are UTC days on the server, so they are named by their UTC date, not "May 7 19:00".
function fmtBucket(t, width) {
  if (width < DAY) return fmtShort(t);
  const d = new Date(t);
  return d.toLocaleDateString(I18N.lang, { month: "short", day: "numeric", timeZone: "UTC", year: d.getUTCFullYear() === new Date().getUTCFullYear() ? undefined : "numeric" });
}
function bucketRange(t, width) {
  if (width === DAY) return tx("{date} (UTC day)", { date: fmtBucket(t, width) });
  if (width > DAY) return `${fmtBucket(t, width)} – ${fmtBucket(t + width - 1, width)} (UTC)`;
  return `${fmtShort(t)} – ${fmtShort(t + width)}`;
}
function histTip(ev) {
  const cell = ev.target.closest(".b");
  const tip = $("hist-tip");
  if (!cell) { lower(tip); return; }
  const b = hist.bars[Number(cell.dataset.i)];
  if (!b) return;
  tip.replaceChildren(
    h("b", { text: bucketRange(b.t, hist.width) }),
    h("span", { text: txn("{n} event", "{n} events", b.n, { n: num(b.n) }) }),
    hist.errors === null ? null : h("span", { class: b.e ? "bad" : "muted", text: hist.errors === undefined ? tx("errors: counting…") : txn("{n} error", "{n} errors", b.e, { n: num(b.e) }) }),
    b.n ? h("span", { class: "muted", text: tx("Click to see only this period") }) : null);
  if (tip.hidden) raise(tip);
  place(tip, cell, { side: "top", align: "center" });
}
$("hist-bars").addEventListener("mousemove", histTip);
$("hist-bars").addEventListener("mouseleave", () => lower($("hist-tip")));
window.addEventListener("scroll", () => lower($("hist-tip")), { passive: true });
$("hist-bars").addEventListener("click", (ev) => {
  const b = hist.bars[Number(ev.target.closest(".b")?.dataset.i)];
  if (b?.n) { lower($("hist-tip")); zoomTo(b.t, b.t + hist.width); }
});
// The chart can be folded away (remembered per browser).
function setHistFolded(folded) {
  $("histogram").classList.toggle("folded", folded);
  $("hist-fold").textContent = folded ? tx("Show chart") : tx("Hide");
  $("hist-fold").setAttribute("aria-expanded", String(!folded));
  try { localStorage.setItem("ll-hist-folded", folded ? "1" : ""); } catch { /* private mode: not remembered */ }
}
$("hist-fold").addEventListener("click", () => setHistFolded(!$("histogram").classList.contains("folded")));
setHistFolded((() => { try { return localStorage.getItem("ll-hist-folded") === "1"; } catch { return false; } })());

function zoomTo(from, to) {
  state.zoom = { from, to };
  renderChips();
  runSearch();
}

// ------------------------------------------------------------------ detail drawer

function selectEvent(i) {
  if (i < 0) return;
  if (i >= state.events.length) {
    if (state.cursor) { state.selected = i - 1; runSearch(true); }
    return;
  }
  const rows = $("events").tBodies[0].rows;
  rows[state.selected]?.classList.remove("selected");
  state.selected = i;
  rows[i]?.classList.add("selected");
  rows[i]?.scrollIntoView({ block: "nearest" });
  showEvent(state.events[i]);
}

function closeDetail() {
  $("detail").hidden = true;
  $("events").tBodies[0].rows[state.selected]?.classList.remove("selected");
  state.selected = -1;
}

function display(v) { return typeof v === "string" ? v : JSON.stringify(v); }

function kvRow(key, value, filterExpr) {
  const dd = h("dd", {}, h("span", { text: display(value) }));
  if (filterExpr) dd.append(h("button", { type: "button", class: "ghost", title: tx("Add filter {expr}", { expr: filterExpr }), onclick: () => { addChip(filterExpr); toast(tx("Filter added")); runSearch(); } }, tx("+ filter")));
  return [h("dt", { text: key }), dd];
}

function attributePairs(attrs) {
  if (!attrs) return [];
  if (Array.isArray(attrs)) {
    return attrs.map((a, i) => (Array.isArray(a) ? [String(a[0]), a[1]] : a && typeof a === "object" && "key" in a ? [String(a.key), a.value] : [String(i), a]));
  }
  return Object.entries(attrs);
}

function showEvent(e) {
  const lvl = baseLevel(e.severity);
  const t = toMs(e.time);
  $("detail").hidden = false;
  $("detail-level").className = `pill ${lvl}`;
  $("detail-level").textContent = e.severity;
  $("detail-title").textContent = e.event || tx("(no event name)");
  $("detail-time").textContent = `${fmtFull(t)} · ${ago(t)} · ${e.time}`;
  $("detail-message").textContent = eventText(e);

  const ex = e.exception;
  $("detail-exception").hidden = !ex;
  if (ex) {
    $("detail-exc-title").textContent = ex.type + (ex.message ? `: ${ex.message}` : "");
    const parts = [ex.stack || ""];
    const walk = (list, depth) => {
      for (const inner of list || []) {
        parts.push(`${"  ".repeat(depth)}--- inner: ${inner.type}${inner.message ? ": " + inner.message : ""}`, inner.stack || "");
        walk(inner.inner, depth + 1);
      }
    };
    walk(ex.inner, 0);
    $("detail-exc-stack").textContent = parts.filter(Boolean).join("\n");
  }

  const actions = [];
  if (e.trace_id) actions.push(h("button", { type: "button", class: "primary", onclick: () => showTrace(e.trace_id) }, tx("Show whole trace")));
  if (e.service) actions.push(h("button", { type: "button", onclick: () => { addChip(`service = ${quote(e.service)}`); runSearch(); } }, tx("Only this service")));
  if (e.event) actions.push(h("button", { type: "button", onclick: () => { addChip(`event = ${quote(e.event)}`); runSearch(); } }, tx("Only this event")));
  actions.push(h("button", { type: "button", title: tx("Everything from every service 5 minutes before and after"), onclick: () => around(t) }, tx("What happened around it")));
  $("detail-actions").replaceChildren(...actions);

  const fields = [];
  const f = (key, value, expr) => { if (value !== undefined && value !== null && value !== "") fields.push(...kvRow(key, value, expr)); };
  f("service", e.service, e.service ? `service = ${quote(e.service)}` : null);
  f("event", e.event, e.event ? `event = ${quote(e.event)}` : null);
  f("event_id", e.event_id, e.event_id !== undefined ? `event_id = ${e.event_id}` : null);
  for (const k of ["trace_id", "span_id", "operation_id", "parent_operation_id", "correlation_id"]) f(k, e[k], e[k] ? `${k} = ${quote(e[k])}` : null);
  f("observed_time", e.observed_time);
  f("ref", e.ref);
  f("flags", e.flags);
  $("detail-fields").replaceChildren(...fields);

  // Null attributes say nothing (a field the logger always sends, left empty); Raw JSON still has them.
  const attrs = attributePairs(e.attributes)
    .filter(([, v]) => v !== null && v !== undefined)
    .flatMap(([k, v]) => kvRow(k, v, `${fieldName(k)} = ${literal(v)}`));
  $("attr-heading").hidden = attrs.length === 0;
  $("detail-attrs").replaceChildren(...attrs);
  $("detail-json").textContent = JSON.stringify(e, null, 2);
}

function showTrace(traceId) {
  clearFilters();
  addChip(`trace_id = ${quote(traceId)}`);
  setRange("all");
  $("order").value = "asc";
  closeDetail();
  runSearch(false, tx("Showing every event of this trace, oldest first."));
}

function around(t) {
  clearFilters();
  state.zoom = { from: t - 5 * 60e3, to: t + 5 * 60e3 };
  renderChips();
  closeDetail();
  runSearch();
}

// ------------------------------------------------------------------ overview

function statCard(label, value, sub, cls, onclick) {
  return h("div", { class: `card stat ${cls || ""} ${onclick ? "click" : ""}`, onclick },
    h("div", { class: "label", text: label }), h("div", { class: "value", text: value }), sub ? h("div", { class: "sub", text: sub }) : null);
}

/** quiet: a live update, which keeps the current bars until the new counts arrive. */
async function stats(quiet = false) {
  const box = $("bars");
  const cards = $("stat-cards");
  for (const b of $("groupby").children) b.classList.toggle("active", b.dataset.by === state.statsBy);
  if (!state.ns) { box.replaceChildren(viewState()); cards.replaceChildren(); return; }
  // The level buttons refine Search; the overview always counts every level so its cards add up.
  const where = buildWhere({ withLevel: false });
  const scope = timeScope();
  $("stats-range").textContent = where ? tx("{range} · filter: {where}", { range: rangeText(), where }) : rangeText();
  if (!quiet) box.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spinner" }), tx("Counting…")));
  const seq = ++state.seq;
  const by = state.statsBy;
  // Three counts in parallel, each drawn as soon as it arrives: level and event counts usually come from the
  // segment indexes in a few ms, the per-service count may have to read every event.
  const byLevelP = cachedApi("/v1/stats", { by: "level", where, ...scope.params });
  const byServiceP = cachedApi("/v1/stats", { by: "service", where, ...scope.params, top: 1000 });
  const mainP = by === "level" ? byLevelP : by === "service" ? byServiceP : cachedApi("/v1/stats", { by, where, ...scope.params });
  byServiceP.catch(() => { /* reported below with the others */ });
  mainP.catch(() => { /* reported below */ });
  try {
    const byLevel = await byLevelP;
    if (seq !== state.seq) return;
    const lv = {};
    for (const g of byLevel.groups) lv[baseLevel(g.key)] = (lv[baseLevel(g.key)] || 0) + g.count;
    const errors = (lv.ERROR || 0) + (lv.FATAL || 0);
    const goSearch = (fn) => () => { fn(); switchView("search"); };
    const servicesCard = statCard(tx("Services"), "…", tx("counting"));
    cards.replaceChildren(
      statCard(tx("Events"), num(byLevel.total), rangeText()),
      statCard(tx("Errors"), num(errors), byLevel.total ? tx("{pct}% of events", { pct: ((100 * errors) / byLevel.total).toFixed(1) }) : "", errors ? "error" : "", errors ? goSearch(() => setLevel("ERROR")) : null),
      statCard(tx("Warnings"), num(lv.WARN || 0), "", lv.WARN ? "warn" : "", lv.WARN ? goSearch(() => setLevel("WARN")) : null),
      servicesCard);
    const main = await mainP;
    if (seq !== state.seq) return;
    statBars(box, main, by);
    const byService = await byServiceP;
    if (seq !== state.seq) return;
    servicesCard.replaceWith(statCard(tx("Services"), num(byService.groups.length), byService.groups.slice(0, 3).map((g) => groupLabel(g.key)).join(", ")));
  } catch (err) {
    if (seq !== state.seq) return;
    cards.replaceChildren();
    box.replaceChildren(viewState(err));
  }
}

function statBars(box, res, by) {
  const groups = by === "service" ? res.groups.slice(0, 50) : res.groups;
  if (!groups.length) { box.replaceChildren(h("div", { class: "none", text: tx("No events in {range}.", { range: rangeText() }) })); return; }
  const max = Math.max(1, ...groups.map((g) => g.count));
  box.replaceChildren(...groups.map((g) => {
    const fill = h("span", { class: `fill ${by === "level" ? baseLevel(g.key) : ""}` });
    fill.style.width = `${(100 * g.count) / max}%`;
    return h("div", { class: "row", title: tx("Show these events"), onclick: () => drill(g.key) },
      h("span", { class: "key", title: groupLabel(g.key), text: groupLabel(g.key) }),
      h("span", { class: "track" }, fill),
      h("span", { class: "n", text: num(g.count) }),
      h("span", { class: "pct", text: res.total ? `${((100 * g.count) / res.total).toFixed(1)}%` : "" }));
  }));
}

function drill(key) {
  const by = state.statsBy;
  if (by === "level") addChip(`level = ${key}`);
  else if (key === "(none)" || key === "(missing)") addChip(`${by === "event" || by === "service" ? by : fieldName(by)} IS NULL`);
  else addChip(`${by === "event" || by === "service" ? by : fieldName(by)} = ${quote(key)}`);
  switchView("search");
}

// ------------------------------------------------------------------ storage

async function catalog() {
  if (!await loadSpan()) return;
  const tbody = $("segments").tBodies[0];
  const cards = $("catalog-cards");
  tbody.replaceChildren();
  cards.replaceChildren();
  $("catalog-problems").textContent = "";
  const sp = state.span;
  const wrap = $("segments").closest(".table-wrap");
  wrap.hidden = !sp;
  $("catalog-state").hidden = !!sp;
  if (!sp) { $("catalog-state").replaceChildren(viewState(state.ns ? state.spanError || new Error(tx("Could not read the catalog.")) : null)); return; }
  cards.append(
    statCard(tx("Events stored"), num(sp.records), `${state.ns}`),
    statCard(tx("Size on disk"), bytes(sp.bytes), sp.records ? tx("{n} bytes per event", { n: Math.max(1, Math.round(sp.bytes / sp.records)) }) : ""),
    statCard(tx("Segments"), num(sp.segments), tx("{sealed} sealed · {open} being written", { sealed: sp.sealed, open: sp.segments - sp.sealed })),
    statCard(tx("Time span"), sp.max === null ? "–" : duration(sp.max - sp.min),sp.max === null ? "" : `${fmtShort(sp.min)} → ${fmtShort(sp.max)}`));
  for (const s of [...sp.raw.segments].reverse()) {
    tbody.append(h("tr", {},
      h("td", { class: "mono", text: s.id }),
      h("td", {}, h("span", { class: s.sealed ? "badge" : "badge live", text: s.sealed ? tx("sealed") : tx("being written") })),
      h("td", { class: "num", text: s.records === undefined ? "" : num(s.records) }),
      h("td", { title: s.min_time || "", text: s.min_time ? fmtFull(toMs(s.min_time)) : "" }),
      h("td", { title: s.max_time || "", text: s.max_time ? fmtFull(toMs(s.max_time)) : "" }),
      h("td", { class: "num", text: bytes(s.bytes) })));
  }
  const problems = sp.raw.manifest_problems || [];
  if (problems.length) $("catalog-problems").textContent = tx("Manifest problems: {list}", { list: problems.join("; ") });
}

// ------------------------------------------------------------------ source explorer

const SVG_NS = "http://www.w3.org/2000/svg";
const APP_ICONS = {
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  drive: "M3 13h18v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1zM5 13l2.5-7h9L19 13M7 16h.01M10 16h.01",
  project: "M5 3h9l5 5v13H5zM14 3v5h5M8 13h8M8 17h5",
  all: "M4 6h.01M8 6h12M4 12h.01M8 12h12M4 18h.01M8 18h12",
  star: "M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z",
  clock: "M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z",
  python: "M4 5h16v14H4zM8 10l2.5 2L8 14M13 14h3",
  dotnet: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9",
  migrated: "M14 3H6a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V8zM14 3v5h5M9 15h6M13 12l3 3-3 3",
  chevron: "M9 6l6 6-6 6",
  copy: "M9 9h10v10H9zM5 15V5h10",
  open: "M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4",
  moon: "M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z",
  system: "M3 5h18v11H3zM8 20h8M12 16v4",
  alert: "M12 9v4M12 17h.01M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z",
};

// ------------------------------------------------------------------ theme (system, light or dark; remembered per browser)

const THEMES = { system: ["system", tx("follows the system")], light: ["sun", tx("light")], dark: ["moon", tx("dark")] };
function applyTheme(theme) {
  const t = theme in THEMES ? theme : "system";
  if (t === "system") delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = t;
  const label = tx("Theme: {name} (click to change)", { name: THEMES[t][1] });
  $("theme-btn").replaceChildren(appIcon(THEMES[t][0]));
  $("theme-btn").title = label;
  $("theme-btn").setAttribute("aria-label", label);
  return t;
}
let theme = applyTheme((() => { try { return localStorage.getItem("ll-theme") || "system"; } catch { return "system"; } })()); // blocked storage: follow the system
$("theme-btn").addEventListener("click", () => {
  const order = ["system", "light", "dark"];
  theme = applyTheme(order[(order.indexOf(theme) + 1) % order.length]);
  try { localStorage.setItem("ll-theme", theme); } catch { /* private mode: not remembered */ }
  toast(tx("Theme: {name}", { name: THEMES[theme][1] }));
});
function appIcon(name, cls = "") {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", ("ic " + cls).trim());
  const p = document.createElementNS(SVG_NS, "path");
  p.setAttribute("d", APP_ICONS[name] || APP_ICONS.folder);
  svg.append(p);
  return svg;
}

const KINDS = {
  "python-local": { icon: "python", label: tx("Service (Python)") },
  "rust-local": { icon: "python", label: tx("Service (Rust)") },
  "typescript-local": { icon: "python", label: tx("Service (Node.js)") },
  "dotnet-store": { icon: "dotnet", label: tx("Service (.NET)") },
  migrated: { icon: "migrated", label: tx("Migrated log") },
  store: { icon: "dotnet", label: tx("Source") },
};
const kindOf = (s) => KINDS[s.kind] || KINDS.store;
const kindLabel = (s) => (s.kind === "migrated" && s.follow ? tx("Migrated log (following)") : kindOf(s).label);
const hasData = (s) => s.status === "ok";
const lastMs = (s) => { const d = ex.derived.get(s.name); return d && d.time === s.last_time ? d.last : (s.last_time ? toMs(s.last_time) : null); };
const COMPACT = (() => { try { return new Intl.NumberFormat(I18N.lang, { notation: "compact", maximumFractionDigits: 1 }); } catch { return null; } })(); // older engines: plain numbers
const compact = (n) => (COMPACT ? COMPACT.format(n || 0) : num(n));
const byName = (name) => state.sources.find((s) => s.name === name);

/** live: new events in the last 15 minutes; idle: older; none: nothing indexed yet; bad: the service failed to index it. */
function activity(s) {
  if (s.last_error) return ["bad", tx("Indexing failed: {error}", { error: s.last_error })];
  if (!hasData(s)) return ["none", s.status && s.status !== "ok" ? cap(s.status) : tx("No events yet")];
  const newest = Math.max(lastMs(s) || 0, s.last_new_records ? toMs(s.last_new_records) : 0);
  if (newest && Date.now() - newest < 15 * 60e3) return ["live", tx("Active: new events in the last 15 minutes")];
  return ["idle", newest ? tx("Idle: newest event {ago}", { ago: ago(newest) }) : tx("Idle")];
}
const cap = (t) => String(t).charAt(0).toUpperCase() + String(t).slice(1);

// Pinned and recently opened sources are per-browser conveniences: localStorage, best effort.
function loadLib() {
  try {
    const v = JSON.parse(localStorage.getItem("ll-sources") || "{}");
    return { pins: Array.isArray(v.pins) ? v.pins.filter((x) => typeof x === "string") : [], recent: Array.isArray(v.recent) ? v.recent.filter((x) => typeof x === "string") : [] };
  } catch { return { pins: [], recent: [] }; } // unreadable or blocked storage: start empty
}
const lib = loadLib();
function saveLib() { try { localStorage.setItem("ll-sources", JSON.stringify(lib)); } catch { /* private mode: not remembered */ } }
function touchRecent(name) { lib.recent = [name, ...lib.recent.filter((x) => x !== name)].slice(0, 12); saveLib(); }
function togglePin(name) {
  lib.pins = lib.pins.includes(name) ? lib.pins.filter((x) => x !== name) : [...lib.pins, name];
  saveLib();
  renderExplorerParts();
}

// Paths come from Windows or POSIX hosts; compare case-insensitively (as the catalog does on Windows).
const pathParts = (p) => String(p || "").split(/[\\/]+/).filter(Boolean);
const trimSep = (p) => String(p || "").replace(/[\\/]+$/, "");
function dirOf(p) { const s = trimSep(p); const i = Math.max(s.lastIndexOf("\\"), s.lastIndexOf("/")); return i > 0 ? s.slice(0, i) : s; }
function leafOf(p) { const parts = pathParts(p); return parts.length ? parts[parts.length - 1] : String(p || ""); }
function isUnder(path, base) {
  const a = trimSep(path).toLowerCase(); const b = trimSep(base).toLowerCase();
  return a === b || a.startsWith(b + "\\") || a.startsWith(b + "/");
}
const relParts = (path, base) => pathParts(trimSep(path).slice(trimSep(base).length));

const ex = { nodes: new Map(), locOf: new Map(), derived: new Map(), listKey: "", node: firstPlace?.view === "sources" ? firstPlace.arg || "all" : loadSession("ll-folder") || null, sel: null, filter: "", sort: { key: "name", dir: 1 }, open: new Set(), rows: [], stats: new Map(), seq: 0 };

/**
 * The folder tree: one location per registered root (and latticelog.toml project), its subfolders down to each
 * source folder, migrated logs grouped by the folder of the original file, plus the virtual All, Pinned and Recent.
 */
function buildTree() {
  const nodes = new Map();
  const locOf = new Map();
  const make = (id, label, iconName, parent, path, title) => {
    const n = { id, label, icon: iconName, parent, path, title: title || path || label, children: new Map(), sources: [], agg: null };
    nodes.set(id, n);
    return n;
  };
  const child = (parent, name, path) => {
    const key = name.toLowerCase();
    let c = parent.children.get(key);
    if (!c) {
      const p = path || (parent.path ? trimSep(parent.path) + (String(parent.path).includes("\\") ? "\\" : "/") + name : null);
      c = make(parent.id + "/" + key, path ? leafOf(path) : name, "folder", parent, p);
      parent.children.set(key, c);
    }
    return c;
  };
  for (const v of [["all", tx("All sources"), "all"], ["pinned", tx("Pinned"), "star"], ["recent", tx("Recent"), "clock"]]) make(v[0], v[1], v[2], null, null).virtual = v[0];
  const location = (id, path, iconName, label) => nodes.get(id) || Object.assign(make(id, label || leafOf(path) || path, iconName, null, path), { top: true });
  for (const r of state.roots) location("loc:" + trimSep(r).toLowerCase(), r, "drive");
  for (const s of state.sources) {
    const origin = String(s.origin || "");
    const m = /^(root|toml-root):(.+)$/.exec(origin);
    let folder;
    if (m && isUnder(s.path, m[2])) {
      folder = location("loc:" + trimSep(m[2]).toLowerCase(), m[2], m[1] === "root" ? "drive" : "project");
      for (const part of relParts(s.path, m[2]).slice(0, -1)) folder = child(folder, part);
    } else if (origin.startsWith("toml:")) {
      const dir = dirOf(origin.slice(5));
      folder = location("proj:" + dir.toLowerCase(), dir, "project");
      if (isUnder(s.path, dir)) for (const part of relParts(s.path, dir).slice(0, -1)) folder = child(folder, part);
    } else if (s.kind === "migrated") {
      folder = location("migrated", null, "migrated", tx("Migrated logs"));
      const from = (s.migrated_from || [])[0];
      if (from) folder = child(folder, dirOf(from).toLowerCase(), dirOf(from));
    } else {
      folder = location("other", null, "folder", state.fallback ? tx("Namespaces") : tx("Other sources"));
    }
    folder.sources.push(s);
    locOf.set(s.name, folder);
  }
  nameFolders([...nodes.values()].filter((n) => n.top));
  if (nodes.has("migrated")) nameFolders([...nodes.get("migrated").children.values()]);
  ex.nodes = nodes;
  ex.locOf = locOf;
  // Per-source text used by every sort, search and row, computed once per source list instead of per call.
  ex.derived = new Map();
  for (const s of state.sources) {
    const parts = [];
    for (let n = locOf.get(s.name); n; n = n.parent) parts.unshift(folderName(n));
    const loc = parts.join(" › ");
    ex.derived.set(s.name, { loc, time: s.last_time, last: s.last_time ? toMs(s.last_time) : null, hay: [s.name, s.service, s.environment, s.path, kindLabel(s), loc, ...(s.migrated_from || [])].filter(Boolean).join(" ").toLowerCase() });
  }
  if (!ex.node || !nodes.has(ex.node)) {
    const home = state.ns && locOf.get(state.ns);
    ex.node = home ? home.id : "all";
    if (home && !ex.sel) ex.sel = { type: "source", key: state.ns };
  }
  for (let n = nodes.get(ex.node); n; n = n.parent) ex.open.add(n.id);
  for (const n of nodes.values()) if (n.top) ex.open.add(n.id);
}

// Log folders end alike (var\latticelog, logs), so the last segment of the path names nothing.
const GENERIC_DIRS = new Set(["var", "log", "logs", "latticelog", ".latticelog", "data", "tmp", "temp", "services", ".claude", "worktrees"]);
const genericDir = (part) => GENERIC_DIRS.has(part.toLowerCase()) || /^[a-z]:$/i.test(part);

/**
 * Name sibling folders after the last segment of their path that is not a generic log folder name
 * (D:\work\orders\var\latticelog → "orders"). When two still share a name, each gets a hint: its nearest parent folder
 * that the others do not have at the same place (D:\work\orders and C:\old\orders → "orders · work", "orders · old").
 */
function nameFolders(list) {
  const named = [];
  for (const n of list) {
    const parts = n.path ? pathParts(n.path) : [];
    if (!parts.length) continue;
    let i = parts.length - 1;
    while (i > 0 && genericDir(parts[i])) i--;
    if (genericDir(parts[i])) i = parts.length - 1;
    n.label = parts[i];
    n.hint = "";
    // A git worktree (…\orders\.claude\worktrees\fix-x) is known by its project.
    if (i > 1 && parts[i - 1].toLowerCase() === "worktrees") {
      for (let j = i - 2; j >= 0; j--) if (!genericDir(parts[j])) { n.hint = parts[j]; break; }
    }
    named.push({ n, parts, i });
  }
  const groups = new Map();
  for (const x of named) {
    const key = x.n.label.toLowerCase();
    groups.set(key, [...(groups.get(key) || []), x]);
  }
  for (const group of groups.values()) {
    if (group.length < 2 || new Set(group.map((x) => x.n.hint.toLowerCase())).size === group.length) continue;
    for (const x of group) {
      x.n.hint = "";
      for (let up = 1; up <= x.i; up++) {
        const part = x.parts[x.i - up];
        if (genericDir(part) && x.i - up > 0) continue;
        const shared = group.some((y) => y !== x && (y.parts[y.i - up] || "").toLowerCase() === part.toLowerCase());
        if (!shared) { x.n.hint = part; break; }
      }
      if (!x.n.hint) x.n.hint = dirOf(x.n.path);
    }
  }
}
const folderName = (n) => (n.hint ? `${n.label} · ${n.hint}` : n.label);

function aggregate(node) {
  if (node.agg) return node.agg;
  const a = { sources: 0, records: 0, bytes: 0, newest: null, live: 0 };
  const addSource = (s) => {
    a.sources++; a.records += s.records || 0; a.bytes += s.bytes || 0;
    const t = lastMs(s);
    if (t && (a.newest === null || t > a.newest)) a.newest = t;
    if (activity(s)[0] === "live") a.live++;
  };
  for (const s of virtualSources(node) || node.sources) addSource(s);
  for (const c of node.children.values()) {
    const b = aggregate(c);
    a.sources += b.sources; a.records += b.records; a.bytes += b.bytes; a.live += b.live;
    if (b.newest && (a.newest === null || b.newest > a.newest)) a.newest = b.newest;
  }
  return (node.agg = a);
}

function virtualSources(node) {
  if (node.virtual === "all") return state.sources;
  if (node.virtual === "pinned") return lib.pins.map(byName).filter(Boolean);
  if (node.virtual === "recent") return lib.recent.map(byName).filter(Boolean);
  return null;
}

/** Where a source lives, as a short path: "logs › payments". */
function locationText(s) { return ex.derived.get(s.name)?.loc ?? ""; }

function matchesFilter(s, words) {
  const hay = ex.derived.get(s.name)?.hay ?? s.name.toLowerCase();
  return words.every((w) => hay.includes(w));
}

/** What the list shows: a folder's subfolders and sources, or a flat list (virtual folders and searches). */
function currentItems() {
  const words = ex.filter.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length) return { flat: true, folders: [], sources: state.sources.filter((s) => matchesFilter(s, words)) };
  const node = ex.nodes.get(ex.node) || ex.nodes.get("all");
  const virt = virtualSources(node);
  if (virt) return { flat: true, folders: [], sources: virt, keepOrder: node.virtual !== "all" };
  return { flat: false, folders: [...node.children.values()], sources: node.sources };
}

// One collator: localeCompare() with options builds a new one on every comparison (50 ms to sort 3,000 names).
const COLL = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const SORTS = {
  name: (a, b) => COLL.compare(a.name, b.name),
  loc: (a, b) => COLL.compare(locationText(a), locationText(b)) || SORTS.name(a, b),
  type: (a, b) => COLL.compare(kindLabel(a), kindLabel(b)) || SORTS.name(a, b),
  records: (a, b) => (a.records || 0) - (b.records || 0),
  bytes: (a, b) => (a.bytes || 0) - (b.bytes || 0),
  last: (a, b) => (lastMs(a) || 0) - (lastMs(b) || 0),
};
const FOLDER_SORTS = {
  name: (a, b) => COLL.compare(folderName(a), folderName(b)),
  records: (a, b) => aggregate(a).records - aggregate(b).records,
  bytes: (a, b) => aggregate(a).bytes - aggregate(b).bytes,
  last: (a, b) => (aggregate(a).newest || 0) - (aggregate(b).newest || 0),
};

const COLUMNS = [["name", tx("Name")], ["loc", tx("Folder")], ["type", tx("Type")], ["records", tx("Events"), "num"], ["bytes", tx("Size"), "num"], ["last", tx("Newest event")]];

function renderHead(flat) {
  $("ex-list").classList.toggle("flat", flat);
  $("ex-head").replaceChildren(...COLUMNS.map(([key, label, cls]) => {
    const active = ex.sort.key === key;
    return h("th", { class: `c-${key} ${cls || ""} sortable${active ? " sorted" : ""}`, "aria-sort": active ? (ex.sort.dir > 0 ? "ascending" : "descending") : null,
      onclick: () => { ex.sort = { key, dir: active ? -ex.sort.dir : (key === "name" || key === "loc" || key === "type" ? 1 : -1) }; renderList(); } },
    label, h("span", { class: "arrow", text: active ? (ex.sort.dir > 0 ? "▲" : "▼") : "" }));
  }));
}

function renderList() {
  const items = currentItems();
  renderHead(items.flat);
  const dir = ex.sort.dir;
  const sources = items.keepOrder && ex.sort.key === "name" && ex.sort.dir === 1 ? [...items.sources] : [...items.sources].sort((a, b) => dir * (SORTS[ex.sort.key] || SORTS.name)(a, b));
  const fsort = FOLDER_SORTS[ex.sort.key] || FOLDER_SORTS.name;
  const folders = [...items.folders].sort((a, b) => (FOLDER_SORTS[ex.sort.key] ? dir : 1) * fsort(a, b));
  ex.rows = [...folders.map((f) => ({ type: "folder", key: f.id, node: f })), ...sources.map((s) => ({ type: "source", key: s.name, source: s }))];
  // Another folder or search starts at the top; a re-sort or refresh keeps the scroll position.
  const listKey = `${ex.node}|${ex.filter.trim().toLowerCase()}`;
  if (listKey !== ex.listKey) { ex.listKey = listKey; $("ex-wrap").scrollTop = 0; }
  renderRows(true);
  const empty = ex.rows.length === 0;
  $("ex-empty").hidden = !empty;
  if (empty) {
    const node = ex.nodes.get(ex.node);
    const [title, text] = ex.filter.trim()
      ? [tx("No source matches “{filter}”", { filter: ex.filter.trim() }), tx("The search looks at names, services, environments and folders.")]
      : state.sources.length === 0
        ? [tx("No sources yet"), tx("Register the folder your services log into (llog roots add <folder>) or convert an old log file (llog migrate <file> --name <name>). Then press the rescan button.")]
        : node?.virtual === "pinned" ? [tx("Nothing pinned"), tx("Select a source and press Pin to keep it here.")]
          : node?.virtual === "recent" ? [tx("Nothing opened yet"), tx("Sources you open appear here.")]
            : [tx("No sources in this folder yet"), tx("Services that log into this folder with LatticeLog appear here on the next rescan.")];
    $("ex-empty-title").textContent = title;
    $("ex-empty-text").textContent = text;
  }
  const total = ex.rows.length;
  const recs = sources.reduce((n, s) => n + (s.records || 0), 0) + folders.reduce((n, f) => n + aggregate(f).records, 0);
  const size = sources.reduce((n, s) => n + (s.bytes || 0), 0) + folders.reduce((n, f) => n + aggregate(f).bytes, 0);
  $("ex-status").textContent = total ? txn("{n} item · {events} events · {size}", "{n} items · {events} events · {size}", total, { n: num(total), events: num(recs), size: bytes(size) }) : "";
}

/**
 * Virtual list: only the rows in (and just around) the visible part of the list are in the DOM, between two spacer
 * rows that keep the scrollbar true to the full list. Thousands of sources cost the same as forty.
 */
const vlist = { h: 46, start: -1, end: -1, raf: 0 };
function renderRows(force = false) {
  const wrap = $("ex-wrap");
  const n = ex.rows.length;
  const head = $("ex-list").tHead.offsetHeight;
  const view = wrap.clientHeight || 800;
  const top = Math.max(0, wrap.scrollTop - head);
  const start = Math.max(0, Math.floor(top / vlist.h) - 8);
  const end = Math.min(n, Math.ceil((top + view) / vlist.h) + 8);
  if (!force && start === vlist.start && end === vlist.end) return;
  vlist.start = start; vlist.end = end;
  const spacer = (px) => { const td = h("td", { colspan: "6" }); td.style.height = `${px}px`; return h("tr", { class: "spacer", "aria-hidden": "true" }, td); };
  const rows = [];
  if (start > 0) rows.push(spacer(start * vlist.h));
  for (let i = start; i < end; i++) { const r = ex.rows[i]; rows.push(r.type === "folder" ? folderRow(r.node, i) : sourceRow(r.source, i)); }
  if (end < n) rows.push(spacer((n - end) * vlist.h));
  $("ex-list").tBodies[0].replaceChildren(...rows);
  markSelection();
  // The CSS sets the row height; measure it once it is laid out (zoom and fonts change it slightly).
  const first = rows.find((r) => r.dataset.i !== undefined);
  const real = first && wrap.clientHeight ? first.getBoundingClientRect().height : 0;
  if (real > 10 && Math.abs(real - vlist.h) > 0.5) { vlist.h = real; renderRows(true); }
}

/** Scrolls the list so row i is visible below the sticky header. */
function scrollToRow(i) {
  const wrap = $("ex-wrap");
  const head = $("ex-list").tHead.offsetHeight;
  const top = i * vlist.h;
  if (top < wrap.scrollTop) wrap.scrollTop = top;
  else if (top + vlist.h + head > wrap.scrollTop + wrap.clientHeight) wrap.scrollTop = top + vlist.h + head - wrap.clientHeight;
  renderRows();
}

function nameCell(iconEl, name, sub, dotKind, dotTitle) {
  return h("td", { class: "n" },
    h("div", { class: "nm" },
      h("span", { class: "dot " + (dotKind || "blank"), title: dotTitle || null }),
      iconEl,
      h("div", { class: "nt" }, h("span", { class: "name", text: name }), sub ? h("span", { class: "sub", text: sub }) : null)));
}

function folderRow(f, i) {
  const a = aggregate(f);
  return h("tr", { class: "folder", "data-i": i, onclick: () => selectRow(i), ondblclick: () => goFolder(f.id), title: f.title },
    nameCell(appIcon(f.icon, "k-folder"), folderName(f), txn("{n} source", "{n} sources", a.sources, { n: num(a.sources) }) + (a.live ? " · " + tx("{n} active", { n: a.live }) : ""), a.live ? "live" : null, a.live ? tx("{n} active source(s)", { n: a.live }) : null),
    h("td", { class: "loc" }),
    h("td", { class: "type muted", text: tx("Folder") }),
    h("td", { class: "num", text: a.records ? num(a.records) : "" }),
    h("td", { class: "num", text: a.bytes ? bytes(a.bytes) : "" }),
    h("td", { class: "last", title: a.newest ? fmtFull(a.newest) : null, text: a.newest ? ago(a.newest) : "" }));
}

function sourceRow(s, i) {
  const [act, actText] = activity(s);
  const sub = [s.service && s.service !== s.name ? s.service : null, s.environment].filter(Boolean).join(" · ");
  const t = lastMs(s);
  return h("tr", { class: "source" + (hasData(s) ? "" : " nodata") + (s.name === state.ns ? " current" : ""), "data-i": i, onclick: () => selectRow(i), ondblclick: () => hasData(s) && openSource(s.name), title: s.path || s.name },
    nameCell(appIcon(kindOf(s).icon, "k-" + (s.kind || "store")), s.name, sub || null, act, actText),
    h("td", { class: "loc", text: locationText(s) }),
    h("td", { class: "type", text: kindLabel(s) }),
    h("td", { class: "num", text: !hasData(s) ? "–" : s.records === undefined ? "" : num(s.records) }),
    h("td", { class: "num", text: s.bytes ? bytes(s.bytes) : "" }),
    h("td", { class: "last", title: t ? fmtFull(t) : null, text: t ? ago(t) : (hasData(s) ? "" : tx("no events yet")) }));
}

function selectRow(i, scroll = false) {
  const r = ex.rows[i];
  if (!r) return;
  ex.sel = { type: r.type, key: r.key };
  markSelection(scroll);
  renderPreview();
}

function selectedIndex() { return ex.sel ? ex.rows.findIndex((r) => r.type === ex.sel.type && r.key === ex.sel.key) : -1; }

function markSelection(scroll = false) {
  const i = selectedIndex();
  if (scroll && i >= 0) scrollToRow(i);
  for (const tr of $("ex-list").tBodies[0].rows) {
    if (tr.dataset.i === undefined) continue;
    const on = Number(tr.dataset.i) === i;
    tr.classList.toggle("selected", on);
    tr.setAttribute("aria-selected", String(on));
  }
}

function goFolder(id) {
  if (!ex.nodes.has(id)) return;
  ex.node = id;
  ex.filter = "";
  $("ex-filter").value = "";
  $("ex-clear").hidden = true;
  for (let n = ex.nodes.get(id); n; n = n.parent) ex.open.add(n.id);
  ex.sel = null;
  renderExplorerParts();
  remember();
}

function goUp() {
  if (ex.filter) { goFolder(ex.node); return; }
  const n = ex.nodes.get(ex.node);
  if (n?.parent) { const from = n.id; goFolder(n.parent.id); ex.sel = { type: "folder", key: from }; markSelection(true); renderPreview(); }
}

function renderCrumbs() {
  const box = $("ex-crumbs");
  if (ex.filter.trim()) {
    box.replaceChildren(h("span", { class: "crumb here" }, tx("Search results for “{filter}”", { filter: ex.filter.trim() })));
    $("ex-up").disabled = false;
    return;
  }
  const chain = [];
  for (let n = ex.nodes.get(ex.node); n; n = n.parent) chain.unshift(n);
  const parts = [];
  chain.forEach((n, i) => {
    if (i) parts.push(appIcon("chevron", "sep"));
    const last = i === chain.length - 1;
    parts.push(h("button", { type: "button", class: "crumb" + (last ? " here" : ""), title: n.title, onclick: () => goFolder(n.id) }, i === 0 ? appIcon(n.icon) : null, folderName(n)));
  });
  box.replaceChildren(...parts);
  $("ex-up").disabled = !chain.length || !chain[chain.length - 1].parent;
}

function renderTree() {
  const tree = $("ex-tree");
  const item = (node, depth) => {
    const kids = [...node.children.values()].sort(FOLDER_SORTS.name);
    const open = ex.open.has(node.id);
    const a = aggregate(node);
    const row = h("div", { class: "tn" + (ex.node === node.id && !ex.filter.trim() ? " active" : ""), role: "treeitem", tabindex: "0", title: node.title, "aria-expanded": kids.length ? String(open) : null,
      onclick: () => goFolder(node.id), onkeydown: (ev) => { if (ev.key === "Enter") goFolder(node.id); else if (ev.key === "ArrowRight" && kids.length && !open) toggleOpen(node.id); else if (ev.key === "ArrowLeft" && open) toggleOpen(node.id); } },
    kids.length ? h("button", { type: "button", class: "tw" + (open ? " open" : ""), tabindex: "-1", "aria-label": open ? tx("Collapse") : tx("Expand"), onclick: (ev) => { ev.stopPropagation(); toggleOpen(node.id); } }, appIcon("chevron")) : h("span", { class: "tw" }),
    appIcon(node.icon, "k-" + node.icon), h("span", { class: "tl" }, node.label, node.hint ? h("span", { class: "th", text: node.hint }) : null), h("span", { class: "tc", text: a.sources ? num(a.sources) : "" }));
    row.style.paddingLeft = `${6 + depth * 14}px`;
    const out = [row];
    if (open) for (const k of kids) out.push(...item(k, depth + 1));
    return out;
  };
  const tops = [...ex.nodes.values()].filter((n) => n.top);
  const order = (n) => (n.id.startsWith("loc:") ? 0 : n.id.startsWith("proj:") ? 1 : n.id === "migrated" ? 2 : 3);
  tops.sort((a, b) => order(a) - order(b) || COLL.compare(folderName(a), folderName(b)));
  const section = (title, nodes) => nodes.length ? [h("div", { class: "tsec", text: title }), ...nodes.flatMap((n) => item(n, 0))] : [];
  tree.replaceChildren(
    ...section(tx("Quick access"), ["all", "pinned", "recent"].map((id) => ex.nodes.get(id))),
    ...section(tx("Folders"), tops.filter((n) => order(n) < 2)),
    ...section(tx("Other"), tops.filter((n) => order(n) >= 2)));
}

function toggleOpen(id) {
  if (ex.open.has(id)) ex.open.delete(id); else ex.open.add(id);
  renderTree();
}

function kv(rows) {
  return h("dl", { class: "kv pv-kv" }, ...rows.filter((r) => r && r[1] !== undefined && r[1] !== null && r[1] !== "").flatMap(([k, v, extra]) => [h("dt", { text: k }), h("dd", {}, h("span", { text: String(v) }), extra || null)]));
}

function copyButton(text) {
  return h("button", { type: "button", class: "ghost small", title: tx("Copy"), onclick: async () => {
    try { await navigator.clipboard.writeText(text); toast(tx("Copied")); } catch { toast(tx("Copy is not available here")); }
  } }, tx("Copy"));
}

function renderPreview() {
  const box = $("ex-preview");
  const i = selectedIndex();
  const r = i >= 0 ? ex.rows[i] : null;
  if (r?.type === "source") { sourcePreview(box, r.source); return; }
  const node = r?.type === "folder" ? r.node : ex.nodes.get(ex.node);
  if (!node) { box.replaceChildren(); return; }
  const a = ex.filter.trim() ? null : aggregate(node);
  if (!a) { box.replaceChildren(h("p", { class: "muted small pv-hint", text: tx("Select a source to see its details.") })); return; }
  box.replaceChildren(...[
    h("div", { class: "pv-head" }, h("div", { class: "pv-icon" }, appIcon(node.icon)), h("div", { class: "pv-title" }, h("h2", { text: folderName(node) }), h("span", { class: "muted small", text: node.virtual ? tx("Collection") : tx("Folder") }))),
    r?.type === "folder" ? h("div", { class: "pv-actions" }, h("button", { type: "button", class: "primary", onclick: () => goFolder(node.id) }, tx("Open folder"))) : null,
    h("div", { class: "pv-cards" },
      miniStat(tx("Sources"), num(a.sources)), miniStat(tx("Active now"), num(a.live)),
      miniStat(tx("Events"), compact(a.records)), miniStat(tx("On disk"), bytes(a.bytes))),
    kv([[tx("Newest event"), a.newest ? `${ago(a.newest)} (${fmtFull(a.newest)})` : null], [tx("Path"), node.path, node.path ? copyButton(node.path) : null]]),
    h("p", { class: "muted small pv-hint", text: tx("Double-click a source (or select it and press Enter) to search its logs.") })].filter(Boolean));
}

function miniStat(label, value) { return h("div", { class: "mini" }, h("span", { class: "mini-v", text: value }), h("span", { class: "mini-l", text: label })); }

function sourcePreview(box, s) {
  const [act, actText] = activity(s);
  // Redrawn for the same source (a live update): keep its chart until the new one is ready instead of a spinner.
  const prev = $("pv-chart");
  const chart = prev && prev.dataset.src === s.name ? [...prev.childNodes] : [h("div", { class: "loading small" }, h("span", { class: "spinner" }), tx("Reading…"))];
  const pinned = lib.pins.includes(s.name);
  const can = hasData(s);
  const first = s.first_time ? toMs(s.first_time) : null;
  const last = lastMs(s);
  box.replaceChildren(...[
    h("div", { class: "pv-head" },
      h("div", { class: "pv-icon k-" + (s.kind || "store") }, appIcon(kindOf(s).icon)),
      h("div", { class: "pv-title" }, h("h2", { text: s.name }), h("span", { class: "muted small", text: kindLabel(s) })),
      h("button", { type: "button", class: "ghost icon-btn pin" + (pinned ? " on" : ""), title: pinned ? tx("Unpin") : tx("Pin to Quick access"), "aria-pressed": String(pinned), onclick: () => togglePin(s.name) }, appIcon("star"))),
    h("p", { class: "pv-activity " + act }, h("span", { class: "dot " + act }), actText),
    h("div", { class: "pv-actions" },
      h("button", { type: "button", class: "primary", disabled: !can, onclick: () => openSource(s.name) }, tx("Open logs")),
      h("button", { type: "button", disabled: !can, onclick: () => openSource(s.name, "search", () => setLevel("ERROR")) }, tx("Errors")),
      h("button", { type: "button", disabled: !can, onclick: () => openSource(s.name, "stats") }, tx("Overview"))),
    can ? h("div", { class: "pv-chart", id: "pv-chart", "data-src": s.name }, ...chart) : null,
    kv([
      [tx("Events"), !can ? tx("none yet") : s.records === undefined ? null : num(s.records)],
      [tx("Size"), s.bytes ? bytes(s.bytes) : null],
      [tx("From"), first ? fmtFull(first) : null],
      [tx("To"), last ? `${fmtFull(last)} (${ago(last)})` : null],
      [tx("Service"), s.service && s.service !== s.name ? s.service : null],
      [tx("Environment"), s.environment],
      [tx("Processes"), ["python-local", "rust-local", "typescript-local"].includes(s.kind) ? s.processes : null],
      [tx("Retention"), s.retention],
      [tx("Indexed"), s.last_indexed ? ago(toMs(s.last_indexed)) : null],
      [tx("Last error"), s.last_error],
      [tx("Folder"), s.path, s.path ? copyButton(s.path) : null],
      [tx("Migrated from"), (s.migrated_from || []).join("\n") || null],
      [tx("Note"), s.records_note],
    ])].filter(Boolean));
  // Holding an arrow key passes many rows: count only for the row the selection stops on (cached ones draw at once).
  clearTimeout(ex.pvTimer);
  if (can) ex.pvTimer = setTimeout(() => previewStats(s), ex.stats.has(`${s.name}|${s.last_time}|${s.records}`) ? 0 : 150);
}

/** All-time level mix and events over time, for the preview. Cached per source and newest event. */
async function previewStats(s) {
  const key = `${s.name}|${s.last_time}|${s.records}`;
  const seq = ++ex.seq;
  let data = ex.stats.get(key);
  if (!data) {
    try {
      const first = s.first_time ? toMs(s.first_time) : null;
      const last = lastMs(s);
      const span = first !== null && last !== null ? Math.max(last - first, 1e3) : null;
      const bucket = span ? (BUCKETS.find(([w]) => w >= span / 48) || BUCKETS[BUCKETS.length - 1]) : null;
      const [levels, time] = await Promise.all([
        api("/v1/stats", { ns: s.name, by: "level" }),
        bucket ? api("/v1/stats", { ns: s.name, bucket: bucket[1] }).catch(() => null) : null,
      ]);
      data = { levels, time, bucket, first, last };
      ex.stats.set(key, data);
    } catch (err) {
      if (seq === ex.seq && $("pv-chart")) $("pv-chart").replaceChildren(h("p", { class: "muted small", text: tx("Could not read it: {error}", { error: err.message }) }));
      return;
    }
  }
  if (seq !== ex.seq || !$("pv-chart")) return;
  const mix = new Map();
  for (const g of data.levels.groups || []) { const k = baseLevel(g.key) || "(none)"; mix.set(k, (mix.get(k) || 0) + g.count); }
  const total = [...mix.values()].reduce((a, b) => a + b, 0) || 1;
  const order = ["FATAL", "ERROR", "WARN", "INFO", "DEBUG", "TRACE"];
  const levels = [...mix.entries()].sort((a, b) => (order.indexOf(a[0]) + 1 || 99) - (order.indexOf(b[0]) + 1 || 99));
  const parts = [];
  if (data.time && String(data.time.group_by).startsWith("time")) {
    const width = data.bucket[0];
    const counts = new Map(data.time.groups.map((g) => [toMs(g.key), g.count]));
    const start = Math.floor(data.first / width) * width;
    const bars = [];
    for (let t = start; t <= data.last && bars.length < 60; t += width) bars.push([t, counts.get(t) || 0]);
    const max = Math.max(1, ...bars.map((b) => b[1]));
    parts.push(h("div", { class: "pv-label muted small", text: tx("Events over time · {label} per bar", { label: data.bucket[2] }) }),
      h("div", { class: "spark" }, ...bars.map(([t, n]) => { const sp = h("span", { title: txn("{when}: {n} event", "{when}: {n} events", n, { when: fmtShort(t), n: num(n) }) }); sp.style.height = n ? `${Math.max(4, (100 * n) / max)}%` : "0"; return sp; })),
      h("div", { class: "hist-axis" }, h("span", { text: fmtShort(start) }), h("span", { text: fmtShort(data.last) })));
  }
  parts.push(h("div", { class: "pv-label muted small", text: tx("Levels") }),
    h("div", { class: "lvlbar" }, ...levels.map(([k, n]) => { const sp = h("span", { class: k, title: `${k}: ${num(n)}` }); sp.style.width = `${(100 * n) / total}%`; return sp; })),
    h("div", { class: "lvl-legend" }, ...levels.map(([k, n]) => h("button", { type: "button", class: "lg", title: tx("Search {level} events", { level: groupLabel(k) }), onclick: () => openSource(s.name, "search", () => setLevel(order.includes(k) ? k : "")) },
      h("span", { class: "sw " + k }), h("span", { text: groupLabel(k) }), h("b", { text: compact(n) })))));
  $("pv-chart").replaceChildren(...parts);
}

function renderExplorerParts() {
  saveSession("ll-folder", ex.node);
  for (const n of ex.nodes.values()) n.agg = null;
  renderTree();
  renderCrumbs();
  renderList();
  renderPreview();
}

/** mode: "local" redraws, "reload" fetches the source list again, "rescan" also rescans the registered folders. */
async function renderExplorer(mode = "local") {
  try {
    if (mode !== "local") {
      if (mode === "rescan") $("ex-refresh").classList.add("spinning");
      await loadSources(mode === "rescan");
      connectedStatus();
      $("source-btn").hidden = state.sources.length === 0;
    }
  } catch (err) {
    toast(tx("Could not rescan: {error}", { error: err.message }));
  } finally {
    $("ex-refresh").classList.remove("spinning");
  }
  renderExplorerParts();
}

/** Opens a source in Search (or another view); <paramref name="setup"/> runs first, for example to set a level. */
async function openSource(name, view = "search", setup = null) {
  if (!state.namespaces.includes(name)) return;
  closePalette();
  if (state.ns !== name) { state.ns = name; sessionStorage.setItem("ll-ns", name); closeDetail(); }
  touchRecent(name);
  renderSourceButton();
  // Back in the explorer, show where this source lives (the search that found it has done its job).
  ex.sel = { type: "source", key: name };
  ex.filter = "";
  $("ex-filter").value = "";
  $("ex-clear").hidden = true;
  const home = ex.locOf.get(name);
  if (home) { ex.node = home.id; for (let n = home; n; n = n.parent) ex.open.add(n.id); }
  if (setup) setup();
  state.view = view;
  syncTabs();
  remember();
  window.scrollTo(0, 0);
  await sourceChanged();
}

function renderSourceButton() {
  const s = byName(state.ns);
  $("source-btn").replaceChildren(
    appIcon(s ? kindOf(s).icon : "folder", "sb-ic"),
    h("span", { class: "sb-name", text: s ? s.name : tx("Choose a source") }),
    appIcon("chevron", "sb-chev"));
}

// ------------------------------------------------------------------ quick switcher (Ctrl+K)

const pal = { items: [], sel: 0 };

function openPalette() {
  if ($("app").hidden || !state.sources.length) return;
  $("palette").hidden = false;
  $("pal-input").value = "";
  renderPalette();
  $("pal-input").focus();
}
function closePalette() { $("palette").hidden = true; }

function renderPalette() {
  const q = $("pal-input").value.trim().toLowerCase();
  const words = q.split(/\s+/).filter(Boolean);
  let list;
  if (words.length) {
    const rank = (s) => { const n = s.name.toLowerCase(); return n === q ? 0 : n.startsWith(q) ? 1 : n.includes(q) ? 2 : 3; };
    list = state.sources.filter((s) => matchesFilter(s, words)).sort((a, b) => rank(a) - rank(b) || (hasData(b) - hasData(a)) || SORTS.name(a, b));
  } else {
    const recent = lib.recent.map(byName).filter(Boolean);
    list = [...recent, ...state.sources.filter((s) => !lib.recent.includes(s.name)).sort((a, b) => (lastMs(b) || 0) - (lastMs(a) || 0))];
  }
  pal.items = list.slice(0, 60);
  pal.sel = Math.min(pal.sel, Math.max(0, pal.items.length - 1));
  if (!words.length) pal.sel = pal.items.length > 1 && pal.items[0].name === state.ns ? 1 : 0;
  $("pal-list").replaceChildren(...(pal.items.length ? pal.items.map((s, i) => {
    const t = lastMs(s);
    return h("li", { class: "pal-item" + (hasData(s) ? "" : " dim"), role: "option", id: "pal-" + i, onclick: () => palPick(i), onmousemove: () => { if (pal.sel !== i) { pal.sel = i; markPalette(); } } },
      appIcon(kindOf(s).icon, "k-" + (s.kind || "store")),
      h("span", { class: "pal-name", text: s.name }),
      h("span", { class: "pal-loc", text: locationText(s) }),
      h("span", { class: "pal-meta", text: hasData(s) ? `${compact(s.records)} · ${t ? ago(t) : ""}` : tx("no events yet") }),
      !words.length && lib.recent.includes(s.name) ? h("span", { class: "badge", text: s.name === state.ns ? tx("current") : tx("recent") }) : null);
  }) : [h("li", { class: "pal-none muted", text: tx("No source matches.") })]));
  markPalette();
}

function markPalette() {
  [...$("pal-list").children].forEach((li, i) => {
    li.classList.toggle("sel", i === pal.sel);
    li.setAttribute("aria-selected", String(i === pal.sel));
    if (i === pal.sel) li.scrollIntoView({ block: "nearest" });
  });
  $("pal-input").setAttribute("aria-activedescendant", pal.items.length ? "pal-" + pal.sel : "");
}

function palPick(i) {
  const s = pal.items[i];
  if (!s) return;
  closePalette();
  if (!hasData(s)) { // nothing to search yet: show it in the explorer instead
    ex.filter = ""; ex.node = ex.locOf.get(s.name)?.id || "all"; ex.sel = { type: "source", key: s.name };
    switchView("sources");
    return;
  }
  openSource(s.name, state.view === "sources" ? "search" : state.view);
}

// ------------------------------------------------------------------ live updates

// The service pushes a "change" on /v1/changes (Server-Sent Events) after a background pass that found new events, a
// new source or a new error, naming the sources involved. Every open tab refreshes only what it shows from that, so
// nothing waits for a reload. Read with fetch, not EventSource, so the token stays in the Authorization header. A
// server or an older service without the route: no live updates, the rest works as before.
const LIVE_MIN_GAP = 3000; // a source written to all the time refreshes the view at most this often
const live = { ctrl: null, on: false, retry: 1000, timer: 0, version: -1, pending: null, wait: 0, busy: false, lastRun: 0 };

function connectedStatus() {
  const n = state.sources.length;
  setStatus(live.on ? txn("Live · {n} source", "Live · {n} sources", n, { n: num(n) }) : txn("Connected · {n} source", "Connected · {n} sources", n, { n: num(n) }), "ok");
  $("status").title = live.on ? tx("Updates arrive by themselves: no need to reload.") : "";
}

function stopLive() {
  clearTimeout(live.timer);
  live.ctrl?.abort();
  live.ctrl = null;
  live.on = false;
}

async function startLive() {
  stopLive();
  const ctrl = new AbortController();
  live.ctrl = ctrl;
  let status = 0;
  try {
    const resp = await fetch("/v1/changes", { headers: { Authorization: "Bearer " + state.token }, signal: ctrl.signal, cache: "no-store" });
    status = resp.status;
    if (resp.ok && resp.body) {
      const reader = resp.body.pipeThrough(new TextDecoderStream()).getReader();
      let buf = "";
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += value;
        for (let i = buf.indexOf("\n\n"); i >= 0; i = buf.indexOf("\n\n")) { liveMessage(buf.slice(0, i)); buf = buf.slice(i + 2); }
      }
    }
  } catch { /* the service stopped or restarted, or this tab aborted the stream */ }
  if (live.ctrl !== ctrl || ctrl.signal.aborted) return;
  live.on = false;
  if (status === 404) { connectedStatus(); return; } // a server or an older service: no live route
  if (status === 401 || status === 403) {
    // The service makes a new token each time it starts (after an update or a restart): this page's one is over.
    setStatus(tx("Not connected"), "bad");
    showConnect(state.token.startsWith("llk_")
      ? tx("This access key is no longer accepted (it was revoked). Ask for a new one.")
      : tx("LatticeLog restarted, so this page needs the new token. Run llog ui to open the console again."));
    return;
  }
  setStatus(tx("Reconnecting…"), "");
  live.timer = setTimeout(startLive, live.retry);
  live.retry = Math.min(live.retry * 2, 15000);
}

function liveMessage(block) {
  let event = "message";
  let data = "";
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) event = line.slice(6).trim();
    else if (line.startsWith("data:")) data += line.slice(5).trim();
  }
  let msg;
  try { msg = JSON.parse(data); } catch { return; }
  if (event === "hello") {
    // A reconnect (the service restarted, the PC woke up): changes may have been missed, so refresh everything once.
    const missed = live.version >= 0 && msg.version !== live.version;
    live.version = msg.version;
    live.on = true;
    live.retry = 1000;
    connectedStatus();
    if (missed) queueLive({ all: true });
  } else if (event === "change") {
    const gap = live.version >= 0 && msg.version > live.version + 1;
    live.version = msg.version;
    queueLive(gap ? { all: true } : { sources: msg.sources || [], list: Boolean(msg.list_changed) });
  }
}

/** Merges a change into the pending one and runs it when the tab is visible, at most every LIVE_MIN_GAP. */
function queueLive(change) {
  const p = live.pending || { all: false, list: false, sources: new Set() };
  p.all ||= Boolean(change.all);
  p.list ||= Boolean(change.list);
  for (const s of change.sources || []) p.sources.add(s);
  live.pending = p;
  scheduleLive();
}

function scheduleLive() {
  if (live.wait || live.busy || !live.pending || document.hidden) return; // a hidden tab catches up when shown
  live.wait = setTimeout(async () => {
    live.wait = 0;
    const change = live.pending;
    live.pending = null;
    live.busy = true;
    live.lastRun = Date.now();
    try { await applyLive(change); } catch { /* the next change tries again */ } finally { live.busy = false; scheduleLive(); }
  }, Math.max(0, live.lastRun + LIVE_MIN_GAP - Date.now()));
}
document.addEventListener("visibilitychange", scheduleLive);

async function applyLive(change) {
  if ($("app").hidden) return;
  await loadSources();
  connectedStatus();
  $("source-btn").hidden = state.sources.length === 0;
  renderSourceButton();
  if (state.view === "sources") { renderExplorerParts(); return; }
  if (state.view === "access") return;
  if (!state.ns || !(change.all || change.sources.has(state.ns))) return;
  dropStatsCache();
  if (state.view === "catalog") return catalog();
  if (!await loadSpan()) return;
  if (state.view === "search") return liveSearch();
  if (state.view === "stats") return stats(true);
  if (state.view === "catalog") return catalog();
}

/**
 * New events in the open source. At the top of the list, with no event open and the query as last run, the list
 * refreshes in place; otherwise (reading further down, an event open, a query being edited) a "New events" button
 * waits so nothing moves under the reader.
 */
function liveSearch() {
  const quiet = window.scrollY < 200 && state.selected < 0 && !state.loadingMore && $("where").value === state.searchedWhere;
  if (quiet) return runSearch(false, null, true);
  $("live-pill").hidden = false;
}

// ------------------------------------------------------------------ remote access

// Managed only from the machine that runs the service (the page opened with its token): other machines connect from
// an allowed address, over HTTPS, with an access key, and read only. /v1/access answers 403 to anyone else.
// Drawn with the administration's components (admin.js: ui.*), so both pages look and behave the same.
const access = { data: null, busy: false };

async function accessApi(edit) {
  const init = { headers: { Authorization: "Bearer " + state.token }, cache: "no-store" };
  if (edit) {
    init.method = "POST";
    init.headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(edit);
  }
  const resp = await fetch("/v1/access", init);
  const body = await resp.json().catch(() => ({}));
  if (!resp.ok) throw Object.assign(new Error(body.message || body.error || `HTTP ${resp.status}`), { status: resp.status });
  return body;
}

/** Sends one change and redraws; done(reply) runs after a success. Resolves either way (errors are shown as a toast). */
async function accessEdit(edit, done) {
  if (access.busy) return;
  access.busy = true;
  try {
    const reply = await accessApi(edit);
    access.data = reply.access;
    renderAccess(false);
    if (done) done(reply);
  } catch (err) {
    toast(err.message);
  } finally {
    access.busy = false;
  }
}

async function renderAccess(load = true) {
  const root = $("view-access");
  if (load || !access.data) {
    try {
      access.data = (await accessApi()).access;
    } catch (err) {
      root.replaceChildren(h("div", { class: "adm-page" },
        ui.empty({ kind: "error", title: tx("Remote access is not available here"), text: err.message })));
      return;
    }
  }
  const a = access.data;
  const l = a.listening || {};
  const on = l.remote === true;
  root.replaceChildren(h("div", { class: "adm-page" },
    accessHead(a, on),
    l.error ? ui.notice("bad", tx("The service could not listen for other machines"), l.error) : null,
    ui.tabs({ id: "access", tabs: [
      { key: "allow", label: tx("Addresses"), count: (a.allow || []).length, render: () => accessAllowTab(a) },
      { key: "keys", label: tx("Keys"), count: (a.keys || []).length, render: () => accessKeysTab(a) },
      { key: "certificate", label: tx("Certificate"), tone: a.certificate?.error ? "bad" : "", count: a.certificate?.error ? 1 : 0, render: () => accessCertificateTab(a) },
      { key: "connect", label: tx("Connect"), render: () => accessConnectTab(a) },
    ] })));
}

function accessHead(a, on) {
  const l = a.listening || {};
  return h("header", { class: "adm-page-head" },
    h("div", { class: "adm-title-row" },
      h("h1", { text: tx("Remote access") }),
      on ? ui.status("ok", tx("On")) : ui.status("off", tx("Off")),
      h("span", { class: "spacer" }),
      h("span", { class: "muted small mono", text: (l.addresses || []).join(", ") }),
      h("button", { type: "button", class: "ghost icon-btn", title: tx("Refresh"), "aria-label": tx("Refresh"), onclick: () => renderAccess(true) }, ui.icon("refresh"))),
    h("p", { class: "adm-intro", text: on
      ? tx("Other machines on the allowlist can connect, over HTTPS, with an access key. They can read logs and change nothing.")
      : tx("Only this machine can connect. Allow an address or a network below to let other machines in.") }));
}

/** A one-line form: a labelled input and its button, side by side. */
function accessAddForm(label, input, button, onsubmit) {
  return h("form", { class: "access-add", onsubmit }, ui.field(label, input), h("div", {}, button));
}

function accessAllowTab(a) {
  const input = ui.input({ id: "allow-input", placeholder: tx("192.168.1.20 or 192.168.1.0/24") });
  const add = (ev) => {
    ev.preventDefault();
    const address = input.value.trim();
    if (address) accessEdit({ kind: "allow", action: "add", address });
  };
  return h("div", { class: "access-tab" },
    h("p", { class: "muted", text: tx("Machines that may connect. Connections from any other address are closed at once.") }),
    ui.table({
      columns: [
        { key: "address", label: tx("Address or network"), cls: "mono", sort: false, render: (entry) => entry },
        { key: "actions", label: "", sort: false, num: true, render: (entry) => h("button", { type: "button", class: "ghost small",
          onclick: () => accessEdit({ kind: "allow", action: "remove", address: entry }) }, tx("Remove")) },
      ],
      rows: a.allow || [],
      empty: { title: tx("No other machine is allowed") },
    }),
    accessAddForm(tx("Address or network to allow"), input, h("button", { type: "submit", class: "primary" }, tx("Allow")), add),
    h("p", { class: "muted small", text: tx("A single address or a network in CIDR notation (IPv4 or IPv6); 0.0.0.0/0 means any IPv4 address.") }),
    (a.listening || {}).remote === true ? h("p", { class: "muted small", text: tx("Your firewall must also let other machines reach this port; on Windows it may ask once.") }) : null);
}

function accessKeysTab(a) {
  const input = ui.input({ id: "key-name", maxlength: "80", placeholder: tx("Who uses it, e.g. ana-laptop") });
  const create = (ev) => {
    ev.preventDefault();
    const name = input.value.trim();
    if (name) accessEdit({ kind: "create_key", name }, (reply) => {
      if (reply.secret) ui.secret(tx("Key '{name}' created", { name: reply.key.name }), reply.secret,
        [ui.notice("warn", tx("Copy it now"), tx("It is shown only once and LatticeLog keeps only a hash of it."))]);
    });
  };
  const revoke = (k) => ui.confirm({
    title: tx("Revoke this key?"),
    resource: k.name,
    impact: [tx("Whoever uses it loses access at once."), tx("Other keys keep working.")],
    verb: tx("Revoke"),
    run: () => accessEdit({ kind: "revoke_key", id: k.id }),
  });
  return h("div", { class: "access-tab" },
    h("p", { class: "muted", text: tx("One key per person or tool. A key can read logs from an allowed address and change nothing.") }),
    ui.table({
      columns: [
        { key: "name", label: tx("Name"), render: (k) => k.name },
        { key: "hint", label: tx("Key"), cls: "mono", sort: false, render: (k) => k.hint + "…" },
        { key: "created", label: tx("Created"), sort: (k) => k.created || "", render: (k) => ui.time(k.created) },
        { key: "last_used", label: tx("Last used"), sort: (k) => k.last_used || "", render: (k) => (k.last_used
          ? h("span", { title: tx("from {address}", { address: k.last_address }) }, ui.time(k.last_used))
          : h("span", { class: "muted", text: tx("never") })) },
        { key: "actions", label: "", sort: false, num: true, render: (k) => h("button", { type: "button", class: "ghost small", onclick: () => revoke(k) }, tx("Revoke")) },
      ],
      rows: a.keys || [],
      empty: { title: tx("No keys yet") },
    }),
    accessAddForm(tx("Name of the new key"), input, h("button", { type: "submit", class: "primary" }, tx("Create key")), create));
}

function accessCertificateTab(a) {
  const c = a.certificate || {};
  const download = async () => {
    try {
      const resp = await fetch("/v1/access/certificate", { headers: { Authorization: "Bearer " + state.token } });
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
      const url = URL.createObjectURL(await resp.blob());
      const link = h("a", { href: url, download: "latticelog-service.pem" });
      document.body.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
    } catch (err) { toast(tx("Download failed: {error}", { error: err.message })); }
  };
  const renew = () => ui.confirm({
    title: c.kind === "custom" ? tx("Switch to a self-signed certificate?") : tx("Make a new self-signed certificate?"),
    impact: [tx("Clients that pinned the current fingerprint must update it."), tx("Connections open now keep working until they close.")],
    verb: c.kind === "custom" ? tx("Switch to self-signed") : tx("Renew"),
    danger: false,
    run: () => accessEdit({ kind: "renew_certificate" }),
  });
  return h("div", { class: "access-tab" },
    c.error ? ui.notice("bad", tx("Certificate problem"), c.error) : null,
    h("div", { class: "adm-box" }, ui.kv([
      [tx("Kind"), c.kind === "custom" ? tx("Own (PFX)") : tx("Self-signed")],
      [tx("Valid until"), c.not_after ? fmtDate(new Date(toMs(c.not_after))) : "?"],
      [tx("Names"), (c.names || []).join(", ")],
      ["SHA-256", h("code", { class: "mono access-fp", text: c.fingerprint || "?" }), c.fingerprint ? ui.copy(c.fingerprint, tx("Copy the fingerprint")) : null],
    ])),
    h("div", { class: "access-actions" },
      h("button", { type: "button", onclick: download }, tx("Download")),
      h("button", { type: "button", onclick: renew }, c.kind === "custom" ? tx("Switch to self-signed") : tx("Renew"))),
    ui.fold(tx("Use your own certificate (PFX)"), accessPfxForm()));
}

function accessPfxForm() {
  const file = h("input", { type: "file", accept: ".pfx,.p12", class: "sr-only", tabindex: "-1", "aria-hidden": "true" });
  const chosen = h("span", { class: "muted", text: tx("No file chosen") });
  const pick = h("button", { type: "button", onclick: () => file.click() }, tx("Choose file…"));
  file.addEventListener("change", () => { chosen.textContent = file.files[0]?.name || tx("No file chosen"); chosen.classList.toggle("muted", !file.files[0]); });
  const password = ui.input({ type: "password", autocomplete: "off" });
  const upload = (ev) => {
    ev.preventDefault();
    const picked = file.files[0];
    if (!picked) { toast(tx("Choose a .pfx or .p12 file first.")); return; }
    const reader = new FileReader();
    reader.onload = () => {
      const bytes = new Uint8Array(reader.result);
      let binary = "";
      for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
      accessEdit({ kind: "use_pfx", pfx: btoa(binary), password: password.value }, () => toast(tx("Certificate installed.")));
    };
    reader.readAsArrayBuffer(picked);
  };
  return h("form", { class: "adm-form", onsubmit: upload },
    h("div", { class: "access-file" }, pick, chosen, file),
    ui.field(tx("PFX password"), password, { hint: tx("Used once to read the file; it is not stored.") }),
    h("div", {}, h("button", { type: "submit", class: "primary" }, tx("Use this certificate"))));
}

function accessConnectTab(a) {
  const urls = a.urls || [];
  const port = a.listening?.port;
  const first = urls[0];
  const base = first ? first.mcp.replace(/\/mcp$/, "") : `https://HOST:${port}`;
  const fp = a.certificate?.fingerprint || "<fingerprint>";
  const bridge = JSON.stringify({ mcpServers: { "latticelog-remote": { command: "latticelog", args: ["mcp", "--url", base, "--fingerprint", fp], env: { LATTICELOG_KEY: "<access key>" } } } }, null, 2);
  const http = `claude mcp add --transport http latticelog-remote ${base}/mcp --header "Authorization: Bearer <access key>"`;
  const block = (text) => h("div", { class: "access-snippet" }, h("pre", { class: "adm-pre mono", text }), ui.copy(text));
  const address = (u) => h("div", { class: "access-url" }, h("code", { class: "mono", text: u }), ui.copy(u));
  return h("div", { class: "access-tab" },
    h("p", { class: "muted", text: tx("From an allowed machine, with an access key.") }),
    h("div", { class: "adm-box" }, ui.kv(urls.length
      ? [[tx("Console"), h("div", { class: "access-urls" }, ...urls.map((u) => address(u.console)))], ["MCP", h("div", { class: "access-urls" }, ...urls.map((u) => address(u.mcp)))]]
      : [[tx("Console"), h("code", { class: "mono", text: tx("https://<this machine>:{port}/ui", { port }) })]])),
    ui.fold(tx("Any MCP client (recommended)"),
      h("p", { class: "muted small", text: tx("Install latticelog on that machine. The bridge pins this certificate, so a self-signed certificate needs no other setup.") }),
      block(bridge)),
    ui.fold(tx("Claude Code over HTTP"),
      h("p", { class: "muted small", text: a.certificate?.kind === "custom"
        ? tx("Works as is when that machine trusts the certificate's issuer.")
        : tx("With the self-signed certificate, first point NODE_EXTRA_CA_CERTS to the downloaded certificate on that machine, and connect by a name or address the certificate lists.") }),
      block(http)));
}

// ------------------------------------------------------------------ views and events

function syncTabs() {
  const view = state.view;
  saveSession("ll-view", view);
  for (const b of $("tabs").children) b.classList.toggle("active", b.dataset.view === view);
  for (const v of VIEWS) $("view-" + v).hidden = v !== view;
  // Administration names its section in the title once it is drawn.
  if (view !== "admin") document.title = `${$("tabs").querySelector(`[data-view="${view}"]`).textContent} · LatticeLog`;
  $("source-span").hidden = view === "sources" || view === "admin" || view === "access";
  $("source-btn").classList.toggle("active", view === "sources");
  if (view !== "search") { closeDetail(); $("to-top").hidden = true; }
}

function switchView(view) {
  state.view = view;
  syncTabs();
  remember();
  window.scrollTo(0, 0);
  refreshView();
}

// ------------------------------------------------------------------ the address and the browser's history

/** What Search is showing. It goes with each history entry (history.state), not in the address: filters hold log data. */
function searchSnapshot() {
  return { where: $("where").value, level: state.level, chips: state.chips.map((c) => c.expr), range: state.range,
    since: $("since-custom").value, zoom: state.zoom, order: $("order").value };
}
/** Puts back the search of a history entry; false when the entry has none (a typed or bookmarked address). */
function restoreSearch(s) {
  if (!s || typeof s !== "object" || !Array.isArray(s.chips)) return false;
  $("where").value = s.where || "";
  $("since-custom").value = s.since || "";
  $("order").value = s.order === "asc" ? "asc" : "desc";
  setLevel(s.level || "");
  state.chips = s.chips.map((expr) => ({ expr }));
  setRange(s.range === "custom" || s.range === "all" || s.range in RANGES ? s.range : "24h");
  state.zoom = s.zoom || null;
  renderChips();
  syncClear();
  return true;
}

/** The address of the page on screen; readPlace and admin.js's readAddress read it back. */
function address() {
  let page = state.view;
  let arg = "";
  if (page === "admin") { page = `admin/${adm.section}`; arg = adm.arg; }
  else if (page === "sources") arg = ex.node === "all" ? "" : ex.node;
  else if (SOURCE_VIEWS.includes(page)) arg = state.ns;
  return `#${page}${arg ? "/" + encodeURIComponent(arg) : ""}`;
}

/**
 * Records the page on screen, so a reload stays on it and Back returns to the one before. replace: the current entry
 * is corrected (the first page, a range widened by the console) instead of adding a step to go back through.
 */
function remember(replace = false) {
  const hash = address();
  const entry = { search: searchSnapshot() };
  if (location.hash === hash && JSON.stringify(history.state) === JSON.stringify(entry)) return;
  history[replace ? "replaceState" : "pushState"](entry, "", hash);
}

// Back, Forward and typed or clicked addresses (#admin/... ones too, read by admin.js).
window.addEventListener("popstate", async () => {
  if ($("app").hidden || /[#&]token=/.test(location.hash)) return; // a new token: the hashchange listener connects with it
  const to = readPlace();
  if (!to || $("tabs").querySelector(`[data-view="${to.view}"]`).hidden) { remember(true); return; }
  closePalette();
  closeDetail();
  const kept = restoreSearch(history.state?.search);
  const ns = SOURCE_VIEWS.includes(to.view) && state.namespaces.includes(to.arg) ? to.arg : state.ns;
  const moved = ns !== state.ns;
  if (moved) { state.ns = ns; sessionStorage.setItem("ll-ns", ns); touchRecent(ns); renderSourceButton(); }
  if (to.view === "admin") readAddress();
  if (to.view === "sources") { ex.node = ex.nodes.has(to.arg) ? to.arg : "all"; ex.sel = null; ex.filter = ""; $("ex-filter").value = ""; $("ex-clear").hidden = true; }
  state.view = to.view;
  syncTabs();
  remember(true); // an address that named something unknown now says what is shown
  if (!kept) window.scrollTo(0, 0);
  if (moved) await sourceChanged(kept); else await refreshView();
});

function refreshView(note) {
  if (state.view === "sources") return renderExplorer("reload");
  if (state.view === "admin") return typeof renderAdmin === "function" ? renderAdmin() : undefined;
  if (state.view === "access") return renderAccess();
  if (!state.ns) {
    if (state.view !== "search") { state.view = "search"; syncTabs(); remember(true); }
    showNoSource();
    return;
  }
  if (state.view === "stats") return stats();
  if (state.view === "catalog") return catalog();
  return runSearch(false, note);
}

// Quick searches: plain-language buttons that set the level, a filter or the time range (no syntax shown).
const QUICK = [
  [tx("Only errors"), tx("Errors and fatal errors"), () => setLevel("ERROR")],
  [tx("Errors and warnings"), tx("Anything that looks wrong"), () => setLevel("WARN")],
  [tx("With an exception"), tx("Events that carry a stack trace"), () => addChip("EXISTS(exception.type)")],
  [tx("Part of a trace"), tx("Events linked to a request trace"), () => addChip("EXISTS(trace_id)")],
  [tx("Last hour"), tx("Only the last 60 minutes"), () => setRange("1h")],
  [tx("Start over"), tx("No filters, all time"), () => { clearFilters(); setRange("all"); }],
];
function closeHelp() { $("help").hidden = true; $("help-toggle").setAttribute("aria-expanded", "false"); }
$("quick").replaceChildren(...QUICK.map(([label, hint, fn]) => h("button", { type: "button", class: "quick-btn", onclick: () => { fn(); closeHelp(); runSearch(); } },
  h("span", { class: "qb-label", text: label }), h("span", { class: "qb-hint", text: hint }))));

// For experts: what to type for common needs, each with a Try button.
const RECIPES = [
  [tx("A word anywhere"), "timeout"],
  [tx("An exact phrase"), "\"connection refused\""],
  [tx("One service"), "service = 'orders-api'"],
  [tx("Leave a service out"), "NOT service = 'health-check'"],
  [tx("Text in the message"), "message CONTAINS 'payment'"],
  [tx("Two conditions at once"), "level >= WARN AND service = 'orders-api'"],
];
$("recipes").replaceChildren(...RECIPES.map(([what, q]) => h("tr", {},
  h("td", { class: "rc-what", text: what }), h("td", {}, h("code", { text: q })),
  h("td", { class: "rc-try" }, h("button", { type: "button", class: "ghost small", onclick: () => { $("where").value = q; syncClear(); closeHelp(); runSearch(); } }, tx("Try"))))));

// ------------------------------------------------------------------ guided filters (+ Filter)

// Pick a field, then one of the values present in the current results (with counts): no query syntax needed.
const FILTER_FIELDS = [
  { label: tx("Service"), by: "service", field: "service", hint: tx("Which service wrote the event") },
  { label: tx("Event"), by: "event", field: "event", hint: tx("The event name") },
  { label: tx("Exception type"), by: "exception.type", field: "exception.type", hint: tx("Events that carry an exception") },
  { label: tx("Has a trace"), expr: "EXISTS(trace_id)", hint: tx("Events that belong to a distributed trace") },
];
const fmenu = { field: null, values: [], sel: 0, close: null };

function openFilterMenu() {
  fmenu.field = null;
  fmenu.close = openLayer($("filter-menu"), $("add-filter"), { onclose: closeFilterMenu });
  renderFilterMenu(); // once shown: it moves the focus into the menu
  $("add-filter").setAttribute("aria-expanded", "true");
}
function closeFilterMenu() {
  fmenu.close?.();
  fmenu.close = null;
  $("add-filter").setAttribute("aria-expanded", "false");
}

function renderFilterMenu() {
  const box = $("filter-menu");
  if (!fmenu.field) {
    box.replaceChildren(h("div", { class: "fm-title", text: tx("Filter by") }),
      ...FILTER_FIELDS.map((f) => h("button", { type: "button", class: "fm-field", onclick: () => pickFilterField(f) },
        h("span", { class: "fm-name", text: f.label }), h("span", { class: "fm-hint", text: f.hint }))));
    box.querySelector("button")?.focus();
    return;
  }
  const f = fmenu.field;
  const input = h("input", { class: "fm-search", placeholder: tx("Type to narrow the list…"), spellcheck: "false", "aria-label": tx("Find a value of {field}", { field: f.label }) });
  const list = h("div", { class: "fm-list", role: "listbox" }, h("div", { class: "loading small" }, h("span", { class: "spinner" }), tx("Counting…")));
  box.replaceChildren(
    h("div", { class: "fm-head" }, h("button", { type: "button", class: "ghost icon-btn small", "aria-label": tx("Back"), onclick: () => { fmenu.field = null; renderFilterMenu(); } }, "‹"),
      h("span", { class: "fm-title", text: f.label })),
    input, list);
  input.addEventListener("input", () => { fmenu.sel = 0; renderFilterValues(list, input.value); });
  input.addEventListener("keydown", (ev) => {
    const n = list.querySelectorAll(".fm-value").length;
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") { ev.preventDefault(); if (n) { fmenu.sel = (fmenu.sel + (ev.key === "ArrowDown" ? 1 : -1) + n) % n; markFilterValues(list); } }
    else if (ev.key === "Enter") { ev.preventDefault(); list.querySelectorAll(".fm-value")[fmenu.sel]?.click(); }
  });
  input.focus();
  const scope = timeScope();
  const where = buildWhere();
  cachedApi("/v1/stats", { by: f.by, where, ...scope.params, top: 200 }).then((res) => {
    if (fmenu.field !== f || $("filter-menu").hidden) return;
    fmenu.values = res.groups;
    fmenu.total = res.total;
    renderFilterValues(list, input.value);
  }).catch((err) => { if (fmenu.field === f) list.replaceChildren(h("p", { class: "muted small fm-empty", text: tx("Could not count: {error}", { error: err.message }) })); });
}

function pickFilterField(f) {
  if (f.expr) { closeFilterMenu(); addChip(f.expr); runSearch(); return; }
  fmenu.field = f; fmenu.values = []; fmenu.sel = 0;
  renderFilterMenu();
}

function renderFilterValues(list, q) {
  const f = fmenu.field;
  const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const values = fmenu.values.filter((g) => words.every((w) => String(g.key).toLowerCase().includes(w)));
  if (!values.length) {
    list.replaceChildren(h("p", { class: "muted small fm-empty", text: fmenu.values.length ? tx("Nothing matches.") : tx("No {field} in these results.", { field: f.label.toLowerCase() }) }));
    return;
  }
  const max = Math.max(1, ...values.map((g) => g.count));
  list.replaceChildren(...values.slice(0, 100).map((g) => {
    const none = g.key === "(none)" || g.key === "(missing)";
    const fill = h("span", { class: "fm-fill" });
    fill.style.width = `${(100 * g.count) / max}%`;
    return h("button", { type: "button", class: "fm-value", role: "option", onclick: () => {
      closeFilterMenu();
      addChip(none ? `${f.field} IS NULL` : `${f.field} = ${quote(g.key)}`); // the fields above are plain query names
      runSearch();
    } }, fill, h("span", { class: "fm-v" + (none ? " muted" : ""), text: groupLabel(g.key) }), h("span", { class: "fm-n", text: compact(g.count) }));
  }));
  markFilterValues(list);
}

function markFilterValues(list) {
  list.querySelectorAll(".fm-value").forEach((b, i) => { b.classList.toggle("sel", i === fmenu.sel); if (i === fmenu.sel) b.scrollIntoView({ block: "nearest" }); });
}

$("add-filter").addEventListener("click", () => { if ($("filter-menu").hidden) openFilterMenu(); else closeFilterMenu(); });

$("auth").addEventListener("submit", (ev) => {
  ev.preventDefault();
  const token = $("token").value.trim();
  if (!token) { $("connect-error").textContent = tx("Paste a token first."); return; }
  state.token = token;
  sessionStorage.setItem("ll-token", token);
  $("token").value = "";
  connect();
});
$("change-token").addEventListener("click", () => showConnect("", true));
// A new /ui#token=... opened in a tab that already shows the console (the service restarted with a new token).
window.addEventListener("hashchange", () => { const token = takeHashToken(); if (token) { state.token = token; connect(); } });
$("cancel-token").addEventListener("click", () => showApp());
$("source-btn").addEventListener("click", () => { if (state.view !== "sources") switchView("sources"); });
$("ex-up").addEventListener("click", goUp);
$("ex-refresh").addEventListener("click", () => renderExplorer("rescan"));
$("ex-wrap").addEventListener("scroll", () => {
  if (!vlist.raf) vlist.raf = requestAnimationFrame(() => { vlist.raf = 0; renderRows(); });
}, { passive: true });
window.addEventListener("resize", () => { if (state.view === "sources") renderRows(); });
$("ex-filter").addEventListener("input", () => {
  ex.filter = $("ex-filter").value;
  $("ex-clear").hidden = !ex.filter;
  ex.sel = null;
  renderTree();
  renderCrumbs();
  renderList();
  if (ex.filter.trim() && ex.rows.length) selectRow(0); else renderPreview();
});
$("ex-filter").addEventListener("keydown", (ev) => {
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp") { ev.preventDefault(); moveSelection(ev.key === "ArrowDown" ? 1 : -1); }
  else if (ev.key === "Enter") { ev.preventDefault(); activateSelection(); }
});
$("ex-clear").addEventListener("click", () => { $("ex-filter").value = ""; $("ex-filter").dispatchEvent(new Event("input")); $("ex-filter").focus(); });
$("pal-input").addEventListener("input", () => { pal.sel = 0; renderPalette(); });
$("pal-input").addEventListener("keydown", (ev) => {
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
    ev.preventDefault();
    if (pal.items.length) { pal.sel = (pal.sel + (ev.key === "ArrowDown" ? 1 : -1) + pal.items.length) % pal.items.length; markPalette(); }
  } else if (ev.key === "Enter") { ev.preventDefault(); palPick(pal.sel); }
});
$("palette").addEventListener("mousedown", (ev) => { if (ev.target === $("palette")) closePalette(); });
$("pal-browse").addEventListener("click", () => { closePalette(); switchView("sources"); setTimeout(() => $("ex-filter").focus(), 0); });

function moveSelection(delta) {
  if (!ex.rows.length) return;
  const i = selectedIndex();
  selectRow(i < 0 ? (delta > 0 ? 0 : ex.rows.length - 1) : Math.min(ex.rows.length - 1, Math.max(0, i + delta)), true);
}
function activateSelection() {
  const r = ex.rows[selectedIndex()];
  if (!r) return;
  if (r.type === "folder") goFolder(r.key);
  else if (hasData(r.source)) openSource(r.source.name);
}
// The tab already open: nothing changed, so nothing reloads (live updates keep it current).
for (const b of $("tabs").children) b.addEventListener("click", () => { if (b.dataset.view !== state.view) switchView(b.dataset.view); });
$("live-pill").addEventListener("click", () => { closeDetail(); scrollToTop(); runSearch(); });

$("query").addEventListener("submit", (ev) => { ev.preventDefault(); dropStatsCache(); state.view === "search" ? runSearch() : refreshView(); });
$("where").addEventListener("input", syncClear);
$("clear-where").addEventListener("click", () => { $("where").value = ""; syncClear(); $("where").focus(); runSearch(); });
$("range").addEventListener("change", () => {
  setRange($("range").value);
  if (state.range === "custom") { $("since-custom").focus(); return; }
  runSearch();
});
$("since-custom").addEventListener("keydown", (ev) => { if (ev.key === "Enter") { ev.preventDefault(); runSearch(); } });
$("order").addEventListener("change", () => { savePrefs(); runSearch(); });
for (const b of $("levels").children) b.addEventListener("click", () => { setLevel(b.dataset.level); runSearch(); });
$("help-toggle").addEventListener("click", () => { $("help").hidden = !$("help").hidden; $("help-toggle").setAttribute("aria-expanded", String(!$("help").hidden)); });
$("help-close").addEventListener("click", closeHelp);
// Infinite scroll: the sentinel under the results comes within reach of the viewport.
if ("IntersectionObserver" in window) {
  new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) checkSentinel(); }, { rootMargin: "0px 0px 900px 0px" }).observe($("more-sentinel"));
}
let topRaf = 0;
window.addEventListener("scroll", () => {
  if (topRaf) return;
  topRaf = requestAnimationFrame(() => {
    topRaf = 0;
    $("to-top").hidden = !(state.view === "search" && window.scrollY > 1200);
    checkSentinel(); // also covers browsers without IntersectionObserver
  });
}, { passive: true });
$("to-top").addEventListener("click", scrollToTop);

for (const b of $("groupby").children) b.addEventListener("click", () => { state.statsBy = b.dataset.by; savePrefs(); stats(); });
$("stats-refresh").addEventListener("click", () => { dropStatsCache(); stats(); });

$("close").addEventListener("click", closeDetail);
$("prev").addEventListener("click", () => selectEvent(state.selected - 1));
$("next").addEventListener("click", () => selectEvent(state.selected + 1));
$("copy-json").addEventListener("click", async (ev) => {
  ev.preventDefault();
  try { await navigator.clipboard.writeText($("detail-json").textContent); toast(tx("JSON copied")); } catch { toast(tx("Copy is not available here")); }
});

document.addEventListener("keydown", (ev) => {
  const typing = ev.target instanceof HTMLInputElement || ev.target instanceof HTMLSelectElement || ev.target instanceof HTMLTextAreaElement;
  if ((ev.ctrlKey || ev.metaKey) && !ev.altKey && (ev.key === "k" || ev.key === "K")) {
    ev.preventDefault();
    if ($("palette").hidden) openPalette(); else closePalette();
    return;
  }
  if (ev.key === "Escape" && !$("palette").hidden) { closePalette(); return; }
  if (ev.key === "Escape") {
    if (typing) { ev.target.blur(); return; }
    if (!$("detail").hidden) closeDetail();
    else if (!$("help").hidden) $("help").hidden = true;
    return;
  }
  if (typing || ev.ctrlKey || ev.metaKey || ev.altKey || $("app").hidden) return;
  if (!$("palette").hidden) return;
  if (state.view === "sources") {
    if (ev.key === "/") { ev.preventDefault(); $("ex-filter").focus(); $("ex-filter").select(); }
    else if (ev.key === "ArrowDown" || ev.key === "j") { ev.preventDefault(); moveSelection(1); }
    else if (ev.key === "ArrowUp" || ev.key === "k") { ev.preventDefault(); moveSelection(-1); }
    else if (ev.key === "Enter" && !(ev.target instanceof HTMLButtonElement) && ev.target.getAttribute("role") !== "treeitem") { ev.preventDefault(); activateSelection(); }
    else if (ev.key === "Backspace") { ev.preventDefault(); goUp(); }
    return;
  }
  if (ev.key === "/") { ev.preventDefault(); if (state.view !== "search") switchView("search"); $("where").focus(); $("where").select(); }
  else if (state.view === "search" && ev.key === "Home" && !(ev.target instanceof HTMLButtonElement)) { ev.preventDefault(); scrollToTop(); }
  else if (state.view === "search" && (ev.key === "j" || ev.key === "ArrowDown")) { ev.preventDefault(); selectEvent(state.selected + 1); }
  else if (state.view === "search" && (ev.key === "k" || ev.key === "ArrowUp")) { ev.preventDefault(); if (state.selected > 0) selectEvent(state.selected - 1); }
});

// ------------------------------------------------------------------ start

$("order").value = prefs.order === "asc" ? "asc" : "desc";
setRange(state.range in RANGES || state.range === "all" ? state.range : "24h");
setLevel("");
let restored = restoreSearch(history.state?.search); // a reload keeps the search
// First-run setup (latticelog-server with no administrator yet): the console asks for the one-time code the operator
// reads on the server, creates the first admin token and shows it once. The per-user service has no /v1/setup.
async function setupRequired() {
  try {
    const resp = await fetch("/v1/setup", { cache: "no-store" });
    return resp.ok && (await resp.json()).required === true;
  } catch { return false; }
}
function showSetup() {
  $("auth").hidden = true;
  $("setup").hidden = false;
  $("setup-done").hidden = true;
  $("setup-code").focus();
}
function leaveSetup() {
  $("setup").hidden = true;
  $("setup-done").hidden = true;
  $("auth").hidden = false;
  $("token").focus();
}
$("setup").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const code = $("setup-code").value.trim();
  if (!code) { $("setup-error").textContent = tx("Enter the setup code first."); return; }
  $("setup-error").textContent = "";
  try {
    const resp = await fetch("/v1/setup", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code }) });
    const body = await resp.json().catch(() => ({}));
    if (resp.ok && body.token) {
      $("setup-code").value = "";
      $("setup").hidden = true;
      $("setup-done").hidden = false;
      $("setup-token").value = body.token;
      $("setup-token").select();
      return;
    }
    $("setup-error").textContent = resp.status === 401 ? tx("That setup code is not valid.")
      : resp.status === 410 ? tx("There is no valid setup code. Run latticelog-server setup-code --new on the server.")
      : resp.status === 409 ? tx("This server already has an administrator. Sign in with a token.")
      : resp.status === 429 ? tx("Too many attempts. Wait a minute and try again.")
      : tx("Setup failed: {error}", { error: body.message || resp.status });
    if (resp.status === 409) leaveSetup();
  } catch (err) {
    $("setup-error").textContent = tx("Could not reach LatticeLog: {error}", { error: err.message });
  }
});
$("setup-skip").addEventListener("click", leaveSetup);
$("setup-copy").addEventListener("click", async () => {
  try { await navigator.clipboard.writeText($("setup-token").value); $("setup-copy").textContent = tx("Copied"); }
  catch { $("setup-token").select(); }
});
$("setup-continue").addEventListener("click", () => {
  const token = $("setup-token").value;
  $("setup-token").value = "";
  $("setup-done").hidden = true;
  $("auth").hidden = false;
  state.token = token;
  sessionStorage.setItem("ll-token", token);
  connect();
});

// Once every script has run: the administration sections register in theirs, and the address may name one.
document.addEventListener("DOMContentLoaded", () => {
  if (state.token) { connect(); return; }
  setStatus(tx("Not connected"), "bad");
  showConnect("");
  setupRequired().then((required) => {
    if (!required) return;
    showSetup();
    if (linkedSetupCode) $("setup-code").value = linkedSetupCode;
  });
});
