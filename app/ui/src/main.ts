// SwiftDL main window. Talks to the Rust backend through api.ts; opened
// in a normal browser, mock.ts stands in for the backend.

import "./styles.css";
import "./themes.css";
import { invoke, listen, currentWindow, $ } from "./api";
import type { Item, Settings, IntegrationStatus, BrowserStatus, Incoming, ProbeInfo, Header, Status, Commands, UpdateInfo, Updates, ToolUpdate, PhoneLink } from "./api";
import { icon, CATS, catOf, catDir, parts, bytes, speed, dur, when, esc, host, segBar, defaultCategories, isAbsolute, isMissing, rowAction, typeGlyph, textBar, textSpark, termState } from "./util";
import { warnDuplicate } from "./duplicate";
import type { Category } from "./util";
import { buildPickers, appearanceOf, renderAppearance, onAppearance } from "./appearance";
import type { Appearance } from "./appearance";

const appWindow = currentWindow();
const target = (e: Event) => e.target as HTMLElement;

const hydrate = () => document.querySelectorAll<HTMLElement>("i[data-icon]").forEach((el) => {
  const tpl = document.createElement("template");
  tpl.innerHTML = icon(el.dataset.icon || "file");
  const svg = tpl.content.firstElementChild as SVGElement;
  if (el.className) svg.classList.add(...el.className.split(" "));
  el.replaceWith(svg);
});

const cat = (it: { category: string }) => CATS[it.category] || CATS.Other;
const typeIcon = (name: string) => `<span class="ni-type" style="--c:${(CATS[name] || CATS.Other).color}">${icon((CATS[name] || CATS.Other).icon)}</span>`;
const ftile = (it: { category: string }, lg = false) => `<div class="ftile ${lg ? "lg" : ""}" style="--c:${cat(it).color}">${icon(cat(it).icon)}</div>`;

// Status glyph: a progress ring that fills clockwise while downloading
// (pause bars inside when paused), a dotted ring when queued, and filled
// badges for done and failed.
type StatusLike = { status: Status; size: number | null; downloaded: number };
function statusIcon(it: StatusLike) {
  const s = it.status;
  if (s === "completed") return `<svg class="status" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7.25" fill="var(--green)"/><path d="m5.1 8.2 2 2 3.8-4" fill="none" stroke="#fff" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  if (s === "error") return `<svg class="status" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7.25" fill="var(--red)"/><path d="M8 4.6v4.2" stroke="#fff" stroke-width="1.7" stroke-linecap="round"/><circle cx="8" cy="11.2" r="1" fill="#fff"/></svg>`;
  if (s === "queued") return `<svg class="status" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.4" fill="none" stroke="var(--faint)" stroke-width="1.7" stroke-linecap="round" stroke-dasharray="0.1 3.25"/></svg>`;
  const color = s === "paused" ? "var(--amber)" : "var(--accent)";
  const r = 6.4, c = 2 * Math.PI * r, p = Math.max(0.03, Math.min(1, pct(it) / 100));
  const inner = s === "paused"
    ? `<path d="M6.6 6v4M9.4 6v4" stroke="${color}" stroke-width="1.5" stroke-linecap="round"/>`
    : `<path d="M8 5.4v4.6M6.1 8.3 8 10.2l1.9-1.9" fill="none" stroke="${color}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>`;
  return `<svg class="status" viewBox="0 0 16 16"><circle cx="8" cy="8" r="${r}" fill="none" stroke="var(--track)" stroke-width="1.7"/><circle cx="8" cy="8" r="${r}" fill="none" stroke="${color}" stroke-width="1.7" stroke-linecap="round" stroke-dasharray="${(c * p).toFixed(2)} ${c.toFixed(2)}" transform="rotate(-90 8 8)"/>${inner}</svg>`;
}

const pct = (it: StatusLike) => (it.size ? Math.min(100, (it.downloaded / it.size) * 100) : it.status === "completed" ? 100 : 0);
const eta = (it: Item) => (it.speed > 0 && it.size ? (it.size - it.downloaded) / it.speed : Infinity);
// Place in the waiting line (1 = next).
const queuePos = (it: Item) => state.items.filter((i) => i.status === "queued").findIndex((i) => i.id === it.id) + 1;
const isActive = (it: Item) => it.status === "downloading" || it.status === "queued";
const STATUS: Record<Status, string> = { downloading: "Downloading", queued: "Queued", paused: "Paused", completed: "Completed", error: "Failed" };

// ---------- state ----------
const HISTORY = 120;
const LIMITS = [0, 256, 1024, 5120, 10240];
interface State {
  version: string;
  tag: string; repo: string;
  toolUpdates: { name: string; current: string; latest: string }[];
  items: Item[]; settings: Settings | null; view: string; search: string; selected: number | null; sel: Set<number>; anchor: number | null; pending: Incoming[];
  speedHist: Map<number, number[]>; totalHist: number[]; typesOpen: boolean; integration: IntegrationStatus | null;
  missingOnly: boolean;
}
const state: State = {
  version: "", tag: "", repo: "",
  toolUpdates: [], items: [], settings: null, view: "all", search: "", selected: null, sel: new Set(), anchor: null, pending: [],
  speedHist: new Map(), totalHist: [], typesOpen: true, integration: null, missingOnly: false,
};
const missingIds = new Set<number>();
let missingFetchTimer: number | null = null;

const settings = (): Settings => state.settings as Settings;
interface View { name: string; icon: string; test: (i: Item) => boolean }
const VIEWS: Record<string, View> = {
  all: { name: "All downloads", icon: "inbox", test: () => true },
  active: { name: "In progress", icon: "arrowDown", test: (i) => i.status !== "completed" && i.status !== "error" },
  completed: { name: "Completed", icon: "doneCircle", test: (i) => i.status === "completed" },
  failed: { name: "Failed", icon: "alert", test: (i) => i.status === "error" },
};
// Downloads just added must be in the view being looked at.
function showNewDownloads() {
  if (state.view !== "all" && state.view !== "active") state.view = "all";
}
const byId = (id: number | null) => state.items.find((i) => i.id === id);
// What the current view and search show, before the Missing filter.
function inView() {
  const v = VIEWS[state.view];
  const q = state.search.trim().toLowerCase();
  return state.items.filter((it) => (v ? v.test(it) : it.category === state.view) &&
    (!q || it.filename.toLowerCase().includes(q) || it.url.toLowerCase().includes(q)));
}
const visible = () => (state.missingOnly ? inView().filter((i) => isMissing(i, missingIds)) : inView());
// One flat list: a row keeps its place as its status changes. Sorted by the
// header's choice; by date is newest added first.
function sorted(list: Item[]) {
  const by = settings()?.listSortBy || "date";
  return [...list].sort((a, b) =>
    (by === "name" ? a.filename.localeCompare(b.filename, undefined, { sensitivity: "base" })
      : by === "size" ? (b.size ?? -1) - (a.size ?? -1) : 0)
    || b.addedAt - a.addedAt || a.id - b.id);
}
const orderIds = () => sorted(visible()).map((i) => i.id);

function scheduleRefreshMissing() {
  if (missingFetchTimer != null) window.clearTimeout(missingFetchTimer);
  missingFetchTimer = window.setTimeout(() => { void refreshMissing(); }, 200);
}

async function refreshMissing() {
  try {
    // Every finished download, not just the ones on screen: the Missing filter
    // needs to know about them all.
    const ids = state.items.filter((i) => i.status === "completed").map((i) => i.id);
    const existing = new Set(ids.length ? await invoke("check_files_exists", { ids }) : []);
    const gone = ids.filter((id) => !existing.has(id));
    if (gone.length === missingIds.size && gone.every((id) => missingIds.has(id))) return;
    missingIds.clear();
    for (const id of gone) missingIds.add(id);
    render();
  } catch {
    // silent drop
  }
}

// ---------- charts ----------
function areaChart(canvas: HTMLCanvasElement, data: number[], { grid = false, fill = true } = {}) {
  const dpr = devicePixelRatio || 1, w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  if (canvas.width !== Math.round(w * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
  const ctx = canvas.getContext("2d")!;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const css = getComputedStyle(document.documentElement);
  const accent = css.getPropertyValue("--accent").trim();
  const line = css.getPropertyValue("--border").trim();
  const faint = css.getPropertyValue("--faint").trim();
  const max = Math.max(1, ...data) * 1.2;
  // With a scale, labels get their own margin on the right so the graph
  // never draws over them.
  const gutter = grid ? 58 : 0;
  const pw = w - gutter, top = grid ? 6 : 2, bottom = grid ? 6 : 2;
  const yOf = (v: number) => h - bottom - (v / max) * (h - top - bottom);
  if (grid) {
    ctx.lineWidth = 1;
    ctx.font = `500 10.5px ${css.getPropertyValue("--font")}`;
    ctx.textBaseline = "middle";
    const hasData = data.some((v) => v > 0);
    for (const frac of [1 / 1.2, 0.5 / 1.2, 0]) {
      const y = Math.round(yOf(max * frac)) + 0.5;
      ctx.strokeStyle = line;
      ctx.setLineDash(frac ? [3, 3] : []);
      ctx.beginPath(); ctx.moveTo(0, y); ctx.lineTo(pw, y); ctx.stroke();
      ctx.fillStyle = faint;
      if (hasData || !frac) ctx.fillText(frac ? speed(max * frac) : "0", pw + 8, y);
    }
    ctx.setLineDash([]);
  }
  const n = HISTORY, span = Math.max(Math.min(data.length, n), 30) - 1;
  const pts = data.slice(-n).map((v, i, a): [number, number] => [pw - (a.length - 1 - i) * (pw / span), yOf(v)]);
  if (pts.length < 2) return;
  const path = new Path2D();
  pts.forEach(([x, y], i) => {
    if (!i) path.moveTo(x, y);
    else { const [px, py] = pts[i - 1], cx = (px + x) / 2; path.bezierCurveTo(cx, py, cx, y, x, y); }
  });
  const area = new Path2D(path);
  area.lineTo(pts[pts.length - 1][0], h - bottom); area.lineTo(pts[0][0], h - bottom); area.closePath();
  const g = ctx.createLinearGradient(0, 0, 0, h);
  g.addColorStop(0, accent + "40"); g.addColorStop(1, accent + "00");
  if (fill) { ctx.fillStyle = g; ctx.fill(area); }
  ctx.strokeStyle = accent; ctx.lineWidth = 1.5; ctx.stroke(path);
}

// ---------- sidebar ----------
function renderNav() {
  const count = (fn: (i: Item) => boolean) => state.items.filter(fn).length;
  const live = state.items.some((i) => i.status === "downloading");
  const item = (view: string, label: string, ic: string, n: number, extra = "") =>
    `<button class="nav-item ${state.view === view ? "on" : ""}" data-view="${view}"><span class="ni-icon" data-glyph="${esc(typeGlyph(view))}">${ic}</span><span class="ni-label">${label}</span>${extra}<span class="ni-count">${n || ""}</span></button>`;
  let html = item("all", "All downloads", icon("inbox"), state.items.length) +
    item("active", "In progress", icon("arrowDown"), count(VIEWS.active.test), live ? '<span class="ni-live"></span>' : "") +
    item("completed", "Completed", icon("doneCircle"), count(VIEWS.completed.test));
  const failed = count(VIEWS.failed.test);
  if (failed || state.view === "failed") html += item("failed", "Failed", icon("alert"), failed);
  html += `<button class="nav-sec ${state.typesOpen ? "" : "closed"}" data-toggle="types">Types ${icon("chevDown")}</button>`;
  if (state.typesOpen) for (const name of Object.keys(CATS)) html += item(name, name, typeIcon(name), count((i) => i.category === name));
  if ($("nav").innerHTML !== html) $("nav").innerHTML = html;

  const active = state.items.filter((i) => i.status === "downloading");
  const queued = state.items.filter((i) => i.status === "queued").length;
  const total = active.reduce((s, i) => s + (i.speed || 0), 0);
  const [v, u] = total > 0 ? parts(total) : ["0", "B"];
  $("net-speed").textContent = v;
  $("net-unit").textContent = `${u}/s`;
  const left = active.reduce((s, i) => s + Math.max(0, (i.size || 0) - i.downloaded), 0);
  $("net-foot").textContent = active.length ? `${active.length} active${queued ? `, ${queued} queued` : ""} · ${bytes(left)} left` : queued ? `${queued} queued` : "Idle";
  const lim = state.settings?.speedLimitKib || 0;
  $("limit-btn").textContent = lim ? `≤ ${bytes(lim * 1024)}/s` : "No limit";
  $("limit-btn").classList.toggle("on", !!lim);
  areaChart($("net-graph"), state.totalHist);
  $("net-spark").textContent = textSpark(state.totalHist);
}

// ---------- header ----------
function renderHeader(list: Item[]) {
  const v = VIEWS[state.view];
  $("h-icon").innerHTML = v ? icon(v.icon) : typeIcon(state.view);
  $("h-name").textContent = v ? v.name : state.view;
  $("h-count").textContent = list.length ? String(list.length) : "";
  $("btn-clear-done").hidden = !list.some((i) => i.status === "completed");
  $("btn-pause-all").hidden = !list.some(isActive);
  $("btn-resume-all").hidden = !list.some((i) => i.status === "paused" || i.status === "error");
  const gone = inView().filter((i) => isMissing(i, missingIds)).length;
  const mb = $("btn-missing");
  mb.hidden = !gone && !state.missingOnly;
  mb.classList.toggle("on", state.missingOnly);
  mb.setAttribute("aria-pressed", String(state.missingOnly));
  mb.title = state.missingOnly ? "Show all downloads" : "Show only downloads whose file is missing";
  $("missing-count").textContent = String(gone);
  $("btn-clear-done").title = state.missingOnly ? "Remove missing files from the list" : "Clear completed downloads";
  const sortEl = document.getElementById("sort-list") as HTMLElement | null;
  if (sortEl) {
    const cur = settings()?.listSortBy || "date";
    for (const b of sortEl.querySelectorAll<HTMLButtonElement>("[data-v]")) {
      const on = b.dataset.v === cur;
      b.classList.toggle("on", on);
      b.setAttribute("aria-pressed", String(on));
    }
  }
}

// ---------- list ----------
interface RowEl extends HTMLDivElement { _c: HTMLElement[]; _k: string[] }
const rowEls = new Map<number, RowEl>();
function makeRow(id: number): RowEl {
  const el = document.createElement("div") as RowEl;
  el.className = "row"; el.dataset.id = String(id);
  el.innerHTML = `<div class="r-main"></div><span class="r-size"></span><span class="r-prog"></span><span class="r-speed"></span><span class="r-eta"></span><span class="r-act"></span>`;
  el._c = [...el.children] as HTMLElement[]; el._k = [];
  return el;
}
function set(el: RowEl, i: number, html: string) { if (el._k[i] !== html) { el._k[i] = html; el._c[i].innerHTML = html; } }
function progress(it: Item) {
  const known = it.size ? `${Math.floor(pct(it))}%` : bytes(it.downloaded);
  const pos = it.status === "queued" ? queuePos(it) : 0;
  const label = it.status === "downloading" ? known : pos ? `Queued #${pos}` : it.status === "completed" ? "Done" : STATUS[it.status];
  const cls = it.status === "completed" ? "done" : it.status === "downloading" ? "" : it.status;
  return `<span class="mini ${cls}"><i style="width:${pct(it)}%"></i></span>${statusIcon(it)}<span class="r-state">${label}</span><span class="t-prog ${it.status}"><b class="t-bar" aria-hidden="true">${textBar(pct(it))}</b><span>${termState(it.status, known, pos)}</span></span>`;
}
function updateRow(el: RowEl, it: Item) {
  el.classList.toggle("sel", state.sel.has(it.id));
  el.classList.toggle("multi", state.sel.size > 1 && state.sel.has(it.id));
  const running = it.status === "downloading";
  set(el, 0, `<span class="r-type" data-glyph="${esc(typeGlyph(it.category))}" style="--c:${cat(it).color}" title="${esc(it.category)}">${icon(cat(it).icon)}</span><span class="r-name" title="${esc(it.filename)}">${esc(it.filename)}</span>${isMissing(it, missingIds) ? `<span class="r-missing">Missing file</span>` : ""}${it.status === "error" ? `<span class="r-err" title="${esc(it.error || "Failed")}">${esc(it.error || "Failed")}</span>` : it.status === "queued" && it.note ? `<span class="r-err" title="${esc(it.note)}">${esc(it.note)}</span>` : ""}`);
  set(el, 1, bytes(it.size));
  el._c[1].title = it.size && it.status !== "completed" ? `${bytes(it.downloaded)} of ${bytes(it.size)}` : "";
  set(el, 2, progress(it));
  set(el, 3, running ? (it.speed > 0 ? speed(it.speed) : "Connecting…") : "");
  set(el, 4, running ? dur(eta(it)) : it.status === "completed" ? when(it.completedAt) : it.status === "error" ? when(it.addedAt) : "");
  const [act, ic, label] = rowAction(it.status);
  set(el, 5, `<button type="button" class="sq-btn" tabindex="-1" data-row="${act}" title="${label}" aria-label="${label}">${icon(ic)}</button>`);
}
function renderList() {
  const list = visible();
  const nodes = [];
  for (const it of sorted(list)) {
    let el = rowEls.get(it.id);
    if (!el) { el = makeRow(it.id); rowEls.set(it.id, el); }
    updateRow(el, it);
    nodes.push(el);
  }
  for (const id of rowEls.keys()) if (!byId(id)) rowEls.delete(id);
  const root = $("rows");
  if (root.children.length !== nodes.length || nodes.some((n, i) => root.children[i] !== n)) root.replaceChildren(...nodes);

  $("empty").hidden = list.length > 0;
  $("thead").hidden = !list.length;
  scheduleRefreshMissing();
  if (!list.length) {
    const q = state.search.trim();
    $("empty-title").textContent = q ? "No results" : state.missingOnly ? "No missing files here" : state.items.length ? "Nothing here" : "No downloads yet";
    $("empty-text").textContent = q ? `No downloads match “${q}”.` : state.items.length ? "Downloads in this view will show up here." : "Paste a link, drop one onto this window, or start a download in your browser.";
    $("empty-actions").hidden = !!q || state.items.length > 0;
  }
  return list;
}

// ---------- inspector ----------
let insKey: string | null = null;
// The details panel opens only from its button, and stays as the user left it.
const DETAILS_KEY = "swiftdl.details";
let showDetails = false;
try { showDetails = localStorage.getItem(DETAILS_KEY) === "1"; } catch {}
function setDetails(on: boolean) {
  showDetails = on;
  try { localStorage.setItem(DETAILS_KEY, on ? "1" : "0"); } catch {}
  render();
}
function renderInspector() {
  const panel = $("inspector");
  const btn = $("btn-details");
  btn.classList.toggle("on", showDetails);
  btn.setAttribute("aria-pressed", String(showDetails));
  btn.title = showDetails ? "Hide details" : "Show details";
  const it = byId(state.selected);
  panel.hidden = !showDetails;
  if (!showDetails || !it) {
    insKey = null;
    if (showDetails) panel.innerHTML = `<div class="ins-none">Select one download to see its details.</div>`;
    return;
  }
  const key = `${it.id}:${it.status}`;
  const dl = it.status === "downloading";
  if (insKey !== key) {
    insKey = key;
    panel.innerHTML = `<div class="ins-scroll">
        <div class="ins-top"><span class="ins-glyph">${icon(cat(it).icon)}</span><div class="ins-head"><div class="ins-title">${esc(it.filename)}</div><div class="ins-meta" id="ins-chips"></div></div><button class="sq-btn" data-ins="close" title="Hide details">${icon("x")}</button></div>
        <div class="ins-sec"><div class="ins-sec-head">Progress<span id="ins-pct"></span></div><div class="segbar" id="ins-bar"></div><dl class="props" id="ins-stats"></dl></div>
        <div class="ins-sec" id="ins-graph-sec"><div class="ins-sec-head">Speed<span id="ins-peak"></span></div><canvas id="ins-graph"></canvas></div>
        <div class="ins-sec"><div class="ins-sec-head">Details</div><dl class="props" id="ins-props"></dl></div>
      </div>
      <div class="ins-foot" id="ins-foot"></div>`;
  }
  const finishing = dl && !!it.size && it.downloaded >= it.size;
  const meta = `<span class="st-${it.status}">${finishing ? "Finishing…" : STATUS[it.status]}</span><span class="trunc">from ${esc(host(it.url))}</span>`;
  if ($("ins-chips").innerHTML !== meta) $("ins-chips").innerHTML = meta;

  $("ins-pct").textContent = it.size ? `${Math.floor(pct(it))}%` : "";
  const bar = $("ins-bar");
  bar.className = `segbar ${it.status}`;
  segBar(bar, null, undefined, pct(it));
  const row = (k: string, v: string) => `<dt>${k}</dt><dd><span>${v}</span></dd>`;
  const stats = it.status === "completed"
    ? row("Size", bytes(it.size)) + row("Finished", when(it.completedAt) || "—") + (it.verified ? row("Checksum", "SHA-256 matches") : "")
    : row("Downloaded", it.size ? `${bytes(it.downloaded)} of ${bytes(it.size)}` : bytes(it.downloaded)) +
      (dl && !finishing ? row("Speed", speed(it.speed)) + row("Time left", dur(eta(it))) : "") +
      (dl && it.connections ? row("Connections", String(it.connections)) : "");
  if ($("ins-stats").innerHTML !== stats) $("ins-stats").innerHTML = stats;

  const hist = state.speedHist.get(it.id) || [];
  $("ins-graph-sec").hidden = !hist.some((v: number) => v > 0);
  if (!$("ins-graph-sec").hidden) { areaChart($("ins-graph"), hist, { fill: false }); $("ins-peak").textContent = `Peak ${speed(Math.max(...hist))}`; }

  const dir = it.path.replace(/[\\/][^\\/]*$/, "");
  const props = `
    <dt>Location</dt><dd><button type="button" class="link" data-ins="folder" title="${esc(it.path)}">${esc(dir)}</button><button type="button" class="copy" data-ins="copy-path" title="Copy path" aria-label="Copy path">${icon("copy")}</button></dd>
    <dt>Source</dt><dd><span title="${esc(it.url)}">${esc(it.url)}</span><button type="button" class="copy" data-ins="copy" title="Copy link" aria-label="Copy link">${icon("copy")}</button></dd>
    <dt>Queue</dt><dd><select class="queue-select" id="ins-queue" aria-label="Download queue" ${it.status === "downloading" || it.status === "completed" ? "disabled" : ""}><option value="">Default</option>${Object.keys(settings().queues || {}).map((q) => `<option value="${esc(q)}"${q === it.queue ? " selected" : ""}>${esc(q)}</option>`).join("")}</select></dd>
    <dt>Resumable</dt><dd><span>${it.resumable ? "Yes" : "No, the server doesn't support it"}</span></dd>
    <dt>Added</dt><dd><span>${new Date(it.addedAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}</span></dd>
    ${it.error ? `<dt>Error</dt><dd><span style="color:var(--red)" title="${esc(it.error)}">${esc(it.error)}</span></dd>` : ""}`;
  if ($("ins-props").innerHTML !== props) $("ins-props").innerHTML = props;

  const primary = it.status === "completed" ? `<button class="btn primary" data-ins="open">Open</button>`
    : it.status === "error" ? `<button class="btn" data-ins="browser" title="Open the link in your browser, which downloads it with your own session">Download in browser</button><button class="btn primary" data-ins="resume">Retry</button>`
    : isActive(it) ? `<button class="btn" data-ins="pause">Pause</button>`
    : `<button class="btn primary" data-ins="resume">Resume</button>`;
  const foot = `<button class="btn" data-ins="folder">Show in folder</button>${primary}<button class="btn icon" data-ins="more" title="More">${icon("more")}</button>`;
  if ($("ins-foot").innerHTML !== foot) $("ins-foot").innerHTML = foot;
}

// ---------- browser integration ----------
let loadedOnce = false;
async function loadIntegration() {
  const before = state.integration?.lastSeen || 0;
  try { state.integration = await invoke("integration_status"); } catch { state.integration = null; }
  const now = state.integration;
  // The extension checks in as soon as it is added or reloaded: say so at once.
  if (now?.lastSeen && now.lastSeen > before && (!before || $("dlg-ext").open)) {
    const who = now.browsers.filter((x) => x.lastSeen).sort((x, y) => (y.lastSeen || 0) - (x.lastSeen || 0))[0];
    if ($("dlg-ext").open) $("dlg-ext").close();
    if (loadedOnce) toast(`Connected in ${who?.name || "your browser"}`, "ok");
  }
  loadedOnce = true;
  renderOnboard();
  if ($("dlg-settings").open) renderBrowserPanel();
}
const installedBrowsers = (): BrowserStatus[] => (state.integration?.browsers || []).filter((b) => b.installed);
function renderOnboard() {
  const card = $("onboard");
  const i = state.integration;
  const show = !!i && !i.lastSeen && !state.settings?.onboardingDismissed && installedBrowsers().length > 0;
  card.hidden = !show;
  if (!show || !i) return;
  // Until the extension is on the Chrome Web Store, store buttons would lead
  // to a missing page, so offer the guided manual install instead.
  const actions = i.storeAvailable
    ? installedBrowsers().slice(0, 3).map((b) => `<button class="link-btn" data-store="${b.id}">Add to ${b.name}</button>`).join("")
    : `<button class="link-btn" data-guide>Add the extension</button>`;
  const html = `<span class="ob-icon">${icon("globe")}</span>
    <span class="ob-text"><b>Connect your browser</b>Catch downloads automatically and get a download button on videos</span>
    <span class="ob-actions">${actions}<button class="sq-btn" data-dismiss title="Dismiss">${icon("x")}</button></span>`;
  // innerHTML never reads back identical, so compare with what we wrote last;
  // rebuilding it on every poll replaced the button mid-click.
  if (card.dataset.html !== html) { card.innerHTML = html; card.dataset.html = html; }
}
// One flow for every entry point: the banner, the empty state, the command
// palette and each browser in Settings → Browser.
const EXT_PAGE: Record<string, string> = { edge: "edge://extensions", brave: "brave://extensions", vivaldi: "vivaldi://extensions", firefox: "about:debugging" };
let guidePoll = 0;
async function openExtensionGuide(browserId?: string) {
  const i = state.integration;
  // Firefox has its listing on Firefox Add-ons; Chromium browsers wait for the Chrome Web Store.
  if (browserId === "firefox" || (i?.storeAvailable && browserId)) return openStore(browserId);
  const dir = await invoke("extension_dir").catch(() => null);
  const ff = browserId === "firefox";
  const path = (dir || "%LOCALAPPDATA%\\SwiftDL\\extension") + (ff ? "-firefox" : "");
  $("ext-path").textContent = path;
  $("ext-path").title = path;
  const b = installedBrowsers().find((x) => x.id === browserId);
  $("ext-step1").innerHTML = ff
    ? "Firefox: open <code>about:debugging</code>, choose This Firefox, then Load Temporary Add-on and pick <code>manifest.json</code> in the folder below"
    : `Type <code>${EXT_PAGE[browserId || ""] || "chrome://extensions"}</code> in the address bar${b ? `, or open it in ${b.name}:` : ""}`;
  const choices = b ? [b] : installedBrowsers().filter((x) => x.id !== "firefox");
  $("ext-browsers").innerHTML = choices.map((x) => `<button type="button" class="btn sm" data-open-ext="${x.id}"><img class="blogo sm" src="browsers/${x.id}.svg" alt="">Open in ${x.name}</button>`).join("");
  $("ext-wait").textContent = "Waiting for the extension to connect…";
  if (!$("dlg-ext").open) $("dlg-ext").showModal();
  if (b) openExtPage(b.id);
  // Check often while the guide is open, so it notices the connection at once.
  clearInterval(guidePoll);
  guidePoll = window.setInterval(() => {
    if (!$("dlg-ext").open) return clearInterval(guidePoll);
    loadIntegration();
  }, 1500);
}
async function openExtPage(id: string) {
  copy($("ext-path").textContent || "", "Folder path copied, paste it into the picker");
  try { await invoke("open_extensions_page", { browser: id }); }
  catch (e) { toast(esc(String(e)), "err"); }
}
$("ext-browsers").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-open-ext]"); if (b) openExtPage(b.dataset.openExt!); });
$("ext-copy").innerHTML = icon("copy");
$("ext-copy").onclick = () => copy($("ext-path").textContent || "", "Folder path copied");
$("ext-open").onclick = () => call("open_extension_folder");
$("ext-ff-store").onclick = (e) => { e.preventDefault(); openStore("firefox"); };
$("onboard").addEventListener("click", async (e) => {
  if (target(e).closest<HTMLElement>("[data-guide]")) return openExtensionGuide();
  const s = target(e).closest<HTMLElement>("[data-store]");
  if (s) return openStore(s.dataset.store!);
  if (target(e).closest<HTMLElement>("[data-dismiss]")) {
    await saveSettings({ ...settings(), onboardingDismissed: true });
    renderOnboard();
  }
});
async function openStore(browser: string) {
  await call("open_store", { browser });
  toast(browser === "firefox" ? "Opened Firefox Add-ons. Click “Add to Firefox” there." : "Opened the extension page. Click “Add to browser” there.", "ok");
}
function renderBrowserPanel() {
  const i = state.integration;
  if (!i) return;
  const store = i.storeAvailable;
  const hint = "Click Add next to a browser below";
  const connected = i.browsers.filter((b) => b.lastSeen).sort((a, b) => (b.lastSeen || 0) - (a.lastSeen || 0));
  const logo = (b: BrowserStatus, cls = "") => `<img class="blogo ${cls}" src="browsers/${b.id}.svg" alt="" width="28" height="28">`;
  $("ext-status").innerHTML = connected.length
    ? `${logo(connected[0])}<div class="sr-text"><b>Connected in ${connected.map((b) => b.name).join(", ").replace(/, ([^,]*)$/, " and $1")}</b><span>Last active ${when(connected[0].lastSeen).toLowerCase()}</span></div>`
    : `<div class="sr-text"><b>Not connected yet</b><span>${hint}</span></div>`;
  const rank = (b: BrowserStatus) => (b.lastSeen ? 2 : b.installed ? 1 : 0);
  $("browser-list").innerHTML = [...i.browsers].sort((a, b) => rank(b) - rank(a)).map((b) => {
    const sub = b.lastSeen ? `Connected · last active ${when(b.lastSeen).toLowerCase()}`
      : !b.installed ? "Not installed"
      : store && b.autoOffer ? "Installed · asks to enable the extension on next start" : "Installed";
    return `<div class="set-row">
      ${logo(b, b.installed || b.lastSeen ? "" : "off")}
      <div class="sr-text"><b>${b.name}</b><span>${sub}</span></div>
      ${!b.lastSeen && b.installed ? `<button type="button" class="btn sm" data-add="${b.id}">Add to ${b.name}</button>` : ""}</div>`;
  }).join("");
  $("ext-saveas").hidden = !connected.length;
  // The automatic offer only works once the extension is on the store.
  ($("set-offer").closest(".set-group") as HTMLElement).hidden = !store;
}
$("browser-list").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-add]"); if (b) openExtensionGuide(b.dataset.add); });

function render() {
  // Forget removed downloads; the inspector shows only a single selection.
  for (const id of state.sel) if (!byId(id)) state.sel.delete(id);
  if (state.anchor != null && !byId(state.anchor)) state.anchor = null;
  state.selected = state.sel.size === 1 ? [...state.sel][0] : null;
  // Nothing missing any more (removed, or the files are back): drop the filter.
  if (state.missingOnly && !state.items.some((i) => isMissing(i, missingIds))) state.missingOnly = false;
  const list = renderList();
  renderNav();
  renderHeader(list);
  renderInspector();
  renderWhenDone();
}

// ---------- when all downloads finish ----------
/** Says in the main window what was chosen in Settings, so it is never a surprise. */
function renderWhenDone() {
  const card = $("when-done"), choice = settings()?.whenDone;
  const text = ({ close: "SwiftDL quits", sleep: "Your computer goes to sleep", shutdown: "Your computer shuts down" } as Record<string, string>)[choice];
  card.hidden = !text;
  if (card.dataset.v === choice) return;
  card.dataset.v = choice;
  if (text) card.innerHTML = `<span class="ob-icon">${icon("alert")}</span><span class="ob-text"><b>${text} when all downloads finish</b></span><span class="ob-actions"><button class="link-btn" data-off>Cancel</button></span>`;
}
$("when-done").addEventListener("click", (e) => {
  if (target(e).closest("[data-off]")) void saveSettings({ ...settings(), whenDone: "nothing" });
});
function showPower(p: { action: "sleep" | "shutdown"; left: number } | null) {
  const dlg = $("dlg-power");
  if (!p) { if (dlg.open) dlg.close("over"); return; }
  $("power-title").textContent = `${p.action === "sleep" ? "Going to sleep" : "Shutting down"} in ${p.left} second${p.left === 1 ? "" : "s"}`;
  if (!dlg.open) { dlg.returnValue = ""; dlg.showModal(); }
}
// Closed by hand (the button, Enter or Escape), it means cancel.
$("dlg-power").addEventListener("close", () => { if ($("dlg-power").returnValue !== "over") { void invoke("cancel_power"); toast("Cancelled. Your computer stays on.", "ok"); } });

// ---------- toasts ----------
type ToastKind = "info" | "ok" | "err" | "dl";
function toast(msg: string, kind: ToastKind = "info", opts: { sticky?: boolean; onClick?: () => void } = {}) {
  const el = document.createElement("div");
  el.className = `toast${opts.sticky ? " sticky" : ""}`;
  const ic = kind === "ok" ? "check" : kind === "err" ? "alert" : kind === "dl" ? "download" : "info";
  const close = () => { el.classList.add("out"); setTimeout(() => el.remove(), 200); };
  el.innerHTML = `<span class="t-ic ${kind}">${icon(ic)}</span><span>${msg}</span>${opts.sticky ? `<button class="t-x" title="Dismiss">${icon("x")}</button>` : ""}`;
  if (opts.sticky) {
    el.onclick = (e) => { if (!target(e).closest(".t-x")) opts.onClick?.(); close(); };
    el.querySelector<HTMLElement>(".t-x")!.onclick = (e) => { e.stopPropagation(); close(); };
  } else setTimeout(close, 2800);
  $("toasts").append(el);
  while ($("toasts").children.length > 3) $("toasts").firstElementChild?.remove();
}
/** invoke(), with any error shown as a toast. */
async function call<K extends keyof Commands>(cmd: K, ...args: Commands[K][0] extends void ? [] : [Commands[K][0]]): Promise<Commands[K][1]> {
  try { return await invoke(cmd, ...args); } catch (e) { toast(esc(String(e)), "err"); throw e; }
}

// ---------- actions ----------
const resume = (ids: number[]) => { if (ids.length) call("resume", { ids }); };
const restart = (ids: number[]) => { if (ids.length) call("restart", { ids }); };
const pause = (ids: number[]) => { if (ids.length) call("pause", { ids }); };
const copy = (text: string, msg: string) => navigator.clipboard.writeText(text).then(() => toast(msg, "ok"));
function toggle(it: Item | null | undefined) {
  if (!it || it.status === "completed") return;
  if (isActive(it)) pause([it.id]); else resume([it.id]);
}
// Removes one download or several (an array); `title` overrides the wording
// for "clear completed".
function askDelete(target: Item | Item[] | null | undefined, title?: string) {
  const list = (Array.isArray(target) ? target : [target]).filter((i): i is Item => !!i);
  if (!list.length) return;
  const dlg = $("dlg-delete");
  const many = list.length > 1;
  const live = list.some((i) => i.status !== "completed");
  const noun = many ? `${list.length} downloads` : `“${list[0].filename}”`;
  $("del-title").textContent = title || (live ? (many ? "Cancel these downloads?" : "Cancel this download?") : "Remove from list?");
  $("del-text").textContent = live ? `${noun} will stop and any partial data will be deleted.` : `${noun} will be removed from SwiftDL.`;
  $("del-ok").textContent = live ? (many ? "Cancel downloads" : "Cancel download") : "Remove";
  $("del-files").checked = false;
  $("del-files-row").hidden = live;
  dlg.returnValue = "";
  dlg.onclose = () => {
    if (dlg.returnValue !== "ok") return;
    call("remove", { ids: list.map((i) => i.id), deleteFiles: !live && $("del-files").checked });
    toast(live ? (many ? "Downloads cancelled" : "Download cancelled") : many ? `Removed ${list.length} downloads` : "Removed from list", "ok");
  };
  dlg.showModal();
}
const selectedItems = () => [...state.sel].map(byId).filter((i): i is Item => !!i);
function act(name: string, it: Item | null | undefined, anchor?: HTMLElement) {
  if (!it) return;
  switch (name) {
    case "open": return void call("open_file", { id: it.id }).catch(() => { void refreshMissing(); });
    case "folder": return void call("open_folder", { id: it.id }).catch(() => { void refreshMissing(); });
    case "pause": return pause([it.id]);
    case "resume": return resume([it.id]);
    case "browser": return void call("open_in_browser", { url: it.url });
    case "copy": return void copy(it.url, "Link copied");
    case "copy-path": return void copy(it.path, "Path copied");
    case "delete": return askDelete(it);
    case "more": { const r = anchor!.getBoundingClientRect(); return itemMenu(it, r.right - 220, r.top - 8, true); }
  }
}
function select(id: number | null, scroll = true) {
  // Jumping to a download the filter hides (from the palette) shows everything again.
  if (id != null && !isMissing(byId(id) ?? { id, status: "" }, missingIds)) state.missingOnly = false;
  state.sel = id == null ? new Set() : new Set([id]);
  state.anchor = id;
  state.selected = id;
  render();
  if (scroll && id != null) rowEls.get(id)?.scrollIntoView({ block: "nearest" });
}
function clearSel() { state.sel = new Set(); state.anchor = null; state.selected = null; render(); }
// Click selects one, Ctrl/Cmd+click toggles, Shift+click selects the range
// from the last click.
function pick(id: number, e: MouseEvent) {
  if (e.shiftKey && state.anchor != null) {
    const ids = orderIds(), a = ids.indexOf(state.anchor), b = ids.indexOf(id);
    if (a >= 0 && b >= 0) {
      const range = ids.slice(Math.min(a, b), Math.max(a, b) + 1);
      state.sel = new Set(e.ctrlKey || e.metaKey ? [...state.sel, ...range] : range);
      return render();
    }
  }
  if (e.ctrlKey || e.metaKey) {
    state.sel = new Set(state.sel);
    if (state.sel.has(id)) state.sel.delete(id); else state.sel.add(id);
    state.anchor = id;
    return render();
  }
  // Pressing on a row already in a multi-selection keeps it, so the whole
  // selection can be right-clicked.
  if (state.sel.size > 1 && state.sel.has(id)) return;
  select(id, false);
}
let cursor: number | null = null; // the row the arrow keys move from
function move(d: number, extend = false) {
  const ids = orderIds();
  if (!ids.length) return;
  const base = extend && cursor != null ? cursor : state.selected ?? cursor;
  const from = base == null ? -1 : ids.indexOf(base);
  const to = ids[from < 0 ? (d > 0 ? 0 : ids.length - 1) : Math.max(0, Math.min(ids.length - 1, from + d))];
  if (extend && state.anchor != null) {
    const a = ids.indexOf(state.anchor), b = ids.indexOf(to);
    state.sel = new Set(ids.slice(Math.min(a, b), Math.max(a, b) + 1));
    cursor = to;
    render();
    rowEls.get(to)?.scrollIntoView({ block: "nearest" });
  } else { select(to); cursor = to; }
}

// ---------- menus ----------
interface MenuEntry { label: string; icon?: string; keys?: string[]; enabled?: boolean; danger?: boolean; checked?: boolean; dot?: string; run: () => void }
type MenuLine = MenuEntry | "-" | { title: string };
function showMenu(x: number, y: number, entries: MenuLine[], above = false) {
  const menu = $("menu");
  menu.innerHTML = entries.map((e, i) => e === "-" ? `<div class="msep"></div>` : "title" in e ? `<div class="mtitle">${e.title}</div>` :
    `<button data-i="${i}" class="${e.danger ? "danger" : ""}" ${e.enabled === false ? "disabled" : ""}>${e.icon ? icon(e.icon) : e.dot ? `<span class="ni-dot" style="background:${e.dot};margin:0 3px"></span>` : ""}<span>${e.label}</span>${e.checked ? `<span class="mcheck">${icon("check")}</span>` : e.keys ? `<span class="mh">${e.keys.map((k) => `<kbd>${k}</kbd>`).join("")}</span>` : ""}</button>`).join("");
  menu.onclick = (ev) => { const b = target(ev).closest<HTMLElement>("button[data-i]"); if (b) { menu.hidden = true; (entries[Number(b.dataset.i)] as MenuEntry).run(); } };
  menu.hidden = false;
  const r = menu.getBoundingClientRect();
  if (above) y = y - r.height;
  menu.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
}
async function downloadNext(it: Item) {
  const ok = await invoke("download_next", { id: it.id }).catch(() => false);
  toast(ok ? "Will download next" : "It's not waiting in the queue", ok ? "ok" : undefined);
}
// A link that expired: copy the fresh one, then this carries on where it stopped.
async function replaceLink(it: Item) {
  const url = await readClip();
  if (!url) return toast("Copy the new link first, then choose this again");
  try { await invoke("set_url", { id: it.id, url }); toast("Link replaced, resuming", "ok"); }
  catch (e) { toast(esc(String(e)), "err"); }
}
function itemMenu(it: Item, x: number, y: number, above = false) {
  const many = selectedItems();
  if (many.length > 1 && state.sel.has(it.id)) {
    const n = many.length;
    return showMenu(x, y, [
      { title: `${n} downloads selected` },
      { icon: "play", label: "Resume", enabled: many.some((i) => i.status === "paused" || i.status === "error"), run: () => resume(many.filter((i) => i.status === "paused" || i.status === "error").map((i) => i.id)) },
      { icon: "pause", label: "Pause", enabled: many.some(isActive), run: () => pause(many.filter(isActive).map((i) => i.id)) },
      { icon: "link", label: "Copy links", run: () => copy(many.map((i) => i.url).join("\n"), `${n} links copied`) },
      "-",
      { icon: "trash", label: `Remove ${n} downloads…`, danger: true, run: () => askDelete(many) },
    ], above);
  }
  showMenu(x, y, [
    { icon: "open", label: "Open", keys: ["Enter"], enabled: it.status === "completed", run: () => act("open", it) },
    { icon: "folder", label: "Show in folder", keys: ["O"], run: () => act("folder", it) },
    "-",
    isActive(it) ? { icon: "pause", label: "Pause", keys: ["Space"], run: () => pause([it.id]) }
      : { icon: it.status === "error" ? "retry" : "play", label: it.status === "error" ? "Retry" : "Resume", keys: ["Space"], enabled: it.status !== "completed", run: () => resume([it.id]) },
    { icon: "retry", label: "Start over", enabled: it.status === "error" && !it.format && !it.torrentFiles, run: () => restart([it.id]) },
    { icon: "play", label: "Download next", enabled: it.status === "queued", run: () => downloadNext(it) },
    { icon: "open", label: "Download in browser", enabled: it.status === "error", run: () => act("browser", it) },
    { icon: "link", label: "Replace link from clipboard", enabled: it.status === "error" || it.status === "paused", run: () => replaceLink(it) },
    { icon: "link", label: "Copy link", keys: ["C"], run: () => act("copy", it) },
    "-",
    { icon: "trash", label: it.status === "completed" ? "Remove…" : "Cancel download…", keys: ["Del"], danger: true, run: () => askDelete(it) },
  ], above);
}
document.addEventListener("mousedown", (e) => { if (!target(e).closest<HTMLElement>("#menu") && !target(e).closest<HTMLElement>("#limit-btn") && !target(e).closest<HTMLElement>("[data-ins=more]")) $("menu").hidden = true; });
document.addEventListener("contextmenu", (e) => { if (!target(e).closest<HTMLElement>("input, textarea")) e.preventDefault(); });

// ---------- events ----------
// Double-click is read from mousedown's click count: a live row's details
// are replaced every half second, and "dblclick" doesn't fire when the
// element under the first click is gone by the second.
$("rows").addEventListener("mousedown", (e) => {
  const r = target(e).closest<HTMLElement>(".row"), it = r ? byId(Number(r.dataset.id)) : undefined;
  if (!r || !it) return;
  // The row's own button acts on that row only: no selecting, and no focus
  // left behind for Space to press again.
  if (e.button === 0 && target(e).closest(".r-act")) { e.preventDefault(); return; }
  if (e.button === 2 && state.sel.has(it.id)) return; // right-click keeps the selection
  if (e.button !== 0 && e.button !== 2) return;
  if (e.detail === 2 && e.button === 0) { if (it.status === "completed") act("open", it); else toggle(it); return; }
  if (e.shiftKey) e.preventDefault(); // no text selection while ranging
  pick(it.id, e);
  cursor = it.id;
});
// A plain click inside a multi-selection narrows it to that row.
$("rows").addEventListener("click", (e) => {
  const r = target(e).closest<HTMLElement>(".row");
  const button = target(e).closest<HTMLElement>("[data-row]");
  if (r && button) return void act(button.dataset.row!, byId(Number(r.dataset.id)));
  if (r && !e.shiftKey && !e.ctrlKey && !e.metaKey && state.sel.size > 1) select(Number(r.dataset.id), false);
});
$("rows").addEventListener("contextmenu", (e) => {
  const r = target(e).closest<HTMLElement>(".row");
  const it = r ? byId(Number(r.dataset.id)) : undefined;
  if (!it) return;
  e.preventDefault();
  if (!state.sel.has(it.id)) select(it.id, false);
  itemMenu(it, e.clientX, e.clientY);
});
$("list").addEventListener("mousedown", (e) => { if (!target(e).closest<HTMLElement>(".row") && !target(e).closest<HTMLElement>(".empty") && state.sel.size) clearSel(); });
$("inspector").addEventListener("change", async (e) => {
  const input = target(e) as HTMLSelectElement;
  const it = byId(state.selected);
  if (input.id !== "ins-queue" || !it) return;
  try { await invoke("set_queue", { id: it.id, queue: input.value }); }
  catch (error) { toast(String(error), "err"); renderInspector(); }
});
$("inspector").addEventListener("click", (e) => {
  const b = target(e).closest<HTMLElement>("[data-ins]");
  if (!b) return;
  if (b.dataset.ins === "close") { setDetails(false); return; }
  act(b.dataset.ins!, byId(state.selected), b);
});
$("nav").addEventListener("click", (e) => {
  if (target(e).closest<HTMLElement>("[data-toggle]")) { state.typesOpen = !state.typesOpen; render(); return; }
  const b = target(e).closest<HTMLElement>("[data-view]");
  if (b) { state.view = b.dataset.view!; state.search = ""; render(); }
});
$("btn-clear-done").onclick = () => {
  const done = visible().filter((i) => i.status === "completed");
  const kind = state.missingOnly ? "missing" : "completed";
  askDelete(done, `Clear ${done.length === 1 ? `this ${kind} download` : `${done.length} ${kind} downloads`}?`);
};
$("btn-missing").onclick = () => {
  state.missingOnly = !state.missingOnly;
  clearSel(); // a hidden row must not stay selected, or Delete would remove it
};
$("btn-details").onclick = () => setDetails(!showDetails);
$("btn-pause-all").onclick = () => pause(visible().filter(isActive).map((i) => i.id));
$("btn-resume-all").onclick = () => resume(visible().filter((i: Item) => i.status === "paused" || i.status === "error").map((i) => i.id));
document.getElementById("sort-list")?.addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-v]");
  if (!b?.dataset.v) return;
  const v = b.dataset.v as Settings["listSortBy"];
  if (!["date","name","size"].includes(v as string)) return;
  if (settings().listSortBy === v) return;
  void saveSettings({ ...settings(), listSortBy: v });
});
$("btn-add").onclick = $("empty-add").onclick = () => openComposer();
$("btn-palette").onclick = $("btn-search").onclick = () => openPalette();
$("btn-settings").onclick = () => openSettings();
$("empty-ext").onclick = () => openExtensionGuide();
$("w-min").onclick = () => appWindow?.minimize();
$("w-max").onclick = () => appWindow?.toggleMaximize();
$("w-close").onclick = () => appWindow?.close();
if (!appWindow) $("win-ctrls").hidden = true;

async function setLimit(k: number) {
  await saveSettings({ ...settings(), speedLimitKib: k });
  toast(k ? `Speed limited to ${bytes(k * 1024)}/s` : "Speed limit removed", "ok");
}
const limitEntries = (): MenuLine[] => [
  { title: "Speed limit" },
  ...LIMITS.map((k): MenuEntry => ({ label: k ? `${bytes(k * 1024)}/s` : "No limit", checked: k === settings().speedLimitKib, run: () => setLimit(k) })),
  "-",
  { icon: "sliders", label: "Custom…", run: () => openSettings("speed") },
];
$("limit-btn").onclick = (e) => { const r = (e.currentTarget as HTMLElement).getBoundingClientRect(); showMenu(r.left, r.top - 6, limitEntries(), true); };

document.addEventListener("keydown", (e) => {
  const mod = e.ctrlKey || e.metaKey, k = e.key;
  if (mod && k.toLowerCase() === "k") { e.preventDefault(); if (!$("dlg-palette").open) openPalette(); return; }
  if (document.querySelector("dialog[open]") || target(e).closest?.("input, textarea, select")) return;
  const it = state.selected != null ? byId(state.selected) : null;
  if (mod && k.toLowerCase() === "a") { e.preventDefault(); state.sel = new Set(orderIds()); render(); }
  else if (mod && k.toLowerCase() === "n") { e.preventDefault(); openComposer(); }
  else if (mod && k === ",") { e.preventDefault(); openSettings(); }
  else if (mod) return;
  else if (k === "ArrowDown" || k === "j") { e.preventDefault(); move(1, e.shiftKey); }
  else if (k === "ArrowUp" || k === "k") { e.preventDefault(); move(-1, e.shiftKey); }
  else if (k === " ") { e.preventDefault(); if (state.sel.size > 1) bulkToggle(); else toggle(it); }
  else if (k === "Enter" && it) { e.preventDefault(); if (it.status === "completed") act("open", it); else toggle(it); }
  else if ((k === "Delete" || k === "Backspace") && state.sel.size) { e.preventDefault(); askDelete(selectedItems()); }
  else if (k === "o" && it) act("folder", it);
  else if (k === "c" && it) act("copy", it);
  else if (k === "n") openComposer();
  else if (k === "/") { e.preventDefault(); openPalette(); }
  else if (k === "Escape") clearSel();
});
// Space on several rows: pause if any is running, else resume them.
function bulkToggle() {
  const items = selectedItems();
  items.some(isActive) ? pause(items.filter(isActive).map((i) => i.id)) : resume(items.filter((i) => i.status === "paused" || i.status === "error").map((i) => i.id));
}

const firstUrl = (t: string | null | undefined) => (t || "").split(/\s+/).find((s) => /^(https?:\/\/|magnet:\?)\S+$/i.test(s));
document.addEventListener("paste", (e) => {
  if (document.querySelector("dialog[open]") || target(e).closest?.("input, textarea, select")) return;
  const url = firstUrl(e.clipboardData?.getData("text"));
  if (url) openComposer({ url });
});
// The Terminal theme's prompt line: a link, then Enter.
$("term-prompt").addEventListener("submit", (e) => {
  e.preventDefault();
  const text = $("term-input").value.trim();
  if (!text) return;
  $("term-input").value = "";
  openComposer({ url: firstUrl(text) || text });
});
let drag = 0;
document.addEventListener("dragenter", (e) => { if ([...(e.dataTransfer?.types || [])].some((t) => t === "text/uri-list" || t === "text/plain")) { drag++; $("drop").hidden = false; } });
document.addEventListener("dragleave", () => { if (--drag <= 0) { drag = 0; $("drop").hidden = true; } });
document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => {
  e.preventDefault(); drag = 0; $("drop").hidden = true;
  const url = firstUrl(e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain"));
  if (url) openComposer({ url });
});

// ---------- command palette ----------
interface PalItem { label: string; icon?: string; type?: string; status?: Item; sub?: string; keys?: string[]; run: () => void }
type PalLine = PalItem | { title: string };
const pal: { items: PalLine[]; sel: number } = { items: [], sel: 0 };
const selectable = () => pal.items.filter((i): i is PalItem => !("title" in i));
function paletteItems(q: string): PalLine[] {
  q = q.trim().toLowerCase();
  const match = (s: string) => !q || s.toLowerCase().includes(q);
  const out: PalLine[] = [];
  const actions: PalItem[] = [
    { icon: "plus", label: "New download", keys: ["Ctrl", "N"], run: () => openComposer() },
    { icon: "pause", label: "Pause all downloads", run: () => pause(state.items.filter(isActive).map((i) => i.id)) },
    { icon: "play", label: "Resume all downloads", run: () => resume(state.items.filter((i) => i.status === "paused" || i.status === "error").map((i) => i.id)) },
    ...LIMITS.map((k): PalItem => ({ icon: "gauge", label: k ? `Limit speed to ${bytes(k * 1024)}/s` : "Remove speed limit", run: () => setLimit(k) })),
    { icon: "settings", label: "Open settings", keys: ["Ctrl", ","], run: () => openSettings() },
    { icon: "globe", label: "Set up browser extension", run: () => openExtensionGuide() },
  ].filter((a) => match(a.label));
  const views: PalItem[] = [
    ...Object.entries(VIEWS).map(([k, v]): PalItem => ({ icon: v.icon, label: `Go to ${v.name}`, run: () => { state.view = k; render(); } })),
    ...Object.keys(CATS).map((c): PalItem => ({ type: c, label: `Go to ${c}`, run: () => { state.view = c; render(); } })),
  ].filter((a) => match(a.label));
  const dls = state.items.filter((i) => q && (i.filename.toLowerCase().includes(q) || i.url.toLowerCase().includes(q))).slice(0, 8)
    .map((i): PalItem => ({ status: i, label: i.filename, sub: STATUS[i.status], run: () => { state.view = "all"; select(i.id); } }));
  if (dls.length) out.push({ title: "Downloads" }, ...dls);
  if (actions.length) out.push({ title: "Actions" }, ...actions);
  if (views.length && q) out.push({ title: "Navigation" }, ...views);
  else if (!q) out.push({ title: "Navigation" }, ...views.slice(0, 4));
  return out;
}
function renderPalette() {
  const q = $("pal-q").value;
  pal.items = paletteItems(q);
  const sel = selectable();
  pal.sel = Math.min(pal.sel, Math.max(0, sel.length - 1));
  let n = -1;
  $("pal-list").innerHTML = sel.length ? pal.items.map((i) => {
    if ("title" in i) return `<div class="pal-sec">${i.title}</div>`;
    n++;
    const ic = i.status ? statusIcon(i.status) : i.type ? typeIcon(i.type) : icon(i.icon || "file");
    return `<button class="pal-item ${n === pal.sel ? "on" : ""}" data-n="${n}"><span class="pi-ic">${ic}</span><span class="pi-label">${esc(i.label)}${i.sub ? `<span class="pi-sub">${i.sub}</span>` : ""}</span>${i.keys ? `<span class="pi-right">${i.keys.map((k) => `<kbd>${k}</kbd>`).join("")}</span>` : ""}</button>`;
  }).join("") : `<div class="pal-empty">No results for “${esc(q)}”</div>`;
  $("pal-list").querySelector(".pal-item.on")?.scrollIntoView({ block: "nearest" });
}
function openPalette() {
  pal.sel = 0;
  $("pal-q").value = "";
  renderPalette();
  $("dlg-palette").showModal();
  $("pal-q").focus();
}
function runPalette(n: number) {
  const item = selectable()[n];
  if (!item) return;
  $("dlg-palette").close();
  item.run();
}
$("pal-q").addEventListener("input", () => { pal.sel = 0; renderPalette(); });
$("pal-q").addEventListener("keydown", (e) => {
  const count = selectable().length;
  if (e.key === "ArrowDown") { e.preventDefault(); pal.sel = (pal.sel + 1) % Math.max(1, count); renderPalette(); }
  else if (e.key === "ArrowUp") { e.preventDefault(); pal.sel = (pal.sel - 1 + count) % Math.max(1, count); renderPalette(); }
  else if (e.key === "Enter") { e.preventDefault(); runPalette(pal.sel); }
});
$("pal-list").addEventListener("mousemove", (e) => {
  const b = target(e).closest<HTMLElement>(".pal-item");
  if (b && Number(b.dataset.n) !== pal.sel) { pal.sel = Number(b.dataset.n); $("pal-list").querySelectorAll(".pal-item").forEach((x) => x.classList.toggle("on", x === b)); }
});
$("pal-list").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>(".pal-item"); if (b) runPalette(Number(b.dataset.n)); });
$("dlg-palette").addEventListener("click", (e) => { if (e.target === $("dlg-palette")) $("dlg-palette").close(); });

// ---------- composer (new download) ----------
const add: { headers: Header[]; seq: number; timer: number; dirTouched: boolean; dir: string; info: ProbeInfo | null; suggest: string } =
  { headers: [], seq: 0, timer: 0, dirTouched: false, dir: "", info: null, suggest: "" };
interface ComposerInput { url: string; headers?: Header[]; filename?: string | null }
function openComposer(incoming?: ComposerInput) {
  const dlg = $("dlg-add");
  if (dlg.open) return;
  add.headers = incoming?.headers || [];
  add.suggest = incoming?.filename || "";
  add.dirTouched = false;
  add.info = null;
  add.dir = state.settings?.downloadDir || "";
  $("add-url").value = incoming?.url || "";
  warnDuplicate($("add-state"), "");
  $("add-file").hidden = true;
  renderChips();
  setState("idle");
  dlg.showModal();
  $("add-url").focus();
  if (incoming?.url) probe();
  else readClip().then((u) => { if (u && !$("add-url").value) { $("add-url").value = u; $("add-url").select(); probe(); } });
}
// Opt-in: switching back to SwiftDL after copying a download link offers to download it.
let lastClip = localStorage.getItem("lastClip") || "";
window.addEventListener("focus", async () => {
  if (!state.settings?.watchClipboard || $("dlg-add").open || $("dlg-settings").open) return;
  const u = await readClip();
  if (!u || u === lastClip) return;
  const file = /\.(zip|rar|7z|iso|exe|msi|dmg|pkg|deb|rpm|apk|mp4|mkv|mp3|flac|pdf|torrent)(\?|#|$)/i.test(u) || /^magnet:/i.test(u);
  if (!file && !(await invoke("is_media_url", { url: u }).catch(() => false))) return;
  lastClip = u;
  localStorage.setItem("lastClip", u);
  openComposer();
});
const readClip = (): Promise<string | undefined> => (navigator.clipboard?.readText?.() || Promise.resolve("")).then(firstUrl).catch(() => undefined);
function setState(kind: "idle" | "loading" | "error" | "done", msg = "") {
  const el = $("add-state");
  el.className = `comp-state ${kind === "error" ? "err" : ""}`;
  el.innerHTML = kind === "loading" ? `<span class="spinner"></span>Fetching file details…` : kind === "error" ? `${icon("alert")}${esc(msg)}` : kind === "idle" ? `SwiftDL checks the file's name and size before downloading.` : "";
  el.hidden = kind === "done";
  $("add-start").disabled = $("add-later").disabled = kind !== "done";
}
function renderChips() {
  const i = add.info;
  const folder = add.dir.split(/[\\/]/).filter(Boolean).slice(-2).join(" / ") || add.dir;
  $("add-chips").innerHTML = i ? [
    `<span class="chip">${icon("hash")}<span>${i.size != null ? bytes(i.size) : "Unknown size"}</span></span>`,
    `<span class="chip"><i class="dot" style="background:${(CATS[i.category] || CATS.Other).color}"></i><span>${esc(i.category)}</span></span>`,
    i.resumable ? `<span class="chip ok">${icon("bolt")}<span>Up to ${state.settings?.connections || 8} connections</span></span>` : `<span class="chip warn">${icon("info")}<span>Single connection, no resume</span></span>`,
    `<button type="button" class="chip" id="add-folder" title="${esc(add.dir)}">${icon("folder")}<span>${esc(folder)}</span>${icon("chevDown")}</button>`,
  ].join("") : "";
}
async function probe() {
  const url = $("add-url").value.trim();
  warnDuplicate($("add-state"), url);
  if (!/^(https?:\/\/|ftp:\/\/|magnet:\?)\S+/i.test(url)) { add.info = null; $("add-file").hidden = true; renderChips(); if (url) setState("error", "Paste a web link (http://, https:// or ftp://) or a magnet link"); else setState("idle"); return; }
  // A playlist page: choose which videos, and video or audio.
  if (await invoke("is_playlist_url", { url }).catch(() => false)) {
    $("dlg-add").close();
    openPlaylist(url);
    return;
  }
  // A Metalink lists several mirrors of one file: download from all of them.
  if (/\.(meta4|metalink)(\?|#|$)/i.test(url)) {
    try {
      const [name, n] = await invoke("add_metalink", { url });
      $("dlg-add").close();
      showNewDownloads();
      toast(`Downloading ${esc(name)} from ${n} address${n === 1 ? "" : "es"}`, "dl");
    } catch (e) { setState("error", `Couldn't read that Metalink: ${e}`); }
    return;
  }
  const seq = ++add.seq;
  // Video sites need a quality and torrents a file choice: their own window.
  const special = await invoke("is_media_url", { url }).catch(() => false) || await invoke("is_torrent_url", { url, filename: null }).catch(() => false);
  if (special) {
    $("dlg-add").close();
    invoke("open_new_download", { url });
    return;
  }
  setState("loading");
  try {
    const info = await invoke("probe_url", { url, headers: add.headers });
    if (seq !== add.seq) return;
    const suggested = /\.[a-z0-9]{2,5}$/i.test(add.suggest) ? add.suggest.split(/[\\/]/).pop()! : "";
    const name = suggested || info.filename;
    const category = suggested ? catOf(name, settings().categories) : info.category;
    const resolved = suggested ? { ...info, filename: name, category, dir: catDir(settings(), category) } : info;
    add.info = resolved;
    if (!add.dirTouched) add.dir = resolved.dir;
    // A name from the extension (e.g. the video page's title) beats a
    // generic server name like "videoplayback".
    $("add-filename").value = name;
    $("add-tile").innerHTML = ftile(resolved);
    $("add-sub").textContent = host(url);
    $("add-file").hidden = false;
    renderChips();
    setState("done");
  } catch (e) {
    if (seq !== add.seq) return;
    add.info = null; $("add-file").hidden = true; renderChips();
    setState("error", `Couldn't reach that link: ${e}`);
  }
}
// ---------- playlists ----------
type PlEntry = { url: string; title: string; duration: number | null };
const pl = { items: [] as PlEntry[], picked: new Set<string>(), mode: "high" };
const length = (s: number | null) => (s ? (s >= 3600 ? `${Math.floor(s / 3600)}:${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}:${String(Math.floor(s % 60)).padStart(2, "0")}` : `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`) : "");
function renderPlaylist() {
  $("pl-chips").querySelectorAll<HTMLElement>("[data-m]").forEach((c) => c.classList.toggle("on", c.dataset.m === pl.mode));
  $("pl-list").innerHTML = pl.items.map((f) => `<label class="grab-row"><input type="checkbox" data-u="${esc(f.url)}"${pl.picked.has(f.url) ? " checked" : ""}><span class="gn" title="${esc(f.title)}">${esc(f.title)}</span><span class="gh">${length(f.duration)}</span></label>`).join("");
  const n = pl.picked.size;
  $("pl-go").disabled = !n;
  $("pl-go").textContent = n ? `Download ${n} video${n === 1 ? "" : "s"}` : "Download";
  $("pl-all").textContent = pl.items.length && pl.picked.size === pl.items.length ? "Select none" : "Select all";
}
async function openPlaylist(url: string) {
  pl.items = []; pl.picked.clear(); pl.mode = "high";
  $("pl-title").textContent = "";
  $("pl-state").textContent = "Reading the playlist…";
  renderPlaylist();
  $("dlg-playlist").showModal();
  try {
    const info = await invoke("probe_playlist", { url });
    pl.items = info.entries; pl.picked = new Set(info.entries.map((e) => e.url));
    $("pl-title").textContent = info.title;
    $("pl-state").textContent = `${info.entries.length} videos`;
    renderPlaylist();
  } catch (e) { $("pl-state").textContent = `Couldn't read that playlist: ${e}`; }
}
$("pl-x").onclick = () => $("dlg-playlist").close();
$("pl-chips").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-m]"); if (b) { pl.mode = b.dataset.m!; renderPlaylist(); } });
$("pl-list").addEventListener("change", (e) => { const i = target(e) as HTMLInputElement; if (i.dataset.u) { i.checked ? pl.picked.add(i.dataset.u) : pl.picked.delete(i.dataset.u); renderPlaylist(); } });
$("pl-all").onclick = () => { pl.picked = pl.picked.size === pl.items.length ? new Set() : new Set(pl.items.map((e) => e.url)); renderPlaylist(); };
$("pl-go").onclick = async () => {
  const entries = pl.items.filter((e) => pl.picked.has(e.url)).map((e) => ({ url: e.url, title: e.title }));
  const n = await invoke("add_playlist", { entries, mode: pl.mode }).catch(() => 0);
  $("dlg-playlist").close();
  showNewDownloads();
  toast(`Adding ${n} download${n === 1 ? "" : "s"}`, "dl");
};

// ---------- find files on a page ----------
type Found = { url: string; name: string };
const grab = { all: [] as Found[], picked: new Set<string>(), cat: "File", q: "" };
const looksLikeFile = (n: string) => /\.[a-z0-9]{2,5}$/i.test(n) && !/\.(html?|php|aspx?|jsp|js|css|json|xml|map)$/i.test(n);
function grabVisible(): Found[] {
  const query = grab.q.trim().toLowerCase();
  return grab.all.filter((f) => (grab.cat === "File" ? looksLikeFile(f.name) : grab.cat === "All" ? true : looksLikeFile(f.name) && catOf(f.name, state.settings?.categories) === grab.cat)
    && (!query || f.name.toLowerCase().includes(query) || f.url.toLowerCase().includes(query)));
}
function renderGrab() {
  const list = grabVisible();
  const cats = ["File", ...Object.keys(CATS).filter((c) => c !== "Other" && grab.all.some((f) => looksLikeFile(f.name) && catOf(f.name, state.settings?.categories) === c)), "All"];
  $("grab-chips").innerHTML = cats.map((c) => `<button type="button" class="chip${c === grab.cat ? " on" : ""}" data-c="${c}" aria-pressed="${c === grab.cat}"><span>${c === "File" ? "All files" : c === "All" ? "Every link" : c}</span></button>`).join("");
  $("grab-list").innerHTML = list.map((f) => `<label class="grab-row"><input type="checkbox" data-u="${esc(f.url)}"${grab.picked.has(f.url) ? " checked" : ""}><span class="gn" title="${esc(f.url)}">${esc(f.name || f.url)}</span><span class="gh">${esc(host(f.url))}</span></label>`).join("") || `<p class="muted" style="padding:10px 12px">Nothing here.</p>`;
  const n = grab.picked.size;
  if (grab.all.length) $("grab-state").textContent = `${list.length} shown · ${n} selected`;
  $("grab-go").disabled = !n;
  $("grab-go").textContent = n ? `Download ${n} file${n === 1 ? "" : "s"}` : "Download";
  $("grab-all").textContent = list.length && list.every((f) => grab.picked.has(f.url)) ? "Select none" : "Select all";
}
let grabRequest = 0;
async function loadGrab() {
  const request = ++grabRequest;
  const url = $("grab-url").value.trim();
  if (!/^https?:\/\//i.test(url)) return;
  $("grab-state").textContent = "Reading the page…";
  try {
    const found = await invoke("grab_page", { url });
    if (request !== grabRequest) return;
    grab.all = found;
    grab.picked.clear();
    $("grab-state").textContent = grab.all.length ? `${grabVisible().length} files on this page` : "No links found on this page";
    renderGrab();
  } catch (e) { if (request === grabRequest) $("grab-state").textContent = `Couldn't read that page: ${e}`; }
}
$("add-grab").onclick = () => {
  const url = $("add-url").value.trim();
  $("dlg-add").close();
  $("grab-url").value = /^https?:\/\//i.test(url) ? url : "";
  grabRequest++; grab.all = []; grab.picked.clear(); grab.cat = "File"; grab.q = ""; $("grab-filter").value = ""; $("grab-state").textContent = ""; renderGrab();
  $("dlg-grab").showModal();
  $("grab-url").focus();
  if ($("grab-url").value) loadGrab();
};
$("grab-x").onclick = () => $("dlg-grab").close();
$("grab-url").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); loadGrab(); } });
$("grab-url").addEventListener("paste", () => setTimeout(loadGrab, 50));
$("grab-filter").addEventListener("input", () => { grab.q = $("grab-filter").value; renderGrab(); });
$("grab-chips").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-c]"); if (b) { grab.cat = b.dataset.c!; renderGrab(); } });
$("grab-list").addEventListener("change", (e) => { const i = target(e) as HTMLInputElement; if (i.dataset.u) { i.checked ? grab.picked.add(i.dataset.u) : grab.picked.delete(i.dataset.u); renderGrab(); } });
$("grab-all").onclick = () => { const list = grabVisible(); const all = list.every((f) => grab.picked.has(f.url)); list.forEach((f) => (all ? grab.picked.delete(f.url) : grab.picked.add(f.url))); renderGrab(); };
$("grab-go").onclick = async () => {
  const n = await invoke("add_links", { text: [...grab.picked].join("\n") }).catch(() => 0);
  $("dlg-grab").close();
  showNewDownloads();
  toast(`Adding ${n} download${n === 1 ? "" : "s"}`, "dl");
};

// Several links, or a [01-50] pattern: add them all at once.
$("add-url").addEventListener("paste", async (e) => {
  const text = e.clipboardData?.getData("text") || "";
  if (!/\s/.test(text.trim()) && !/\[\d+-\d+\]/.test(text)) return;
  e.preventDefault();
  const n = await invoke("add_links", { text }).catch(() => 0);
  if (!n) return toast("No links found in what you pasted", "err");
  $("dlg-add").close();
  showNewDownloads();
  toast(`Adding ${n} download${n === 1 ? "" : "s"}`, "dl");
});
$("add-url").addEventListener("input", () => { clearTimeout(add.timer); add.timer = window.setTimeout(probe, 400); });
$("add-chips").addEventListener("click", async (e) => {
  if (!target(e).closest<HTMLElement>("#add-folder")) return;
  const dir = await call("pick_folder", { start: add.dir || null });
  if (dir) { add.dir = dir; add.dirTouched = true; renderChips(); }
});
$("add-paste").onclick = async () => { const u = await readClip(); if (u) { $("add-url").value = u; probe(); } else toast("No link on the clipboard"); };
$("add-x").onclick = () => $("dlg-add").close();
$("add-later").onclick = () => submitAdd(false);
$("form-add").addEventListener("submit", (e) => { e.preventDefault(); if (!$("add-start").disabled) submitAdd(true); });
$("dlg-add").addEventListener("keydown", (e) => { if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !$("add-start").disabled) { e.preventDefault(); submitAdd(true); } });
$("dlg-add").addEventListener("close", () => { add.seq++; setTimeout(nextPending, 150); });
async function submitAdd(start: boolean) {
  const filename = $("add-filename").value.trim();
  if (!filename) return;
  const id = await call("add_download", { req: { url: $("add-url").value.trim(), filename, dir: add.dir || settings().downloadDir, headers: add.headers, start } });
  $("dlg-add").close();
  showNewDownloads();
  select(id);
  toast(start ? `Downloading ${esc(filename)}` : `${esc(filename)} added for later`, start ? "dl" : "ok");
}
function nextPending() {
  if ($("dlg-add").open) return;
  const inc = state.pending.shift();
  if (!inc) return;
  const headers: Header[] = [];
  if (inc.cookies) headers.push(["Cookie", inc.cookies]);
  if (inc.referrer) headers.push(["Referer", inc.referrer]);
  if (inc.userAgent) headers.push(["User-Agent", inc.userAgent]);
  openComposer({ url: inc.url, headers, filename: inc.filename });
}

// ---------- settings ----------
// Interface size: the whole window scales (the download windows keep their size).
// The whole page is zoomed by the app: CSS zoom made the layout taller than the
// window, cutting off its bottom when maximized (#29).
const applyScale = (pct?: number) => { invoke("set_zoom", { percent: pct && pct >= 80 && pct <= 160 ? pct : 100 }).catch(() => {}); };
let setScale = 100, setDebridProvider = "realdebrid", setVideoDef = "ask", setSponsor = "off";
function renderSponsor() { $("set-sponsor").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setSponsor)); }
$("set-sponsor").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setSponsor = b.dataset.v!; renderSponsor(); } });
function renderVideoDef() { $("set-videodef").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setVideoDef)); }
$("set-videodef").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setVideoDef = b.dataset.v!; renderVideoDef(); } });
// The local API needs a secret: make one when it is turned on without one.
const apiHint = () => { $("set-api-hint").textContent = `Web remote: http://127.0.0.1:${$("set-api-port").value || 6800}   ·   For tools: /jsonrpc`; };
$("set-api").addEventListener("change", () => {
  if ($("set-api").checked && !$("set-api-secret").value.trim()) {
    $("set-api-secret").value = [...crypto.getRandomValues(new Uint8Array(12))].map((b) => b.toString(16).padStart(2, "0")).join("");
  }
});
$("set-api-port").addEventListener("input", apiHint);
// Picking a row height previews it at once; Cancel puts the saved one back.
let setRows = "normal";
const applyRows = (v: string | undefined) => { $("list").dataset.rows = v || "normal"; };
function renderRows() { $("set-rows").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setRows)); }
$("set-rows").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setRows = b.dataset.v!; renderRows(); applyRows(setRows); } });
function renderScale() { $("set-scale").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", Number(b.dataset.v) === setScale)); }
$("set-scale").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setScale = Number(b.dataset.v); renderScale(); applyScale(setScale); } });
function renderDebridProvider() { $("set-debrid-provider").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setDebridProvider)); }
$("set-debrid-provider").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setDebridProvider = b.dataset.v!; renderDebridProvider(); } });
let setDir = "", setLimitKib = 0, setSeed = "stop", setWhenDone = "nothing", setStartAt = 0;
function renderWhenDoneChoice() {
  $("set-whendone").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setWhenDone));
}
$("set-whendone").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setWhenDone = b.dataset.v!; renderWhenDoneChoice(); } });
// The update check interval, staged in the form until Save.
let setUpdateInterval = 12;
function renderUpdateInterval() {
  const on = $("set-autoupdate").checked;
  $("set-update-interval").querySelectorAll<HTMLButtonElement>("[data-v]").forEach((b) => {
    b.classList.toggle("on", Number(b.dataset.v) === setUpdateInterval);
    b.disabled = !on;
  });
}
$("set-update-interval").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setUpdateInterval = Number(b.dataset.v); renderUpdateInterval(); } });
$("set-autoupdate").addEventListener("change", renderUpdateInterval);
$("set-devchannel").addEventListener("change", () => { update = null; renderUpdate(); setUpdateStatus(`You have ${state.tag}`); });
// "Start at 02:00" means the next 02:00: tonight, or tomorrow if it has passed.
function nextTime(hhmm: string): number {
  const [h, m] = hhmm.split(":").map(Number);
  const d = new Date(); d.setHours(h, m, 0, 0);
  if (d.getTime() <= Date.now()) d.setDate(d.getDate() + 1);
  return d.getTime();
}
function renderStartAt() {
  const on = setStartAt > Date.now();
  $("set-startat").value = on ? new Date(setStartAt).toTimeString().slice(0, 5) : "";
  $("set-startat-hint").textContent = on ? `Downloads wait until ${new Date(setStartAt).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" })}` : "Downloads wait until this time, once";
}
$("set-startat").addEventListener("change", () => { setStartAt = $("set-startat").value ? nextTime($("set-startat").value) : 0; renderStartAt(); });
$("set-startat-clear").addEventListener("click", () => { setStartAt = 0; renderStartAt(); });
function renderSeed() {
  $("set-seed").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setSeed));
}
$("set-seed").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setSeed = b.dataset.v!; renderSeed(); } });
buildPickers();
const savedAppearance = (): Appearance => appearanceOf(settings());
// Picking previews it at once; Cancel puts the saved one back.
let setAppearance: Appearance = { look: "terminal", theme: "system", material: "acrylic" };
onAppearance("set", (key, value) => {
  setAppearance[key] = value;
  renderAppearance("set", setAppearance);
  window.setTheme(setAppearance);
});
const restoreTheme = () => { window.setTheme(savedAppearance()); applyScale(settings().uiScale); applyRows(settings().rowHeight); };
$("dlg-settings").addEventListener("cancel", restoreTheme); // Escape
$("dlg-settings").addEventListener("close", () => { restoreTheme(); applyScale(state.settings?.uiScale); });
function openSettings(tab = "general") {
  const s = settings();
  setAppearance = savedAppearance();
  renderAppearance("set", setAppearance);
  setSeed = s.seedUntil || "stop";
  renderSeed();
  setWhenDone = s.whenDone || "nothing";
  renderWhenDoneChoice();
  $("set-queues").value = Object.entries(s.queues || {}).map(([name, limit]) => `${name} = ${limit}`).join("\n");
  setStartAt = s.startAt || 0;
  $("set-daily-start").value = s.dailyStart || "";
  $("set-daily-end").value = s.dailyEnd || "";
  renderStartAt();
  setDir = s.downloadDir; $("set-dir").textContent = setDir;
  $("set-sort").checked = s.sortIntoCategories;
  setCats = structuredClone(s.categories?.length ? s.categories : defaultCategories());
  $("set-cats-panel").hidden = true;
  renderCats();
  $("set-ask").checked = s.askBeforeDownload;
  $("set-notify").checked = s.notifyOnComplete;
  $("set-clip").checked = s.watchClipboard;
  $("set-extract").checked = s.extractArchives;
  $("set-proxy").value = s.proxy || "";
  $("set-bind").value = s.bindAddress || "";
  $("set-debrid").value = s.debridToken || "";
  setDebridProvider = s.debridProvider || "realdebrid";
  renderDebridProvider();
  setScale = s.uiScale || 100;
  renderScale();
  setRows = s.rowHeight || "normal";
  renderRows();
  setVideoDef = s.videoDefault || "ask";
  $("set-subs").value = s.videoSubtitles || "";
  setSponsor = s.videoSponsorblock || "off";
  renderSponsor();
  $("set-vinfo").checked = s.videoEmbedInfo ?? true;
  renderVideoDef();
  $("set-api").checked = s.apiEnabled;
  $("set-api-port").value = String(s.apiPort || 6800);
  $("set-api-secret").value = s.apiSecret || "";
  $("set-api-lan").checked = s.apiLan;
  apiHint();
  $("set-offer").checked = s.offerExtension;
  $("set-progress-win").checked = s.showProgressWindow;
  $("set-tray").checked = s.closeToTray;
  $("set-start").checked = s.startWithSystem;
  $("set-torrent-links").checked = s.torrentLinks;
  $("set-ignored").value = (s.ignoredTypes || []).join(", ");
  $("set-autoupdate").checked = s.autoUpdateCheck;
  $("set-devchannel").checked = s.includeDevBuilds;
  $("set-debuglog").checked = s.debugLog;
  setUpdateInterval = UPDATE_INTERVALS.includes(s.updateIntervalHours) ? s.updateIntervalHours : 12;
  renderUpdateInterval();
  $("update-check").disabled = checking || installBusy();
  if (checking) setUpdateStatus("Checking…");
  else if (s.skippedUpdateVersion) setUpdateStatus(`${s.skippedUpdateVersion} is skipped. Check for updates to look again.`);
  else if (update) foundStatus(update);
  else setUpdateStatus(`You have ${state.tag || "this version"}`);
  loadIntegration();
  loadTools();
  $("set-conns").value = String(s.connections);
  $("set-concurrent").value = String(s.maxConcurrent);
  setLimitKib = s.speedLimitKib;
  renderLimits();
  $("set-err").textContent = "";
  showTab(tab);
  $("dlg-settings").showModal();
}
// yt-dlp, deno and ffmpeg: what video downloads need, and where they live.
async function loadTools() {
  const t = await call("tools_status").catch(() => null);
  if (!t) return;
  const have = [["yt-dlp", t.ytdlp], ["deno", t.deno], ["ffmpeg", t.ffmpeg]].map(([n, ok]) => `${n}: ${ok ? "ready" : "missing"}`).join(" - ");
  const upd = state.toolUpdates.length ? ` Update available: ${state.toolUpdates.map((u) => `${u.name} ${u.current} → ${u.latest}`).join(", ")}.` : "";
  $("set-tools-info").textContent = `${have}. Saved to ${t.dir}${t.portable ? " (portable)" : ""}.${upd}`;
  const missing = !t.ytdlp || !t.deno || (!t.ffmpeg && t.ffmpegDownloadable);
  $("set-tools-go").hidden = !missing;
  $("set-tools-go").disabled = false;
  $("set-tools-update").hidden = !state.toolUpdates.length;
  $("set-tools-update").disabled = false;
  $("set-tools-check").hidden = !t.ytdlp && !t.deno;
}
// Runs a tools command while showing its progress in a bar.
async function runToolsJob(command: "install_tools" | "update_tools", bar: HTMLElement, noteEl: HTMLElement, buttons: { disabled: boolean }[]) {
  buttons.forEach((b) => (b.disabled = true));
  bar.hidden = false;
  const poll = setInterval(async () => {
    const note = await call("tools_note").catch(() => null);
    if (!note) return;
    noteEl.textContent = note;
    const pct = /(\d+)%/.exec(note);
    bar.querySelector("i")!.style.width = pct ? `${pct[1]}%` : "100%";
  }, 250);
  let ok = false;
  try { await call(command); ok = true; }
  catch (e) { toast(esc(String(e)), "err"); }
  clearInterval(poll);
  bar.hidden = true;
  buttons.forEach((b) => (b.disabled = false));
  return ok;
}
$("set-tools-go").onclick = async () => {
  if (await runToolsJob("install_tools", $("set-tools-bar"), $("set-tools-note"), [$("set-tools-go"), $("set-tools-update")])) toast("Video tools are ready", "ok");
  loadTools();
};
$("set-tools-update").onclick = async () => {
  if (await runToolsJob("update_tools", $("set-tools-bar"), $("set-tools-note"), [$("set-tools-go"), $("set-tools-update")])) {
    state.toolUpdates = [];
    toast("Video tools are up to date", "ok");
  }
  loadTools();
};
function showToolUpdates(list: ToolUpdate[]) {
  const isNew = list.some((u) => !state.toolUpdates.some((o) => o.name === u.name && o.latest === u.latest));
  state.toolUpdates = list;
  if (isNew) toast(`<span class="t-body"><b>Tool update available</b><small>${esc(list.map((u) => `${u.name} ${u.latest}`).join(", "))}. Click to update</small></span>`, "dl", { sticky: true, onClick: () => openSettings("general") });
}
// yt-dlp and deno are checked against their newest releases. `manual` also reports "up to date" and errors.
async function checkToolsUpdate(manual = false) {
  try {
    const list = await invoke("check_tools_update");
    showToolUpdates(list);
    if (manual && !list.length) toast("Video tools are up to date", "ok");
  } catch (e) {
    if (manual) toast(esc(String(e)), "err");
  }
  if ($("dlg-settings").open) loadTools();
}
$("set-tools-check").onclick = async () => {
  const b = $("set-tools-check");
  b.disabled = true; b.textContent = "Checking…";
  await checkToolsUpdate(true);
  b.disabled = false; b.textContent = "Check for tool updates";
};
function renderLimits() {
  $("set-limits").innerHTML = LIMITS.map((k) => `<button type="button" data-k="${k}" class="${k === setLimitKib ? "on" : ""}">${k ? bytes(k * 1024) + "/s" : "Off"}</button>`).join("");
  const c = $("set-limit-custom");
  if (document.activeElement !== c) c.value = LIMITS.includes(setLimitKib) ? "" : String(setLimitKib);
}
$("set-limits").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-k]"); if (b) { setLimitKib = Number(b.dataset.k); renderLimits(); } });
$("set-limit-custom").addEventListener("input", () => { setLimitKib = Math.max(0, Number.parseInt($("set-limit-custom").value, 10) || 0); renderLimits(); });
function showTab(tab: string) {
  $("set-err").textContent = "";
  $("set-nav").querySelectorAll<HTMLElement>("[data-tab]").forEach((b) => b.classList.toggle("on", b.dataset.tab === tab));
  document.querySelectorAll<HTMLElement>("[data-panel]").forEach((p) => (p.hidden = p.dataset.panel !== tab));
  // Browser has nothing to save until the store listing exists. About has the update and log toggles, so it keeps Save/Cancel.
  ($("dlg-settings").querySelector(".set-foot") as HTMLElement).hidden = tab === "browser" && !state.integration?.storeAvailable;
}
$("set-nav").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-tab]"); if (b) showTab(b.dataset.tab!); });
document.querySelectorAll<HTMLElement>(".stepper").forEach((st) => st.addEventListener("click", (e) => {
  const b = target(e).closest<HTMLElement>("[data-d]");
  if (!b) return;
  const input = $(st.dataset.for!);
  input.value = String(Math.min(+input.max, Math.max(+input.min, (+input.value || 0) + Number(b.dataset.d))));
}));
// ---------- Settings → Categories (#30) ----------
// Each category's folder (a name inside the download folder, or a full path)
// and file types. An extension belongs to one category, so typing it into one
// takes it out of the others.
let setCats: Category[] = [];
const parseExts = (v: string) => [...new Set(v.split(/[\s,;]+/).map((e) => e.trim().replace(/^\*?\./, "").toLowerCase()).filter(Boolean))];
function catsSummary() {
  const changed = JSON.stringify(setCats) !== JSON.stringify(defaultCategories());
  $("set-cats-sum").textContent = changed ? "Your own folders and file types" : "Folders and file types for each category";
}
function renderCats() {
  $("set-cats").innerHTML = setCats.map((c, i) => `<div class="cat-row">
    <span class="cat-name"><i style="background:${(CATS[c.name] || CATS.Other).color}"></i>${esc(c.name)}</span>
    <span class="cat-folder"><input class="txt" data-i="${i}" data-f="folder" value="${esc(c.folder)}" placeholder="Download folder" spellcheck="false" autocomplete="off" title="${esc(c.folder)}"><button type="button" class="sq-btn" data-pick="${i}" title="Choose a folder">${icon("folder")}</button></span>
    <input class="txt" data-i="${i}" data-f="ext" value="${esc(c.extensions.join(", "))}" placeholder="None" spellcheck="false" autocomplete="off">
  </div>`).join("");
  catsSummary();
}
$("set-cats-edit").onclick = () => { const p = $("set-cats-panel"); p.hidden = !p.hidden; $("set-cats-edit").textContent = p.hidden ? "Edit…" : "Done"; };
$("set-cats-reset").onclick = () => { setCats = defaultCategories(); renderCats(); };
$("set-cats").addEventListener("input", (e) => {
  const t = target(e) as HTMLInputElement;
  const c = setCats[Number(t.dataset.i)];
  if (!c) return;
  if (t.dataset.f === "folder") { c.folder = t.value; t.title = t.value; }
  else c.extensions = parseExts(t.value);
  catsSummary();
});
// Leaving a file-types box: take its extensions out of the other categories.
$("set-cats").addEventListener("change", (e) => {
  const t = target(e) as HTMLInputElement;
  if (t.dataset.f !== "ext") return;
  const c = setCats[Number(t.dataset.i)];
  const moved: string[] = [];
  for (const o of setCats) {
    if (o === c) continue;
    const keep = o.extensions.filter((x) => !c.extensions.includes(x));
    if (keep.length !== o.extensions.length) { moved.push(`.${o.extensions.filter((x) => !keep.includes(x)).join(", .")} from ${o.name}`); o.extensions = keep; }
  }
  renderCats();
  if (moved.length) toast(`Moved ${moved.join("; ")} to ${c.name}`, "ok");
});
$("set-cats").addEventListener("click", async (e) => {
  const b = target(e).closest<HTMLElement>("[data-pick]");
  if (!b) return;
  const c = setCats[Number(b.dataset.pick)];
  const d = await call("pick_folder", { start: isAbsolute(c.folder) ? c.folder : setDir || null });
  if (d) { c.folder = d; renderCats(); }
});
// ---------- Connect your phone ----------
// A QR code for the web remote, on this PC's network address, with the
// secret in the link so the phone is signed in at once.
async function showPhone() {
  const dlg = $("dlg-phone"), body = $("phone-body");
  const render = (p: PhoneLink) => {
    if (p.state === "ready" && p.qr) {
      body.innerHTML = `<div class="phone-qr">${p.qr}</div>
        <ol><li>Join the same Wi-Fi as this PC.</li><li>Point your phone's camera at the code and open the link.</li><li>Add it to your home screen to come back in one tap.</li></ol>
        <div class="phone-url">${esc(p.url || "")}</div>
        <p class="phone-warn">Anyone who scans this code on your Wi-Fi can control SwiftDL. To stop that, change the secret in Local API below.</p>`;
    } else if (p.state === "restart") {
      body.innerHTML = `<p>SwiftDL needs to restart once to open the connection for your phone. Downloads continue after the restart.</p><button type="button" class="btn primary" id="phone-restart">Restart SwiftDL</button>`;
      $("phone-restart").onclick = () => invoke("restart_app");
    } else if (p.state === "offline") {
      body.innerHTML = `<p>This PC doesn't seem to be on a network right now. Connect it to Wi-Fi or a cable, then try again.</p>`;
    } else {
      body.innerHTML = `<p>Your phone opens a page from SwiftDL over your Wi-Fi: paste a link there and it downloads on this PC, and you can follow and pause downloads.</p>
        <p class="phone-warn">This turns on the Local API for your network, with a long random secret. Only do this on a network you trust: the connection isn't encrypted.</p>
        <button type="button" class="btn primary" id="phone-on">Turn on and show the code</button>`;
      $("phone-on").onclick = async () => {
        const p2 = await invoke("connect_phone");
        const s = (state.settings = (await invoke("get_state")).settings);
        // Keep the open Settings form in step, or saving it would undo this.
        $("set-api").checked = s.apiEnabled;
        $("set-api-lan").checked = s.apiLan;
        $("set-api-secret").value = s.apiSecret;
        render(p2);
      };
    }
  };
  render(await invoke("phone_link"));
  if (!dlg.open) dlg.showModal();
}
$("set-phone").onclick = () => showPhone();

// ---------- Connect an AI assistant (MCP) ----------
// Assistants start SwiftDL's own program with --mcp; it talks to this app
// through the local API. Shows the line to paste for Claude Code, and the
// config for Claude Desktop and other MCP apps.
async function showAi(enable = false) {
  const dlg = $("dlg-ai"), body = $("ai-body");
  const a = await invoke("ai_setup", { enable });
  if (enable) {
    const s = (state.settings = (await invoke("get_state")).settings);
    $("set-api").checked = s.apiEnabled;
    $("set-api-secret").value = s.apiSecret;
  }
  if (a.state === "off") {
    body.innerHTML = `<p>An assistant like Claude can then download links for you ("download this video in 1080p") and tell you how your downloads are going. Downloads run in SwiftDL as usual.</p>
      <p class="phone-warn">This turns on the Local API on this PC only, with a random secret.</p>
      <button type="button" class="btn primary" id="ai-on">Turn on</button>`;
    $("ai-on").onclick = () => showAi(true);
  } else if (a.state === "restart") {
    body.innerHTML = `<p>SwiftDL needs to restart once to open the connection. Downloads continue after the restart.</p><button type="button" class="btn primary" id="ai-restart">Restart SwiftDL</button>`;
    $("ai-restart").onclick = () => invoke("restart_app");
  } else {
    const exe = a.exe;
    const cli = `claude mcp add swiftdl -- "${exe}" --mcp`;
    const json = JSON.stringify({ mcpServers: { swiftdl: { command: exe, args: ["--mcp"] } } }, null, 2);
    body.innerHTML = `<h4>Claude Code</h4><div class="code"><pre>${esc(cli)}</pre><button type="button" class="btn sm" data-copy="cli">Copy</button></div>
      <h4>Claude Desktop and other apps</h4><div class="code"><pre>${esc(json)}</pre><button type="button" class="btn sm" data-copy="json">Copy</button></div>
      <p class="try">In Claude Desktop, add this in Settings → Developer → Edit Config, then restart it. Then try: "Download the latest Ubuntu ISO with SwiftDL."</p>`;
    body.querySelectorAll<HTMLElement>("[data-copy]").forEach((b) => (b.onclick = async () => {
      try { await navigator.clipboard.writeText(b.dataset.copy === "cli" ? cli : json); b.textContent = "Copied"; } catch { toast("Couldn't copy: select the text instead"); }
    }));
  }
  if (!dlg.open) dlg.showModal();
}
$("set-ai").onclick = () => showAi();
$("set-browse").onclick = async () => { const d = await call("pick_folder", { start: setDir || null }); if (d) { setDir = d; $("set-dir").textContent = d; } };
$("set-cancel").onclick = () => { restoreTheme(); $("dlg-settings").close(); };
async function saveSettings(s: Settings) {
  await call("set_settings", { settings: s });
  // The backend tidies some values (categories), so keep its copy.
  try { state.settings = (await invoke("get_state")).settings; } catch { state.settings = s; }
  render();
  window.showLayout(settings().look);
}
$("form-settings").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("set-err").textContent = "";
  if (!!$("set-daily-start").value !== !!$("set-daily-end").value) {
    showTab("speed");
    $("set-err").textContent = "Set both daily window times, or clear both.";
    ($("set-daily-start").value ? $("set-daily-end") : $("set-daily-start")).focus();
    return;
  }
  const queues: Record<string, number> = Object.create(null);
  for (const line of $("set-queues").value.split("\n").map((line: string) => line.trim()).filter(Boolean)) {
    const match = /^(.*?)\s*=\s*(\d+)$/.exec(line);
    const name = match ? match[1].trim() : "";
    if (!match || !name || name.length > 60 || Number(match[2]) < 1 || Number(match[2]) > 10 || Object.hasOwn(queues, name)) {
      showTab("speed");
      $("set-err").textContent = "Use one unique queue per line: name = limit (1–10).";
      $("set-queues").focus();
      return;
    }
    queues[name] = Number(match[2]);
  }
  const clamp = (v: string, lo: number, hi: number, d: number) => Math.min(hi, Math.max(lo, Number.parseInt(v, 10) || d));
  await saveSettings({
    downloadDir: setDir || settings().downloadDir,
    sortIntoCategories: $("set-sort").checked,
    categories: setCats,
    connections: clamp($("set-conns").value, 1, 32, 8),
    maxConcurrent: clamp($("set-concurrent").value, 1, 10, 3),
    queues,
    speedLimitKib: setLimitKib,
    askBeforeDownload: $("set-ask").checked,
    notifyOnComplete: $("set-notify").checked,
    watchClipboard: $("set-clip").checked,
    extractArchives: $("set-extract").checked,
    proxy: $("set-proxy").value.trim(),
    bindAddress: $("set-bind").value.trim(),
    debridProvider: setDebridProvider,
    debridToken: $("set-debrid").value.trim(),
    uiScale: setScale,
    rowHeight: setRows,
    videoDefault: setVideoDef,
    videoSubtitles: $("set-subs").value.trim(),
    videoSponsorblock: setSponsor,
    videoEmbedInfo: $("set-vinfo").checked,
    apiEnabled: $("set-api").checked && !!$("set-api-secret").value.trim(),
    apiPort: clamp($("set-api-port").value, 1024, 65535, 6800),
    apiSecret: $("set-api-secret").value.trim(),
    apiLan: $("set-api-lan").checked && $("set-api-secret").value.trim().length >= 12,
    offerExtension: $("set-offer").checked,
    showProgressWindow: $("set-progress-win").checked,
    closeToTray: $("set-tray").checked,
    startWithSystem: $("set-start").checked,
    torrentLinks: $("set-torrent-links").checked,
    ignoredTypes: parseExts($("set-ignored").value),
    autoUpdateCheck: $("set-autoupdate").checked,
    includeDevBuilds: $("set-devchannel").checked,
    debugLog: $("set-debuglog").checked,
    onboardingDismissed: settings().onboardingDismissed,
    welcomeDone: settings().welcomeDone,
    ...setAppearance,
    seedUntil: setSeed,
    whenDone: setWhenDone,
    startAt: setStartAt,
    dailyStart: $("set-daily-start").value,
    dailyEnd: $("set-daily-end").value,
    updateIntervalHours: setUpdateInterval,
    skippedUpdateVersion: settings().skippedUpdateVersion,
    listSortBy: settings().listSortBy || "date",
  });
  $("dlg-settings").close();
  toast("Settings saved", "ok");
});

// ---------- welcome (first run) ----------
const renderWelcomeTheme = () => renderAppearance("welcome", savedAppearance());
onAppearance("welcome", async (key, value) => {
  const next = { ...savedAppearance(), [key]: value };
  window.setTheme(next);
  await saveSettings({ ...settings(), ...next });
  renderWelcomeTheme();
});
$("welcome-tools-go").onclick = async () => {
  const go = $("welcome-tools-go");
  if (await runToolsJob("install_tools", $("welcome-tools-bar"), $("welcome-tools-note"), [go])) {
    $("welcome-tools-info").textContent = "Video tools are ready.";
    go.hidden = true;
  }
};
// Escape counts as "Get started" too.
$("dlg-welcome").addEventListener("close", () => saveSettings({ ...settings(), welcomeDone: true, torrentLinks: $("welcome-torrent-links").checked }));
async function maybeWelcome() {
  if (settings().welcomeDone) return;
  const t = await call("tools_status").catch(() => null);
  // People updating from an older version who already have everything set up don't need it.
  if (t && t.ytdlp && t.deno && (t.ffmpeg || !t.ffmpegDownloadable)) {
    await saveSettings({ ...settings(), welcomeDone: true });
    return;
  }
  renderWelcomeTheme();
  $("welcome-torrent-links").checked = settings().torrentLinks;
  $("dlg-welcome").showModal();
}

// ---------- updates ----------
$("repo-link").onclick = (e) => { e.preventDefault(); call("open_url", { url: `https://github.com/${state.repo || "SailHighSea/swiftdl"}` }); };
$("open-logs").onclick = () => call("open_log_folder");

// ---------- data ----------
function ingest(items: Item[]) {
  // Torrents (also ones added before this category existed) get their own.
  for (const it of items) if (Array.isArray(it.torrentFiles)) it.category = "Torrents";
  // A download just added would be hidden by the Missing filter.
  if (state.missingOnly && items.some((i) => !byId(i.id))) state.missingOnly = false;
  state.items = items;
  let total = 0;
  for (const it of items) {
    if (it.status !== "downloading") continue;
    const h = state.speedHist.get(it.id) || [];
    h.push(it.speed || 0);
    if (h.length > HISTORY) h.shift();
    state.speedHist.set(it.id, h);
    total += it.speed || 0;
  }
  state.totalHist.push(total);
  if (state.totalHist.length > HISTORY) state.totalHist.shift();
  render();
}
// Updates: checked a few seconds after start, then on the interval from
// Settings. A skipped version stays quiet; the next one shows again.
// Older builds kept the skipped version here; it moves to Settings on boot.
const SKIP_KEY = "swiftdl.skipUpdate";
let update: UpdateInfo | null = null;
// The channel it was found on; installing looks again on the same one.
let updateDev = false;
const UPDATE_INTERVALS = [1, 6, 12, 24];
// The install's phase lives here, not in renderUpdate's arguments, so a
// periodic re-check or a re-render can never wipe an in-progress banner.
type Phase =
  | { kind: "idle" }
  | { kind: "downloading"; downloaded: number; total: number | null }
  | { kind: "verifying" }
  | { kind: "starting" }
  | { kind: "error"; message: string };
let phase: Phase = { kind: "idle" };
let checking = false;
const installBusy = () => phase.kind !== "idle" && phase.kind !== "error";
const notSkipped = () => update?.tag !== (settings().skippedUpdateVersion || "");
function setUpdateStatus(text: string, kind: "" | "ok" | "err" = "") {
  const el = $("update-status");
  el.textContent = text;
  el.className = kind;
}
// The switch in an open Settings window applies to a check at once.
const devChannel = () => ($("dlg-settings").open ? $("set-devchannel").checked : settings().includeDevBuilds);
const foundStatus = (u: UpdateInfo | null) =>
  setUpdateStatus(u ? `${u.tag} is available (you have ${state.tag})` : `You're up to date (${state.tag})`, u ? "" : "ok");
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
async function persistSkippedVersion(version: string) {
  await invoke("set_skipped_update_version", { version });
  if (state.settings) state.settings.skippedUpdateVersion = version;
}
function clearLegacySkipKey() {
  try { localStorage.removeItem(SKIP_KEY); } catch {}
}
// One-time move of the old localStorage skip into Settings, before any
// update check is scheduled. A failed write keeps the key for the next boot.
async function migrateSkippedUpdate() {
  let legacy = "";
  try { legacy = localStorage.getItem(SKIP_KEY) || ""; } catch { return; }
  if (!legacy) return;
  if (settings().skippedUpdateVersion) { clearLegacySkipKey(); return; }
  try {
    await persistSkippedVersion(legacy);
    clearLegacySkipKey();
  } catch {}
}
// The app runs the automatic checks, also while this window is closed.
function applyUpdates(found: Updates) {
  if (found.tools.length) showToolUpdates(found.tools);
  if (!found.checked || checking || installBusy()) return;
  if (phase.kind === "error" && found.app?.tag !== update?.tag) phase = { kind: "idle" };
  update = found.app;
  updateDev = found.includeDev;
  renderUpdate();
}
function renderUpdate() {
  const card = $("update");
  // A busy install keeps its banner even if this version was skipped.
  card.hidden = !update || (!installBusy() && !notSkipped());
  if (card.hidden || !update) return;
  if (phase.kind !== "idle" && phase.kind !== "error") {
    const label =
      phase.kind === "downloading" ? "Downloading the update…"
      : phase.kind === "verifying" ? "Checking the download…"
      : "Installing update. SwiftDL will restart.";
    // The live region only ever carries the phase; the ticking percent goes
    // to its own plain span, so screen readers hear the phase, not the noise.
    card.innerHTML = `<span class="ob-icon">${icon("download")}</span>
      <span class="ob-text"><b>SwiftDL ${esc(update.tag)} is available</b><span class="up-status" aria-live="polite">${esc(label)}</span><span class="up-percent"></span></span>
      <span class="up-progress" role="progressbar" aria-label="Update download" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" hidden></span>`;
    return;
  }
  if (phase.kind === "error") {
    card.innerHTML = `<span class="ob-icon">${icon("download")}</span>
      <span class="ob-text"><b>Update failed</b><span class="up-status" aria-live="polite" title="${esc(phase.message)}">${esc(phase.message)}</span></span>
      <span class="ob-actions"><button class="link-btn" data-notes>Open release page</button><button class="link-btn" data-install>Retry</button><button class="sq-btn" data-skip title="Skip this version">${icon("x")}</button></span>
      <span class="up-progress" hidden></span>`;
    return;
  }
  const install = update.canInstall ? "Install and restart" : update.asset ? "Download" : "Get it";
  card.innerHTML = `<span class="ob-icon">${icon("download")}</span>
    <span class="ob-text"><b>SwiftDL ${esc(update.tag)} is available</b><span class="up-status">You have ${esc(state.tag)}</span></span>
    <span class="ob-actions"><button class="link-btn" data-notes>What's new</button><button class="link-btn" data-install>${install}</button><button class="sq-btn" data-skip title="Skip this version">${icon("x")}</button></span>
    <span class="up-progress" role="progressbar" aria-label="Update download" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" hidden></span>`;
}
function fmtMb(bytes: number) {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
/** The bar inside the update banner; only its value and the percent change here. */
function renderProgress(p: { downloaded: number; total: number | null }) {
  if (phase.kind !== "downloading") return;
  phase.downloaded = p.downloaded;
  if (p.total != null) phase.total = p.total;
  const card = $("update"), bar = card.querySelector(".up-progress") as HTMLElement | null;
  const percentEl = card.querySelector(".up-percent");
  if (!bar) return;
  const total = phase.total;
  bar.hidden = total == null || total === 0;
  if (total != null && total > 0) {
    const percent = Math.min(100, Math.max(0, (p.downloaded / total) * 100));
    bar.style.width = `${percent}%`;
    bar.setAttribute("aria-valuenow", String(Math.round(percent)));
    const of = `${fmtMb(p.downloaded)} of ${fmtMb(total)}`;
    bar.setAttribute("aria-valuetext", of);
    if (percentEl) percentEl.textContent = ` ${Math.round(percent)}%, ${of}`;
  } else if (percentEl) {
    percentEl.textContent = ` ${fmtMb(p.downloaded)}`;
  }
}
async function checkUpdate(source: "auto" | "manual" | "recovery" = "auto") {
  if (checking || installBusy()) return;
  checking = true;
  $("update-check").disabled = true;
  setUpdateStatus("Checking…");
  try {
    if (source === "manual") {
      // Looking again means the skipped version counts no more, even if
      // this check fails or finds nothing newer.
      try {
        if (settings().skippedUpdateVersion) await persistSkippedVersion("");
        clearLegacySkipKey();
      } catch (err) {
        setUpdateStatus(`Couldn't check: ${errText(err)}`, "err");
        return;
      }
      let fresh: UpdateInfo | null;
      try { fresh = await invoke("check_update", { includeDev: (updateDev = devChannel()) }); } catch (err) {
        // An install started meanwhile already owns the banner and status.
        if (!installBusy()) setUpdateStatus(`Couldn't check: ${errText(err)}`, "err");
        return;
      }
      // The install may have started while this check was in flight; its
      // result is stale then, and must not overwrite the busy banner.
      if (installBusy()) return;
      if (phase.kind === "error" && fresh?.tag !== update?.tag) phase = { kind: "idle" };
      update = fresh;
      renderUpdate();
      foundStatus(fresh);
      return;
    }
    let fresh: UpdateInfo | null;
    try { fresh = await invoke("check_update", { includeDev: (updateDev = devChannel()) }); } catch { return; }
    if (installBusy()) return;
    // Automatic checks turned off while this one was in flight: drop it.
    if (source === "auto" && settings().autoUpdateCheck === false) return;
    if (phase.kind === "error" && fresh?.tag !== update?.tag) phase = { kind: "idle" };
    update = fresh;
    renderUpdate();
    if (source === "recovery") foundStatus(fresh);
  } finally {
    checking = false;
    $("update-check").disabled = installBusy();
    // An automatic check doesn't own the Settings status line; put the
    // plain summary back if it left "Checking…" behind.
    if (source === "auto" && $("update-status").textContent === "Checking…") {
      const skipped = settings().skippedUpdateVersion || "";
      setUpdateStatus(skipped ? `Version ${skipped} is skipped. Check for updates to look again.` : `You have ${state.tag}`);
    }
  }
}
$("update-check").addEventListener("click", () => { void checkUpdate("manual"); });
$("update").addEventListener("click", async (e) => {
  const b = (e.target as HTMLElement).closest("button");
  if (!b || !update) return;
  if (b.hasAttribute("data-notes")) invoke("open_url", { url: update.url });
  else if (b.hasAttribute("data-skip")) {
    // A busy install keeps its banner; only an idle or failed one can skip.
    if (installBusy()) return;
    try {
      await persistSkippedVersion(update.tag);
      phase = { kind: "idle" };
      renderUpdate();
    } catch {
      toast("Couldn't skip this version", "err");
    }
  } else if (b.hasAttribute("data-install")) {
    // Without an in-place install the backend only opens the release page;
    // open it here so the banner never claims to be downloading.
    if (!update.canInstall) { invoke("open_url", { url: update.asset || update.url }); return; }
    phase = { kind: "downloading", downloaded: 0, total: update.size || null };
    renderUpdate();
    try {
      await invoke("install_update", { tag: update.tag, includeDev: updateDev });
      phase = { kind: "idle" };
      renderUpdate();
    } catch (err) {
      phase = { kind: "error", message: String(err) };
      renderUpdate();
      // The release may have moved since the banner was shown; the error text
      // stays up, but Retry and the banner must reflect the new release.
      checkUpdate("recovery");
    }
  }
});
// Progress for an in-place update, streamed by the installer download. Tauri
// does not promise the event lands before the invoke reply, so a late event
// must never light the banner up on its own: only an install in flight listens.
listen("update-progress", (e) => {
  const { phase: kind, downloaded, total } = e.payload;
  if (phase.kind !== "downloading" && phase.kind !== "verifying") return;
  if (kind === "downloading") {
    renderProgress({ downloaded, total });
  } else if (kind === "verifying" || kind === "starting") {
    if (phase.kind !== kind) {
      phase = { kind };
      renderUpdate();
    }
  }
}).catch(() => {});
async function boot() {
  hydrate();
  const s = await invoke("get_state");
  state.settings = s.settings;
  window.setTheme(s.settings);
  window.showLayout(s.settings.look);
  applyScale(s.settings.uiScale);
  applyRows(s.settings.rowHeight);
  state.pending = s.pending;
  const info = await invoke("app_info").catch(() => null);
  state.tag = info?.tag ?? ""; state.repo = info?.repo ?? "";
  state.version = s.version;
  $("version").textContent = `Version ${s.version}${info?.tag && info.tag !== `v${s.version}` ? ` (${info.tag})` : ""}`;
  if (info?.logFile) $("log-path").textContent = info.logFile;
  if (/Mac/i.test(navigator.userAgent)) for (const id of ["set-torrent-links", "welcome-torrent-links"]) $(id).closest<HTMLElement>(".set-row")!.hidden = true;
  $("set-start-title").textContent = /Windows/i.test(navigator.userAgent) ? "Start with Windows" : "Start when I sign in";
  ingest(s.items);
  nextPending();
  maybeWelcome();
  loadIntegration();
  void refreshMissing();
  // Every 2 s until a browser connects, so adding the extension shows up at
  // once; after that a slow check is enough. Also on coming back to the window.
  let tick = 0;
  setInterval(() => { if (!state.integration?.lastSeen || ++tick % 8 === 0) loadIntegration(); }, 2000);
  window.addEventListener("focus", () => { loadIntegration(); scheduleRefreshMissing(); });
  await migrateSkippedUpdate();
  await listen("updates", (e) => { applyUpdates(e.payload); });
  applyUpdates(await invoke("get_updates"));
  await listen("downloads", (e) => { ingest(e.payload); });
  // A one-time setting finished (when-done fired, or the queue's start time came).
  await listen("power", (e) => showPower(e.payload));
  await listen("settings", (e) => { window.showLayout(e.payload.look); state.settings = e.payload; renderWhenDone(); if ($("dlg-settings").open) openSettings(); });
  await listen("incoming", () => invoke("get_state").then((s) => { state.pending.push(...s.pending); nextPending(); }));
  setInterval(() => {
    if (!state.items.some((i) => i.status === "downloading")) {
      state.totalHist.push(0);
      if (state.totalHist.length > HISTORY) state.totalHist.shift();
      areaChart($("net-graph"), state.totalHist);
      $("net-spark").textContent = textSpark(state.totalHist);
    }
  }, 500);
  addEventListener("resize", () => render());
}
boot();
