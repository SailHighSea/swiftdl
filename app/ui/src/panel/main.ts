// SwiftDL main window. Talks to the Rust backend through api.ts; opened
// in a normal browser, mock.ts stands in for the backend.

import "./styles.css";
import { invoke, listen, currentWindow, $ } from "../api";
import type { Item, Settings, IntegrationStatus, BrowserStatus, Incoming, ProbeInfo, Header, Status, Commands, UpdateInfo, Updates, ToolUpdate, PhoneLink } from "../api";
import { icon, CATS, catOf, catDir, bytes, speed, dur, when, esc, host, defaultCategories, isAbsolute, slots, partCount, bars } from "./util";
import { warnDuplicate } from "../duplicate";
import type { Category } from "./util";
import { buildPickers, appearanceOf, renderAppearance, onAppearance } from "../appearance";
import type { Appearance } from "../appearance";
import { styledSelect } from "./select";
import { calm, wait, glide, enter, leave, settled, reorder, EASE } from "./motion";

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
/** Sets text only when it differs, so nothing is redrawn for no reason. */
const put = (el: Element | null, text: string) => { if (el && el.textContent !== text) el.textContent = text; };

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
  version: string; tag: string; repo: string;
  toolUpdates: { name: string; current: string; latest: string }[];
  items: Item[]; settings: Settings | null; view: string; search: string; selected: number | null; open: number | null; picked: Set<number>; pending: Incoming[];
  speedHist: Map<number, number[]>; integration: IntegrationStatus | null;
}
const state: State = {
  version: "", tag: "", repo: "", toolUpdates: [],
  items: [], settings: null, view: "all", search: "", selected: null, open: null, picked: new Set<number>(), pending: [],
  speedHist: new Map(), integration: null,
};
const missingIds = new Set<number>();
let missingFetchTimer: number | null = null;

const settings = (): Settings => state.settings as Settings;
interface View { name: string; icon: string; test: (i: Item) => boolean }
const VIEWS: Record<string, View> = {
  all: { name: "All", icon: "inbox", test: () => true },
  active: { name: "In progress", icon: "arrowDown", test: (i) => i.status !== "completed" && i.status !== "error" },
  completed: { name: "Completed", icon: "doneCircle", test: (i) => i.status === "completed" },
  failed: { name: "Failed", icon: "alert", test: (i) => i.status === "error" },
};
const byId = (id: number | null) => state.items.find((i) => i.id === id);
function visible() {
  const v = VIEWS[state.view];
  const q = state.search.trim().toLowerCase();
  return state.items.filter((it) => (v ? v.test(it) : it.category === state.view) &&
    (!q || it.filename.toLowerCase().includes(q) || it.url.toLowerCase().includes(q)));
}
const GROUPS: [Status, string][] = [
  ["downloading", "Downloading"], ["queued", "Waiting"], ["paused", "Paused"], ["error", "Failed"], ["completed", "Completed"],
];
function grouped(list: Item[]) {
  const sort = settings()?.listSortBy || "date";
  return GROUPS.map(([s, title]) => {
    const items = list.filter((i) => i.status === s);
    if (s === "queued") {
      // Waiting downloads are listed in the order they will start.
      const queue = new Map(state.items.map((i, n) => [i.id, n]));
      items.sort((a, b) => (queue.get(a.id) || 0) - (queue.get(b.id) || 0));
    } else {
      items.sort((a, b) => {
        if (sort === "name") {
          const d = a.filename.localeCompare(b.filename, undefined, { sensitivity: "base" });
          if (d) return d;
        } else if (sort === "size") {
          const sa = a.size ?? -1, sb = b.size ?? -1;
          const d = sb - sa;
          if (d) return d;
        } else {
          const ca = (s === "completed" ? (a.completedAt || a.addedAt) : a.addedAt);
          const cb = (s === "completed" ? (b.completedAt || b.addedAt) : b.addedAt);
          const d = cb - ca;
          if (d) return d;
        }
        const d2 = b.addedAt - a.addedAt;
        return d2 || a.id - b.id;
      });
    }
    return { s, title, items };
  }).filter((g) => g.items.length);
}
const orderIds = () => grouped(visible()).flatMap((g) => g.items.map((i) => i.id));

function scheduleRefreshMissing() {
  if (missingFetchTimer != null) window.clearTimeout(missingFetchTimer);
  missingFetchTimer = window.setTimeout(() => { void refreshMissing(); }, 200);
}

async function refreshMissing() {
  try {
    const ids = visible().filter((i) => i.status === "completed").map((i) => i.id);
    if (!ids.length) {
      if (missingIds.size) {
        const prev = new Set(missingIds);
        missingIds.clear();
        for (const id of prev) {
          const el = rowEls.get(id);
          const it = byId(id);
          if (el && it) updateRow(el, it);
        }
      }
      return;
    }
    const existing = await invoke("check_files_exists", { ids });
    const existingSet = new Set(existing);
    const nowMissing = ids.filter((id) => !existingSet.has(id));
    const oldMissing = new Set(missingIds);
    for (const id of existing) if (missingIds.has(id)) missingIds.delete(id);
    for (const id of nowMissing) missingIds.add(id);
    const added = nowMissing.filter((id) => !oldMissing.has(id));
    const removed = [...oldMissing].filter((id) => !missingIds.has(id) && ids.includes(id));
    const changed = [...new Set([...added, ...removed])];
    if (changed.length) {
      for (const id of changed) {
        const el = rowEls.get(id);
        const it = byId(id);
        if (el && it) updateRow(el, it);
      }
    }
  } catch {
    // silent drop
  }
}

// ---------- charts ----------
function areaChart(canvas: HTMLCanvasElement, data: number[]) {
  const dpr = devicePixelRatio || 1, w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  if (canvas.width !== Math.round(w * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
  const ctx = canvas.getContext("2d")!;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const css = getComputedStyle(document.documentElement);
  const accent = css.getPropertyValue("--accent").trim();
  const max = Math.max(1, ...data) * 1.2;
  const pw = w - 1, bottom = 2;
  const yOf = (v: number) => h - bottom - (v / max) * (h - 2 - bottom);
  const n = HISTORY, span = Math.max(Math.min(data.length, n), 12) - 1;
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
  ctx.fillStyle = g; ctx.fill(area);
  ctx.strokeStyle = accent; ctx.lineWidth = 1.5; ctx.stroke(path);
}

// ---------- tabs ----------
const tabs = new Map<string, HTMLButtonElement>();
function buildTabs() {
  const nav = $("nav");
  const add = (view: string, label: string, type = false) => {
    const b = document.createElement("button");
    b.className = `tab ${type ? "type" : ""}`;
    b.dataset.view = view;
    b.innerHTML = `${type ? typeIcon(view) : ""}<span>${label}</span><small class="num"></small>`;
    b.setAttribute("aria-label", label);
    if (type) b.title = label;
    nav.append(b); tabs.set(view, b);
  };
  for (const [k, v] of Object.entries(VIEWS)) add(k, v.name);
  nav.append(document.createElement("hr"));
  for (const name of Object.keys(CATS)) add(name, name, true);
  glide(nav);
  // In a very narrow window the last tabs are off the edge: the wheel reaches them.
  nav.addEventListener("wheel", (e) => { if (!e.deltaX) nav.scrollLeft += e.deltaY; }, { passive: true });
}
const ORDER = () => [...tabs.keys()];
let tab = "all", tabsKey = "";
function renderNav() {
  const count: Record<string, number> = {};
  for (const [k, v] of Object.entries(VIEWS)) count[k] = state.items.filter(v.test).length;
  for (const i of state.items) count[i.category] = (count[i.category] || 0) + 1;
  for (const [view, b] of tabs) {
    put(b.querySelector("small"), count[view] ? String(count[view]) : "");
    const on = view === tab;
    if (b.classList.contains("on") !== on) b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
    // The two catch-all types only take room when there is something in them.
    b.hidden = (view === "Images" || view === "Other") && !count[view] && !on;
  }
  const key = `${tab} ${innerWidth} ${[...tabs].map(([v, b]) => (b.hidden ? "-" : String(count[v] || "").length)).join("")}`;
  if (key !== tabsKey) { tabsKey = key; fitTabs(); }
}
/** When room is short, type tabs give up their counts, then their names, then every tab its count. */
function fitTabs() {
  const nav = $("nav"), over = () => nav.scrollWidth > nav.clientWidth + 1;
  const steps = ["snug", "tight", "tighter"];
  nav.classList.remove(...steps);
  for (const s of steps) if (over()) nav.classList.add(s);
  tabs.get(tab)?.scrollIntoView({ block: "nearest", inline: "nearest" });
}
/** Changing tab is like turning a page: the old list leaves first, then the
 *  new one comes in from the side you went to. */
let turn = 0;
async function turnTo(v: string) {
  if (v === tab) return;
  const my = ++turn, way = ORDER().indexOf(v) > ORDER().indexOf(tab) ? 1 : -1, page = [$("rows"), $("empty")];
  tab = v;
  renderNav();
  if (!calm()) {
    page.forEach((p) => p.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: `translateX(${-14 * way}px)` }], { duration: 100, easing: "ease-in", fill: "forwards" }));
    await wait(100);
    if (my !== turn) return;
  }
  show(v);
  if (!calm()) page.forEach((p) => p.animate([{ opacity: 0, transform: `translateX(${26 * way}px)` }, { opacity: 1, transform: "none" }], { duration: 320, easing: EASE }));
}
/** Shows a tab at once, with nothing moving. */
function show(v: string) {
  turn++;
  [$("rows"), $("empty")].forEach((p) => p.getAnimations().forEach((a) => a.cancel()));
  state.view = tab = v; state.open = state.selected = null; state.picked.clear();
  render(true);
  $("list").scrollTop = 0;
}

// ---------- header ----------
function renderHeader(list: Item[]) {
  const live = state.items.filter((i) => i.status === "downloading"), waiting = state.items.filter((i) => i.status === "queued").length;
  const total = live.reduce((s, i) => s + (i.speed || 0), 0), lim = state.settings?.speedLimitKib || 0;
  put($("sub"), (live.length ? `${live.length} downloading${total > 0 ? ` at ${speed(total)}` : ""}` : waiting ? `${waiting} waiting` : "Nothing is downloading")
    + (lim && live.length ? ` · limited to ${bytes(lim * 1024)}/s` : ""));
  // One button: pause while anything is going, resume otherwise.
  const all = $("btn-all"), going = list.some(isActive), can = going || list.some(canResume);
  all.hidden = !can;
  const label = going ? "Pause all" : "Resume all";
  if (can && all.title !== label) { all.title = label; all.setAttribute("aria-label", label); all.innerHTML = `${icon(going ? "pause" : "play")}<span>${label}</span>`; }

  const items = list.filter((i) => state.picked.has(i.id)), n = items.length, bar = $("bulk-bar");
  bar.classList.toggle("on", n > 0); bar.inert = !n;
  document.body.classList.toggle("picking", n > 0);
  if (n) {
    put($("bulk-count"), `${n} selected`);
    put($("bulk-all"), n === list.length ? "Select none" : "Select all");
    $("bulk-pause").hidden = !items.some(isActive);
    $("bulk-resume").hidden = !items.some(canResume);
    $("bulk-delete").hidden = !items.some((i) => i.status === "completed");
  }
  const cur = settings()?.listSortBy || "date";
  for (const b of $("sort-list").querySelectorAll<HTMLButtonElement>("[data-v]")) {
    const on = b.dataset.v === cur;
    if (b.classList.contains("on") !== on) b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
    if (on && $("btn-sort").dataset.v !== cur) { $("btn-sort").dataset.v = cur; $("btn-sort").innerHTML = `${b.textContent}${icon("chevDown")}`; }
  }
}

// ---------- list ----------
// Rows are made once and then kept: only their text, bars and place change.
interface Row extends HTMLDivElement { key: string; more: string }
const rowEls = new Map<number, Row>(), headEls = new Map<string, HTMLDivElement>();
const ACTION: Record<Status, [string, string, string]> = {
  downloading: ["pause", "Pause", "pause"], queued: ["pause", "Pause", "pause"], paused: ["play", "Resume", "resume"], error: ["retry", "Retry", "resume"], completed: ["folder", "Show in folder", "folder"],
};
const slotCount = (it: Item) => partCount(it, settings()?.connections);
function makeRow(it: Item): Row {
  const el = document.createElement("div") as Row;
  el.dataset.id = String(it.id);
  el.innerHTML = `<div class="top"><button class="hit" type="button"></button><button class="tile" type="button" title="Select"></button>
    <span class="names"><b></b><small class="num"></small></span><span class="end num"><b></b><span></span></span><button class="act" type="button"></button></div>
    <div class="strip"></div><div class="more"><div></div></div>`;
  el.key = el.more = "";
  return el;
}
function describe(it: Item): [string, string, string] {
  const size = it.size != null ? bytes(it.size) : "";
  switch (it.status) {
    case "downloading": {
      const finishing = !!it.size && it.downloaded >= it.size;
      const what = it.note || (finishing ? "Finishing…" : !it.downloaded && !it.speed ? "Connecting…" : it.size ? `${bytes(it.downloaded)} of ${size}` : `${bytes(it.downloaded)} so far`);
      const left = eta(it);
      return [what, it.speed > 0 && !finishing ? speed(it.speed) : "", isFinite(left) && left > 0 ? `${dur(left)} left` : ""];
    }
    case "queued": {
      if (it.note) return [it.note, size, ""];
      const at = settings()?.startAt || 0;
      return [at > Date.now() ? `Starts ${new Date(at).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })}` : `Waiting, number ${queuePos(it)} in line`, size, ""];
    }
    case "paused": return [it.downloaded ? `Paused at ${bytes(it.downloaded)}${size ? ` of ${size}` : ""}` : "Paused", size, ""];
    case "error": return [it.error || "Failed", size, when(it.addedAt)];
    default: return [missingIds.has(it.id) ? "This file was moved or deleted" : it.category, size, when(it.completedAt)];
  }
}
function updateRow(el: Row, it: Item) {
  const open = state.open === it.id, picked = state.picked.has(it.id);
  const text = describe(it);
  const key = [it.status, it.filename, it.category, it.downloaded, it.connections, it.peers, it.seeds, it.queue, it.path, open, picked, state.selected === it.id, missingIds.has(it.id), slotCount(it), ...text].join("|");
  if (el.key === key) return;
  el.key = key;
  const live = it.status === "downloading";
  el.className = `item ${it.status}${open ? " open" : ""}${picked ? " sel" : ""}${state.selected === it.id ? " cur" : ""}${missingIds.has(it.id) && it.status === "completed" ? " missing" : ""}${live && !it.size ? " indet" : ""}`;
  const [top, strip, more] = el.children as unknown as HTMLElement[];
  const [hit, tile, names, end, act] = top.children as unknown as HTMLElement[];
  if (hit.title !== it.filename) { hit.title = it.filename; hit.setAttribute("aria-label", it.filename); tile.setAttribute("aria-label", `Select ${it.filename}`); }
  hit.setAttribute("aria-expanded", String(open));
  tile.setAttribute("aria-pressed", String(picked));
  if (tile.dataset.cat !== it.category) { tile.dataset.cat = it.category; tile.style.setProperty("--c", cat(it).color); tile.innerHTML = icon(cat(it).icon) + icon("check"); }
  put(names.children[0], it.filename); put(names.children[1], text[0]);
  put(end.children[0], text[1]); put(end.children[1], text[2]);
  const [ic, label, name] = ACTION[it.status];
  if (act.dataset.row !== name) { act.dataset.row = name; act.innerHTML = icon(ic); act.title = label; }
  act.setAttribute("aria-label", `${label}: ${it.filename}`);
  if (it.status !== "completed") bars(strip, slots(it, slotCount(it)));
  if (open) updateDetails(el, more.firstElementChild as HTMLElement, it);
}
/** What a row shows once it is opened. Built when first opened, and again only when the facts change. */
function updateDetails(el: Row, box: HTMLElement, it: Item) {
  const queues = Object.keys(settings()?.queues || {});
  const key = [it.status, it.path, it.url, it.error, it.queue, queues.join(), it.verified].join("|");
  if (el.more !== key) {
    el.more = key;
    const dir = it.path.replace(/[\\/][^\\/]*$/, "");
    const fact = (k: string, v: string, id = "") => `<span><small>${k}</small><span${id ? ` data-f="${id}"` : ""}>${v}</span></span>`;
    const main = it.status === "completed" ? ["open", "Open"] : it.status === "error" ? ["resume", "Retry"] : isActive(it) ? ["pause", "Pause"] : ["resume", "Resume"];
    const locked = it.status === "downloading" || it.status === "completed";
    box.innerHTML = `
      <canvas class="graph" hidden></canvas>
      <div class="opts">
        ${it.status === "error" ? `<div class="opt wrap"><span>Problem</span><span class="val err">${esc(it.error || "Failed")}</span></div>` : ""}
        <div class="opt"><span>Saved to</span><button type="button" class="val link" data-ins="folder" title="${esc(it.path)}">${esc(dir)}</button><button type="button" class="act" data-ins="copy-path" title="Copy path" aria-label="Copy path">${icon("copy")}</button></div>
        <div class="opt"><span>Address</span><span class="val" title="${esc(it.url)}">${esc(it.url)}</span><button type="button" class="act" data-ins="copy" title="Copy link (C)" aria-label="Copy link">${icon("copy")}</button></div>
        ${queues.length ? `<div class="opt"><span>Queue</span><select class="queue-select" data-queue aria-label="Download queue" ${locked ? "disabled" : ""}><option value="">Default</option>${queues.map((q) => `<option value="${esc(q)}"${q === it.queue ? " selected" : ""}>${esc(q)}</option>`).join("")}</select></div>` : ""}
      </div>
      <div class="facts num">
        ${it.status === "downloading" ? fact(it.torrentFiles ? "Peers" : "Connections", "", "conns") + fact("Fastest", "", "peak") : ""}
        ${it.status === "completed" ? "" : fact("Pause and resume", it.resumable ? "Yes" : "Not on this server")}
        ${fact("Added", new Date(it.addedAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }))}
        ${it.completedAt ? fact("Finished", new Date(it.completedAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })) : ""}
        ${it.verified ? fact("Checksum", "SHA-256 matches") : ""}
      </div>
      <div class="btns">
        <button type="button" class="btn primary" data-ins="${main[0]}">${main[1]}</button>
        ${it.status === "error" ? `<button type="button" class="btn" data-ins="browser" title="Open the link in your browser, which downloads it with your own session">Download in browser</button>` : ""}
        <button type="button" class="btn" data-ins="folder">Show in folder</button>
        <button type="button" class="btn" data-ins="more">More</button>
        <span class="grow"></span><button type="button" class="btn quiet" data-ins="remove">Remove</button>
      </div>`;
  }
  if (it.status !== "downloading") return;
  put(box.querySelector("[data-f=conns]"), String((it.torrentFiles ? it.peers : it.connections) || "None yet"));
  const hist = state.speedHist.get(it.id) || [], graph = box.querySelector<HTMLCanvasElement>(".graph")!;
  put(box.querySelector("[data-f=peak]"), speed(Math.max(0, ...hist)));
  graph.hidden = hist.length < 4 || !hist.some((v) => v > 0);
  if (!graph.hidden) areaChart(graph, hist);
}
const listOrder = { key: "" };
function renderList(still: boolean) {
  const list = visible(), groups = grouped(list), want: HTMLElement[] = [];
  for (const g of groups) {
    let h = headEls.get(g.s);
    if (!h) {
      h = document.createElement("div"); h.className = "ghead num";
      h.innerHTML = `<span>${g.title}</span><span></span>${g.s === "completed" ? `<button type="button" class="btn quiet" data-clear title="Remove finished downloads from the list (the files stay)">Clear</button>` : ""}`;
      headEls.set(g.s, h);
    }
    put(h.children[1], g.s === "completed" ? `${g.items.length} · ${bytes(g.items.reduce((s, i) => s + (i.size || 0), 0))}` : String(g.items.length));
    want.push(h);
    for (const it of g.items) {
      let el = rowEls.get(it.id);
      if (!el) { el = makeRow(it); rowEls.set(it.id, el); }
      updateRow(el, it);
      want.push(el);
    }
  }
  const key = groups.map((g) => `${g.s}:${g.items.map((i) => i.id).join()}`).join(";");
  if (key !== listOrder.key || still) { listOrder.key = key; reorder($("rows"), want, still || calm()); }
  for (const id of rowEls.keys()) if (!byId(id)) rowEls.delete(id);

  const none = !list.length;
  $("empty").hidden = !none;
  if (none) {
    const q = state.search.trim(), first = !q && !state.items.length;
    put($("empty-title"), q ? "No results" : first ? "No downloads yet" : "Nothing here");
    put($("empty-text"), q ? `Nothing matches “${q}”.` : first ? "Paste a link, drop one onto this window, or start a download in your browser." : "Downloads that belong here will show up on their own.");
    $("empty-actions").hidden = !first;
  }
  scheduleRefreshMissing();
  return list;
}
function toggleOpen(id: number) { state.open = state.open === id ? null : id; render(); }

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

function render(still = false) {
  const has = new Set(state.items.map((i) => i.id));
  if (state.selected != null && !has.has(state.selected)) state.selected = null;
  if (state.open != null && !has.has(state.open)) state.open = null;
  for (const id of [...state.picked]) if (!has.has(id)) state.picked.delete(id);
  const list = renderList(still);
  renderNav();
  renderHeader(list);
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
  put($("power-title"), `${p.action === "sleep" ? "Going to sleep" : "Shutting down"} in ${p.left} second${p.left === 1 ? "" : "s"}`);
  if (!dlg.open) { dlg.returnValue = ""; dlg.showModal(); }
}
// Closed by hand (the button, Enter or Escape), it means cancel.
$("dlg-power").addEventListener("close", () => { if ($("dlg-power").returnValue !== "over") { void invoke("cancel_power"); toast("Cancelled. Your computer stays on.", "ok"); } });

// ---------- toasts ----------
type ToastKind = "info" | "ok" | "err" | "dl";
interface ToastButton { label: string; run: () => void }
function pushToast(el: HTMLElement, ms: number) {
  $("toasts").append(el);
  const close = () => { if (el.classList.contains("out")) return; el.classList.add("out"); setTimeout(() => el.remove(), calm() ? 0 : 200); };
  setTimeout(close, ms);
  el.addEventListener("click", (e) => { if (target(e).closest("button")) close(); });
  while ($("toasts").children.length > 3) $("toasts").firstElementChild?.remove();
}
function toast(msg: string, kind: ToastKind = "info", button?: ToastButton) {
  const el = document.createElement("div");
  el.className = "toast";
  const ic = kind === "ok" ? "check" : kind === "err" ? "alert" : kind === "dl" ? "download" : "info";
  el.innerHTML = `<span class="t-ic ${kind}">${icon(ic)}</span><span class="t-text">${msg}</span>${button ? `<button type="button" class="btn">${button.label}</button>` : ""}`;
  if (button) el.querySelector("button")!.onclick = button.run;
  pushToast(el, button ? UNDO_MS : 3200);
}
/** A download finished while you are looking at the app: the file, and what to do with it. */
function finishedToast(it: Item) {
  $("toasts").querySelector(".rich")?.remove();
  const el = document.createElement("div"), took = activeMs.get(it.id) || 0;
  el.className = "toast rich";
  el.innerHTML = `<span class="tile" style="--c:${cat(it).color}">${icon(cat(it).icon)}<span class="badge">${icon("check")}</span></span>
    <span class="names"><b title="${esc(it.filename)}">${esc(it.filename)}</b><small class="num">Finished · ${bytes(it.size)}${took >= 1000 ? ` in ${dur(took / 1000)}` : ""}</small></span>
    <button type="button" class="act" title="Show in folder" aria-label="Show in folder">${icon("folder")}</button><button type="button" class="btn">Open</button>`;
  el.querySelector<HTMLElement>(".act")!.onclick = () => act("folder", it);
  el.querySelector<HTMLElement>(".btn")!.onclick = () => act("open", it);
  pushToast(el, 6000);
}
/** invoke(), with any error shown as a toast. */
async function call<K extends keyof Commands>(cmd: K, ...args: Commands[K][0] extends void ? [] : [Commands[K][0]]): Promise<Commands[K][1]> {
  try { return await invoke(cmd, ...args); } catch (e) { toast(esc(String(e)), "err"); throw e; }
}

// ---------- actions ----------
const canResume = (i: Item) => i.status === "paused" || i.status === "error";
const resume = (ids: number[]) => { if (ids.length) call("resume", { ids }); };
const restart = (ids: number[]) => { if (ids.length) call("restart", { ids }); };
const pause = (ids: number[]) => { if (ids.length) call("pause", { ids }); };
const copy = (text: string, msg: string) => navigator.clipboard.writeText(text).then(() => toast(msg, "ok"));
function toggle(it: Item | null | undefined) {
  if (!it || it.status === "completed") return;
  if (isActive(it)) pause([it.id]); else resume([it.id]);
}
// Removing can be undone: the rows go at once and running ones pause, but the
// app is only told to forget them when the note with Undo is gone.
const UNDO_MS = 6000;
const removing = new Set<number>(), revive = new Set<number>(), unsaved = new Set<() => void>();
function remove(items: Item[]) {
  if (!items.length) return;
  const ids = items.map((i) => i.id), live = items.filter(isActive).map((i) => i.id);
  pause(live);
  ids.forEach((id) => { removing.add(id); revive.delete(id); state.picked.delete(id); });
  state.items = state.items.filter((i) => !removing.has(i.id));
  render();
  let open = true;
  const commit = () => {
    if (!open) return;
    open = false; unsaved.delete(commit);
    invoke("remove", { ids, deleteFiles: false }).catch((e) => { ids.forEach((id) => removing.delete(id)); toast(esc(String(e)), "err"); });
  };
  const timer = setTimeout(commit, UNDO_MS);
  unsaved.add(commit);
  toast(items.length === 1 ? `Removed ${esc(items[0].filename)}` : `Removed ${items.length} downloads`, "ok", {
    label: "Undo",
    run: async () => {
      if (!open) return;
      open = false; clearTimeout(timer); unsaved.delete(commit);
      ids.forEach((id) => removing.delete(id));
      // Pausing can take a moment, so these start again once they have stopped (see ingest).
      live.forEach((id) => revive.add(id));
      ingest((await invoke("get_state")).items);
    },
  });
}
addEventListener("pagehide", () => [...unsaved].forEach((commit) => commit()));
/** Deleting the files themselves can't be undone, so this asks first. */
function askDelete(items: Item[]) {
  if (!items.length) return;
  const dlg = $("dlg-delete"), files = items.filter((i) => i.status === "completed").length, rest = items.length - files;
  put($("del-title"), files === 1 ? "Delete this file?" : `Delete ${files} files?`);
  put($("del-text"), `${items.length === 1 ? `“${items[0].filename}” will be deleted from your computer` : `${files === 1 ? "The file" : "The files"} will be deleted from your computer`} and removed from SwiftDL.${rest ? ` ${rest} unfinished download${rest === 1 ? "" : "s"} will be cancelled too.` : ""} This can't be undone.`);
  put($("del-ok"), files === 1 ? "Delete file" : `Delete ${files} files`);
  dlg.returnValue = "";
  dlg.onclose = () => {
    if (dlg.returnValue !== "ok") return;
    call("remove", { ids: items.map((i) => i.id), deleteFiles: true });
    state.picked.clear();
    toast(items.length === 1 ? "File deleted" : `Deleted ${items.length} downloads`, "ok");
  };
  dlg.showModal();
}
// The downloads an action applies to: the ticked ones on screen (what the bar
// counts), otherwise the current one.
const chosen = (): Item[] => (state.picked.size ? visible().filter((i) => state.picked.has(i.id)) : state.items.filter((i) => i.id === state.selected));
function manyMenu(items: Item[], x: number, y: number) {
  const ids = items.map((i) => i.id);
  showMenu(x, y, [
    { title: `${items.length} downloads selected` },
    { icon: "pause", label: `Pause ${items.length}`, run: () => pause(ids) },
    { icon: "play", label: `Resume ${items.length}`, run: () => resume(ids) },
    "-",
    { icon: "x", label: `Remove ${items.length}`, keys: ["Del"], run: () => remove(items) },
    { icon: "trash", label: "Delete files…", danger: true, enabled: items.some((i) => i.status === "completed"), run: () => askDelete(items) },
  ]);
}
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
    case "remove": return remove([it]);
    case "more": { const r = anchor!.getBoundingClientRect(); return itemMenu(it, r.left, r.top - 8, true); }
  }
}
/** Makes a download the current one, for the keyboard. */
function select(id: number | null, focus = false) {
  state.selected = id;
  render();
  if (id == null) return;
  const el = rowEls.get(id);
  if (focus) el?.querySelector<HTMLElement>(".hit")?.focus({ preventScroll: true });
  el?.scrollIntoView({ block: "nearest" });
}
/** Brings a download into view, whatever is being shown now. */
function reveal(id: number) {
  const it = byId(id);
  if (!it) return;
  if (state.search) { state.search = $("q").value = ""; }
  if (!VIEWS[state.view]?.test(it)) show("all"); else render(true);
  select(id);
}
function move(d: number) {
  const ids = orderIds();
  if (!ids.length) return;
  const i = state.selected == null ? -1 : ids.indexOf(state.selected);
  select(ids[i < 0 ? (d > 0 ? 0 : ids.length - 1) : Math.max(0, Math.min(ids.length - 1, i + d))], true);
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
    { icon: "check", label: state.picked.has(it.id) ? "Unselect" : "Select", run: () => { if (state.picked.has(it.id)) state.picked.delete(it.id); else state.picked.add(it.id); render(); } },
    { icon: "x", label: "Remove", keys: ["Del"], run: () => remove([it]) },
    { icon: "trash", label: "Delete file…", danger: true, enabled: it.status === "completed", run: () => askDelete([it]) },
  ], above);
}
document.addEventListener("mousedown", (e) => { if (!target(e).closest<HTMLElement>("#menu") && !target(e).closest<HTMLElement>("[data-ins=more], #btn-sort")) $("menu").hidden = true; });
document.addEventListener("contextmenu", (e) => { if (!target(e).closest<HTMLElement>("input, textarea")) e.preventDefault(); });

// ---------- events ----------
let before: number | null = null; // what was open before a click, for a double click
$("rows").addEventListener("click", (e) => {
  if (target(e).closest("[data-clear]")) return remove(visible().filter((i) => i.status === "completed"));
  const row = target(e).closest<HTMLElement>(".item"), it = row ? byId(Number(row.dataset.id)) : undefined;
  if (!it) return;
  const ins = target(e).closest<HTMLElement>("[data-ins]");
  if (ins) return act(ins.dataset.ins!, it, ins);
  const quick = target(e).closest<HTMLElement>("[data-row]");
  if (quick) return act(quick.dataset.row!, it);
  // Shift+click takes everything in between.
  if (e.shiftKey && state.selected != null) {
    const ids = orderIds(), a = ids.indexOf(state.selected), b = ids.indexOf(it.id);
    if (a >= 0 && b >= 0) { state.picked = new Set(ids.slice(Math.min(a, b), Math.max(a, b) + 1)); return render(); }
  }
  const tile = target(e).closest(".tile"), mod = e.ctrlKey || e.metaKey;
  if (!tile && !target(e).closest(".hit")) return;
  // The icon ticks a download; so does the whole row while others are ticked.
  if (tile || mod || state.picked.size) {
    if (mod && !state.picked.size && state.selected != null && state.selected !== it.id) state.picked.add(state.selected);
    if (state.picked.has(it.id)) state.picked.delete(it.id); else state.picked.add(it.id);
    state.selected = it.id;
    return render();
  }
  state.selected = it.id;
  if (e.detail === 2) { state.open = before; render(); if (it.status === "completed") act("open", it); else toggle(it); return; }
  before = state.open;
  toggleOpen(it.id);
});
$("rows").addEventListener("change", async (e) => {
  const input = target(e) as HTMLSelectElement, it = byId(Number(input.closest<HTMLElement>(".item")?.dataset.id));
  if (!("queue" in input.dataset) || !it) return;
  try { await invoke("set_queue", { id: it.id, queue: input.value }); }
  catch (error) { toast(esc(String(error)), "err"); input.value = it.queue; }
});
$("rows").addEventListener("contextmenu", (e) => {
  const r = target(e).closest<HTMLElement>(".item"), it = r ? byId(Number(r.dataset.id)) : undefined;
  if (!it) return;
  e.preventDefault();
  if (state.picked.size > 1 && state.picked.has(it.id)) manyMenu(chosen(), e.clientX, e.clientY); else itemMenu(it, e.clientX, e.clientY);
});
$("list").addEventListener("mousedown", (e) => { if (!target(e).closest(".item, .ghead, .empty, .onboard") && (state.selected != null || state.open != null)) { state.selected = state.open = null; render(); } });
$("nav").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-view]"); if (b) void turnTo(b.dataset.view!); });
$("btn-all").onclick = () => {
  const list = visible(), going = list.filter(isActive);
  if (going.length) pause(going.map((i) => i.id)); else resume(list.filter(canResume).map((i) => i.id));
};
const unpick = () => { state.picked.clear(); render(); };
$("bulk-done").onclick = unpick;
$("bulk-all").onclick = () => { const ids = orderIds(); state.picked = ids.every((id) => state.picked.has(id)) ? new Set() : new Set(ids); render(); };
$("bulk-pause").onclick = () => { pause(chosen().filter(isActive).map((i) => i.id)); unpick(); };
$("bulk-resume").onclick = () => { resume(chosen().filter(canResume).map((i) => i.id)); unpick(); };
$("bulk-remove").onclick = () => remove(chosen());
$("bulk-delete").onclick = () => askDelete(chosen());
const sortBy = (v: string) => { if (["date", "name", "size"].includes(v) && settings().listSortBy !== v) void saveSettings({ ...settings(), listSortBy: v as Settings["listSortBy"] }); };
$("sort-list").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) sortBy(b.dataset.v!); });
$("btn-sort").onclick = () => {
  const r = $("btn-sort").getBoundingClientRect();
  showMenu(r.right - 220, r.bottom + 6, [{ title: "Sort by" }, ...["name", "date", "size"].map((v): MenuEntry => ({ label: v[0].toUpperCase() + v.slice(1), checked: v === (settings().listSortBy || "date"), run: () => sortBy(v) }))]);
};
$("q").addEventListener("input", () => { state.search = $("q").value; render(); });
$("q").addEventListener("keydown", (e) => {
  if (e.key === "Escape") { e.preventDefault(); if ($("q").value) { $("q").value = state.search = ""; render(); } else $("q").blur(); }
  else if (e.key === "ArrowDown" || e.key === "Enter") { e.preventDefault(); state.selected = null; move(1); }
});
$("btn-add").onclick = () => openComposer();
$("empty-add").onclick = () => openComposer(undefined, $("empty-add"));
$("btn-palette").onclick = () => openPalette();
$("btn-settings").onclick = () => openSettings();
$("empty-ext").onclick = () => openExtensionGuide();
$("w-min").onclick = () => appWindow?.minimize();
$("w-max").onclick = () => appWindow?.toggleMaximize();
$("w-close").onclick = () => appWindow?.close();
if (!appWindow) $("win-ctrls").hidden = true;
// Escape puts a window back where it came from, like its close button.
for (const [id, close] of [["dlg-add", () => leave($("dlg-add"))], ["dlg-settings", () => closeSettings()], ["dlg-grab", () => leave($("dlg-grab"))], ["dlg-playlist", () => leave($("dlg-playlist"))]] as [string, () => void][])
  $(id).addEventListener("cancel", (e) => { if (e.target === $(id)) { e.preventDefault(); close(); } });

async function setLimit(k: number) {
  await saveSettings({ ...settings(), speedLimitKib: k });
  toast(k ? `Speed limited to ${bytes(k * 1024)}/s` : "Speed limit removed", "ok");
}

document.addEventListener("keydown", (e) => {
  const mod = e.ctrlKey || e.metaKey, k = e.key;
  if (mod && k.toLowerCase() === "k") { e.preventDefault(); if (!document.querySelector("dialog[open]")) openPalette(); return; }
  if (document.querySelector("dialog[open]") || target(e).closest?.("input, textarea, select")) return;
  // Space and Enter press the button that has the focus.
  if ((k === " " || k === "Enter") && target(e).closest?.("button") && !target(e).matches(".hit")) return;
  const it = byId(state.selected);
  if (mod && k.toLowerCase() === "n") { e.preventDefault(); openComposer(); }
  else if (mod && k.toLowerCase() === "f") { e.preventDefault(); $("q").select(); }
  else if (mod && k === ",") { e.preventDefault(); openSettings(); }
  else if (mod && k.toLowerCase() === "a") { e.preventDefault(); state.picked = new Set(orderIds()); render(); }
  else if (mod) return;
  else if (k === "ArrowDown" || k === "j") { e.preventDefault(); move(1); }
  else if (k === "ArrowUp" || k === "k") { e.preventDefault(); move(-1); }
  else if ((k === "ArrowRight" || k === "ArrowLeft") && it) { e.preventDefault(); if ((k === "ArrowRight") !== (state.open === it.id)) toggleOpen(it.id); }
  else if (k === " ") { e.preventDefault(); toggle(it); }
  else if (k === "Enter" && it) { e.preventDefault(); if (it.status === "completed") act("open", it); else toggle(it); }
  else if (k === "Delete" || k === "Backspace") { e.preventDefault(); const items = chosen(); if (e.shiftKey && items.some((i) => i.status === "completed")) askDelete(items); else remove(items); }
  else if (k === "o" && it) act("folder", it);
  else if (k === "c" && it) act("copy", it);
  else if (k === "n") { e.preventDefault(); openComposer(); }
  else if (k === "/") { e.preventDefault(); $("q").focus(); }
  else if (k === "Escape") {
    if (!$("menu").hidden) $("menu").hidden = true;
    else if (state.picked.size) unpick();
    else { state.selected = state.open = null; render(); }
  }
});

const firstUrl = (t: string | null | undefined) => (t || "").split(/\s+/).find((s) => /^(https?:\/\/|magnet:\?)\S+$/i.test(s));
function expandPastedLinks(text: string): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const push = (u: string) => { if (!seen.has(u)) { seen.add(u); out.push(u); } };
  for (const raw of (text || "").split(/\s+/)) {
    const token = raw.trim();
    if (!/^(https?:\/\/|ftp:\/\/|magnet:\?)\S+/i.test(token)) continue;
    // Brackets in a magnet link are part of its name, not a pattern.
    const m = /^magnet:/i.test(token) ? null : token.match(/\[(\d+)-(\d+)\]/);
    if (m) {
      const a = Number(m[1]), b = Number(m[2]), width = m[1].length;
      if (Number.isFinite(a) && Number.isFinite(b) && b >= a && b - a < 500) {
        for (let i = a; i <= b; i++) push(token.replace(m[0], String(i).padStart(width, "0")));
        continue;
      }
    }
    push(token);
  }
  return out;
}
function urlDisplayName(url: string): string {
  try {
    const seg = decodeURIComponent(new URL(url).pathname.split("/").filter(Boolean).pop() || "");
    if (seg) return seg;
  } catch {}
  return url;
}
document.addEventListener("paste", (e) => {
  if (document.querySelector("dialog[open]") || target(e).closest?.("input, textarea, select")) return;
  const text = e.clipboardData?.getData("text") || "";
  const many = expandPastedLinks(text);
  if (many.length > 1 || (many.length === 1 && /\[\d+-\d+\]/.test(text))) {
    e.preventDefault();
    openLinkReview(many);
    return;
  }
  const url = firstUrl(text);
  if (url) openComposer({ url });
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
    ...Object.entries(VIEWS).map(([k, v]): PalItem => ({ icon: v.icon, label: `Go to ${v.name}`, run: () => show(k) })),
    ...Object.keys(CATS).map((c): PalItem => ({ type: c, label: `Go to ${c}`, run: () => show(c) })),
  ].filter((a) => match(a.label));
  const dls = state.items.filter((i) => q && (i.filename.toLowerCase().includes(q) || i.url.toLowerCase().includes(q))).slice(0, 8)
    .map((i): PalItem => ({ status: i, label: i.filename, sub: STATUS[i.status], run: () => { reveal(i.id); if (state.open !== i.id) toggleOpen(i.id); } }));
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
function openComposer(incoming?: ComposerInput, from: HTMLElement = $("btn-add")) {
  const dlg = $("dlg-add");
  if (dlg.open) return;
  add.headers = incoming?.headers || [];
  add.suggest = incoming?.filename || "";
  $("add-url").value = incoming?.url || "";
  warnDuplicate($("add-state"), "");
  for (const id of ["add-mirrors", "add-sum"]) { $(id).value = ""; $(id).classList.remove("bad"); }
  add.dirTouched = false;
  more(false);
  setInfo(null);
  setState("idle");
  enter(dlg, from);
  $("add-url").focus({ preventScroll: true });
  if (incoming?.url) probe();
  else readClip().then((u) => { if (u && dlg.open && !$("add-url").value) { $("add-url").value = u; $("add-url").select(); probe(); } });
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
  el.innerHTML = kind === "loading" ? `<span class="spinner"></span>Checking the file…` : kind === "error" ? `${icon("alert")}<span>${esc(msg)}</span>` : kind === "idle" ? "You'll see the file's name and size before anything downloads." : "";
  el.hidden = kind === "done";
  $("add-start").disabled = $("add-later").disabled = kind !== "done";
  $("add-paste").hidden = !!$("add-url").value;
}
/** The file about to be downloaded, with what you may want to change first. */
function setInfo(info: ProbeInfo | null) {
  add.info = info;
  const box = $("add-file");
  box.classList.toggle("on", !!info); box.inert = !info;
  if (!info) return;
  $("add-filename").value = info.filename;
  $("add-type").value = info.category;
  put($("add-sub"), [info.size != null ? bytes(info.size) : "Unknown size", host($("add-url").value), info.resumable ? "can pause and resume" : "can't pause and resume"].filter(Boolean).join(" · "));
  if (!add.dirTouched) setAddDir(info.dir);
  setAddType(info.category);
}
const setAddDir = (dir: string) => { add.dir = dir; put($("add-dir"), dir); $("add-dir").title = dir; };
const setAddType = (name: string) => { const c = CATS[name] || CATS.Other; $("add-tile").style.setProperty("--c", c.color); $("add-tile").innerHTML = icon(c.icon); };
function more(on: boolean) { $("add-extra").classList.toggle("on", on); $("add-extra").inert = !on; $("add-more").setAttribute("aria-expanded", String(on)); }
$("add-type").innerHTML = Object.keys(CATS).map((c) => `<option>${c}</option>`).join("");
styledSelect($("add-type"));
$("add-type").addEventListener("change", () => { const c = $("add-type").value; setAddType(c); if (!add.dirTouched) setAddDir(catDir(settings(), c)); });
$("add-more").onclick = () => more(!$("add-extra").classList.contains("on"));
for (const id of ["add-mirrors", "add-sum"]) $(id).addEventListener("input", () => $(id).classList.remove("bad"));
async function probe() {
  const url = $("add-url").value.trim();
  warnDuplicate($("add-state"), url);
  setInfo(null);
  if (!/^(https?:\/\/|ftp:\/\/|magnet:\?)\S+/i.test(url)) { add.seq++; if (url) setState("error", "Paste a web link (http://, https:// or ftp://) or a magnet link"); else setState("idle"); return; }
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
      if (state.view !== "all" && state.view !== "active") show("all");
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
    // A name from the extension (e.g. the video page's title) beats a
    // generic server name like "videoplayback".
    await settled($("dlg-add"));
    if (seq !== add.seq) return;
    setInfo(resolved);
    setState("done");
  } catch (e) {
    if (seq !== add.seq) return;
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
  enter($("dlg-playlist"));
  try {
    const info = await invoke("probe_playlist", { url });
    pl.items = info.entries; pl.picked = new Set(info.entries.map((e) => e.url));
    $("pl-title").textContent = info.title;
    $("pl-state").textContent = `${info.entries.length} videos`;
    renderPlaylist();
  } catch (e) { $("pl-state").textContent = `Couldn't read that playlist: ${e}`; }
}
$("pl-x").onclick = () => leave($("dlg-playlist"));
$("pl-chips").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-m]"); if (b) { pl.mode = b.dataset.m!; renderPlaylist(); } });
$("pl-list").addEventListener("change", (e) => { const i = target(e) as HTMLInputElement; if (i.dataset.u) { i.checked ? pl.picked.add(i.dataset.u) : pl.picked.delete(i.dataset.u); renderPlaylist(); } });
$("pl-all").onclick = () => { pl.picked = pl.picked.size === pl.items.length ? new Set() : new Set(pl.items.map((e) => e.url)); renderPlaylist(); };
$("pl-go").onclick = async () => {
  const entries = pl.items.filter((e) => pl.picked.has(e.url)).map((e) => ({ url: e.url, title: e.title }));
  const n = await invoke("add_playlist", { entries, mode: pl.mode }).catch(() => 0);
  $("dlg-playlist").close();
  if (state.view !== "all" && state.view !== "active") show("all");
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
  enter($("dlg-grab"));
  $("grab-url").focus();
  if ($("grab-url").value) loadGrab();
};
$("grab-x").onclick = () => leave($("dlg-grab"));
$("grab-url").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); loadGrab(); } });
$("grab-url").addEventListener("paste", () => setTimeout(loadGrab, 50));
$("grab-filter").addEventListener("input", () => { grab.q = $("grab-filter").value; renderGrab(); });
$("grab-chips").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-c]"); if (b) { grab.cat = b.dataset.c!; renderGrab(); } });
$("grab-list").addEventListener("change", (e) => { const i = target(e) as HTMLInputElement; if (i.dataset.u) { i.checked ? grab.picked.add(i.dataset.u) : grab.picked.delete(i.dataset.u); renderGrab(); } });
$("grab-all").onclick = () => { const list = grabVisible(); const all = list.every((f) => grab.picked.has(f.url)); list.forEach((f) => (all ? grab.picked.delete(f.url) : grab.picked.add(f.url))); renderGrab(); };
$("grab-go").onclick = async () => {
  const n = await invoke("add_links", { text: [...grab.picked].join("\n") }).catch(() => 0);
  $("dlg-grab").close();
  if (state.view !== "all" && state.view !== "active") show("all");
  toast(`Adding ${n} download${n === 1 ? "" : "s"}`, "dl");
};

function openLinkReview(urls: string[]) {
  if ($("dlg-add").open) $("dlg-add").close();
  grabRequest++;
  $("grab-url").value = "";
  $("grab-filter").value = "";
  grab.all = urls.map((url) => ({ url, name: urlDisplayName(url) }));
  grab.picked = new Set(urls);
  grab.cat = "All";
  grab.q = "";
  $("grab-state").textContent = `${urls.length} link${urls.length === 1 ? "" : "s"} ready to review`;
  renderGrab();
  if (!$("dlg-grab").open) enter($("dlg-grab"));
  $("grab-filter").focus();
}

// Several links, or a [01-50] pattern: review them first before downloading.
$("add-url").addEventListener("paste", (e) => {
  const text = e.clipboardData?.getData("text") || "";
  if (!/\s/.test(text.trim()) && !/\[\d+-\d+\]/.test(text)) return;
  e.preventDefault();
  const urls = expandPastedLinks(text);
  if (!urls.length) return toast("No links found in what you pasted", "err");
  openLinkReview(urls);
});
$("add-url").addEventListener("input", () => { clearTimeout(add.timer); add.timer = window.setTimeout(probe, 400); });
$("add-folder").onclick = async () => {
  const dir = await call("pick_folder", { start: add.dir || null });
  if (dir) { add.dirTouched = true; setAddDir(dir); }
};
$("add-paste").onclick = async () => { const u = await readClip(); if (u) { $("add-url").value = u; probe(); } else setState("error", "There is no link on the clipboard"); };
$("add-x").onclick = () => leave($("dlg-add"));
$("dlg-add").addEventListener("mousedown", (e) => { if (e.target === $("dlg-add") && !add.info) void leave($("dlg-add")); });
$("add-later").onclick = () => submitAdd(false);
$("form-add").addEventListener("submit", (e) => { e.preventDefault(); if (!$("add-start").disabled) submitAdd(true); });
$("dlg-add").addEventListener("keydown", (e) => { if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !$("add-start").disabled) { e.preventDefault(); submitAdd(true); } });
$("dlg-add").addEventListener("close", () => { add.seq++; setTimeout(nextPending, 150); });
async function submitAdd(start: boolean) {
  const filename = $("add-filename").value.trim();
  if (!filename) return;
  const sum = $("add-sum").value.trim().toLowerCase(), mirrors = $("add-mirrors").value.split(/[\s,]+/).filter(Boolean);
  const bad = (id: string, why: string) => { more(true); $(id).classList.add("bad"); $(id).title = why; $(id).focus(); };
  if (sum && !/^[a-f0-9]{64}$/.test(sum)) return bad("add-sum", "A SHA-256 is 64 letters and digits");
  if (mirrors.some((m) => !/^https?:\/\/\S+$/i.test(m))) return bad("add-mirrors", "Mirrors are http(s) links, separated by spaces or commas");
  $("add-start").disabled = $("add-later").disabled = true;
  let id: number;
  try {
    id = await invoke("add_download", { req: { url: $("add-url").value.trim(), filename, dir: add.dir || settings().downloadDir, headers: add.headers, start, checksum: sum || null, mirrors } });
    ingest((await invoke("get_state")).items);
  } catch (e) { setState("error", `Couldn't add the download: ${e}`); $("add-start").disabled = $("add-later").disabled = false; return; }
  // The window shrinks into the row it just made.
  reveal(id);
  void leave($("dlg-add"), rowEls.get(id));
  if (!start) toast(`${esc(filename)} saved for later`, "ok");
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
function renderScale() { $("set-scale").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", Number(b.dataset.v) === setScale)); }
$("set-scale").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setScale = Number(b.dataset.v); renderScale(); applyScale(setScale); } });
function renderDebridProvider() { $("set-debrid-provider").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setDebridProvider)); }
$("set-debrid-provider").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setDebridProvider = b.dataset.v!; renderDebridProvider(); } });
let setDir = "", setLimitKib = 0, setSeed = "stop", setWhenDone = "nothing", setStartAt = 0;
function renderWhenDoneChoice() {
  $("set-whendone").querySelectorAll<HTMLElement>("[data-v]").forEach((b) => b.classList.toggle("on", b.dataset.v === setWhenDone));
}
$("set-whendone").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-v]"); if (b) { setWhenDone = b.dataset.v!; renderWhenDoneChoice(); } });
// Automatic update checks, staged in the form until Save.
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
let setAppearance: Appearance = { look: "panel", theme: "system", material: "acrylic" };
onAppearance("set", (key, value) => {
  setAppearance[key] = value;
  renderAppearance("set", setAppearance);
  window.setTheme(setAppearance);
});
const restoreTheme = () => { window.setTheme(savedAppearance()); applyScale(settings().uiScale); };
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
  $("set-start").checked = s.startWithSystem;
  $("set-torrent-links").checked = s.torrentLinks;
  $("set-ignored").value = (s.ignoredTypes || []).join(", ");
  $("set-devchannel").checked = s.includeDevBuilds;
  $("set-debuglog").checked = s.debugLog;
  $("set-extract").checked = s.extractArchives;
  $("set-proxy").value = s.proxy || "";
  $("set-bind").value = s.bindAddress || "";
  $("set-debrid").value = s.debridToken || "";
  setDebridProvider = s.debridProvider || "realdebrid";
  renderDebridProvider();
  setScale = s.uiScale || 100;
  renderScale();
  setVideoDef = s.videoDefault || "ask";
  $("set-subs").value = s.videoSubtitles || "";
  setSponsor = s.videoSponsorblock || "off";
  renderSponsor();
  $("set-vinfo").checked = s.videoEmbedInfo ?? true;
  renderVideoDef();
  $("set-autoupdate").checked = s.autoUpdateCheck;
  setUpdateInterval = UPDATE_INTERVALS.includes(s.updateIntervalHours) ? s.updateIntervalHours : 12;
  renderUpdateInterval();
  $("update-check").disabled = checking || installBusy();
  if (checking) setUpdateStatus("Checking…");
  else if (s.skippedUpdateVersion) setUpdateStatus(`${s.skippedUpdateVersion} is skipped. Check for updates to look again.`);
  else if (update) foundStatus(update);
  else setUpdateStatus(`You have ${state.tag || "this version"}`);
  $("set-api").checked = s.apiEnabled;
  $("set-api-port").value = String(s.apiPort || 6800);
  $("set-api-secret").value = s.apiSecret || "";
  $("set-api-lan").checked = s.apiLan;
  apiHint();
  $("set-offer").checked = s.offerExtension;
  $("set-progress-win").checked = s.showProgressWindow;
  $("set-tray").checked = s.closeToTray;
  loadIntegration();
  loadTools();
  $("set-conns").value = String(s.connections);
  $("set-concurrent").value = String(s.maxConcurrent);
  setLimitKib = s.speedLimitKib;
  renderLimits();
  $("set-err").textContent = "";
  showTab(tab);
  enter($("dlg-settings"), $("btn-settings"));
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
  if (isNew) toast(`Tool update available: ${esc(list.map((u) => `${u.name} ${u.latest}`).join(", "))}`, "dl", { label: "Update", run: () => openSettings("general") });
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
  const box = $("set-limits");
  if (!box.querySelector("[data-k]")) box.insertAdjacentHTML("beforeend", LIMITS.map((k) => `<button type="button" data-k="${k}">${k ? bytes(k * 1024) + "/s" : "None"}</button>`).join(""));
  box.querySelectorAll<HTMLElement>("[data-k]").forEach((b) => b.classList.toggle("on", Number(b.dataset.k) === setLimitKib));
  const c = $("set-limit-custom");
  if (document.activeElement !== c) c.value = LIMITS.includes(setLimitKib) ? "" : String(setLimitKib);
}
$("set-limits").addEventListener("click", (e) => { const b = target(e).closest<HTMLElement>("[data-k]"); if (b) { setLimitKib = Number(b.dataset.k); renderLimits(); } });
$("set-limit-custom").addEventListener("input", (e) => { setLimitKib = Math.max(0, Number.parseInt($("set-limit-custom").value, 10) || 0); renderLimits(); });
function showTab(tab: string) {
  $("set-err").textContent = "";
  $("set-nav").querySelectorAll<HTMLElement>("[data-tab]").forEach((b) => b.classList.toggle("on", b.dataset.tab === tab));
  document.querySelectorAll<HTMLElement>("[data-panel]").forEach((p) => {
    const on = p.dataset.panel === tab;
    if (on && p.hidden && $("dlg-settings").open && !calm()) p.animate([{ opacity: 0, transform: "translateY(6px)" }, { opacity: 1, transform: "none" }], { duration: 260, easing: EASE });
    p.hidden = !on;
  });
  // Nothing to save on these tabs (Browser has a setting only once the store listing exists).
  ($("dlg-settings").querySelector(".set-foot") as HTMLElement).hidden = tab === "about" || (tab === "browser" && !state.integration?.storeAvailable);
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
const closeSettings = () => { restoreTheme(); void leave($("dlg-settings")); };
$("set-cancel").onclick = $("set-x").onclick = closeSettings;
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
    ...settings(),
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
    startWithSystem: $("set-start").checked,
    torrentLinks: $("set-torrent-links").checked,
    ignoredTypes: parseExts($("set-ignored").value),
    includeDevBuilds: $("set-devchannel").checked,
    debugLog: $("set-debuglog").checked,
    extractArchives: $("set-extract").checked,
    proxy: $("set-proxy").value.trim(),
    bindAddress: $("set-bind").value.trim(),
    debridProvider: setDebridProvider,
    debridToken: $("set-debrid").value.trim(),
    uiScale: setScale,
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
    onboardingDismissed: settings().onboardingDismissed,
    ...setAppearance,
    seedUntil: setSeed,
    whenDone: setWhenDone,
    startAt: setStartAt,
    dailyStart: $("set-daily-start").value,
    dailyEnd: $("set-daily-end").value,
    autoUpdateCheck: $("set-autoupdate").checked,
    updateIntervalHours: setUpdateInterval,
    skippedUpdateVersion: settings().skippedUpdateVersion,
    listSortBy: settings().listSortBy || "date",
  });
  void leave($("dlg-settings"));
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

$("repo-link").onclick = (e) => { e.preventDefault(); call("open_url", { url: `https://github.com/${state.repo || "SailHighSea/swiftdl"}` }); };
$("open-logs").onclick = () => call("open_log_folder");

// ---------- data ----------
const activeMs = new Map<number, number>();
let lastTick = 0;
function ingest(items: Item[]) {
  const now = Date.now(), gap = Math.min(2000, now - lastTick), was = new Map(state.items.map((i) => [i.id, i.status]));
  lastTick = now;
  // Undone removals start again as soon as they have finished pausing.
  for (const it of items) if (revive.has(it.id) && it.status !== "downloading") { revive.delete(it.id); if (it.status === "paused") resume([it.id]); }
  const ids = new Set(items.map((i) => i.id));
  for (const id of removing) if (!ids.has(id)) removing.delete(id);
  state.items = items.filter((i) => !removing.has(i.id));
  const done: Item[] = [];
  for (const it of state.items) {
    if (it.status === "completed" && ["downloading", "queued"].includes(was.get(it.id) || "")) done.push(it);
    if (it.status !== "downloading") continue;
    const h = state.speedHist.get(it.id) || [];
    h.push(it.speed || 0);
    if (h.length > HISTORY) h.shift();
    state.speedHist.set(it.id, h);
    // How long it took, if SwiftDL's window saw it from the start.
    if (activeMs.has(it.id)) activeMs.set(it.id, activeMs.get(it.id)! + gap);
    else if (!it.size || it.downloaded < it.size * .1) activeMs.set(it.id, 0);
  }
  render();
  if (done.length && settings()?.notifyOnComplete && document.visibilityState === "visible") finishedToast(done[done.length - 1]);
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
  buildTabs();
  document.querySelectorAll<HTMLElement>(".seg").forEach(glide);
  const s = await invoke("get_state");
  state.settings = s.settings;
  window.setTheme(s.settings);
  window.showLayout(s.settings.look);
  applyScale(s.settings.uiScale);
  state.pending = s.pending;
  state.version = s.version;
  const info = await invoke("app_info").catch(() => null);
  state.tag = info?.tag ?? ""; state.repo = info?.repo ?? "";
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
  // "See in SwiftDL" on a download's card.
  await listen("reveal", (e) => reveal(e.payload));
  const wanted = await invoke("take_reveal");
  if (wanted != null) reveal(wanted);
  // A one-time setting finished (when-done fired, or the queue's start time came).
  await listen("power", (e) => showPower(e.payload));
  await listen("settings", (e) => { window.showLayout(e.payload.look); state.settings = e.payload; renderWhenDone(); if ($("dlg-settings").open) openSettings(); });
  await listen("incoming", () => invoke("get_state").then((s) => { state.pending.push(...s.pending); nextPending(); }));
  addEventListener("resize", () => render());
}
boot();
