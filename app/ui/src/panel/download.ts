// The small card that opens over whatever you are doing, like IDM's windows:
//   download.html?confirm=<token>  "New download": a file caught from the
//                                  browser, waiting for an answer
//   download.html?id=<id>          live progress, then "Download complete"

import "./styles.css";
import "./download.css";
import { invoke, listen, currentWindow, $ } from "../api";
import type { Item, Incoming, Header, MediaInfo, TorrentInfo, AddRequest, Settings, Quality } from "../api";
import { icon, CATS, catOf, catDir, bytes, speed, dur, when, esc, host, catInfo, slots, partCount, bars } from "./util";
import { styledSelect } from "./select";
import { TIME } from "./motion";
import { warnDuplicate } from "../duplicate";

const root = $("root"), view = $("view");

// ---------- the card's size ----------
// The card sits at the bottom of its transparent window and its height
// glides. The window is made taller before the card grows, and shorter once
// it has shrunk, so the card is never cut off.
const MARGIN = 32;
let shown = 0, shrinkTimer = 0;
async function fit() {
  const screenHeight = screen?.availHeight > 0 ? screen.availHeight : 812;
  const max = Math.max(208, Math.min(748, screenHeight - 2 * MARGIN));
  view.style.maxHeight = `${max}px`;
  const height = view.offsetHeight;
  if (!height || height === shown) return;
  const first = !shown, grows = height > shown;
  shown = height;
  clearTimeout(shrinkTimer);
  const resize = () => invoke("fit_window", { height: height + MARGIN }).catch(() => { shown = 0; setTimeout(fit, 400); });
  if (first || grows) await resize();
  if (shown && shown !== height) return;
  root.style.height = `${height}px`;
  if (first) requestAnimationFrame(() => root.classList.add("ready"));
  else if (!grows) shrinkTimer = window.setTimeout(resize, TIME + 40);
}
new ResizeObserver(fit).observe(view);
// Again once the page has settled; some screens report their size late.
window.addEventListener("load", () => [100, 400, 1200].forEach((t) => setTimeout(fit, t)));

const setTitle = (t: string) => { if (document.title === t) return; document.title = t; currentWindow()?.setTitle(t); };
const closeWindow = () => (currentWindow() ? currentWindow()!.close() : window.close());
/** What closing the card means right now: only a question is given up. */
let onClose = () => {};
const close = () => { onClose(); closeWindow(); };

const params = new URLSearchParams(location.search);

// ---------- pieces ----------
const put = (el: HTMLElement, text: string) => { if (el.textContent !== text) el.textContent = text; };
const top = (title: string) => `<div class="card-top" data-tauri-drag-region>
  <img src="logo.svg" alt="" width="36" height="36" data-tauri-drag-region><strong class="num" id="w-title" data-tauri-drag-region>${title}</strong>
  <button type="button" class="act" id="w-tray" title="Minimize to tray" aria-label="Minimize to tray" hidden>${icon("tray")}</button>
  <button type="button" class="act" id="w-close" title="Close (Esc)" aria-label="Close">${icon("x")}</button></div>`;
const tile = (cat: string, badge = "") => `<span class="tile" style="--c:${catInfo(cat).color}">${icon(catInfo(cat).icon)}${badge}</span>`;
const row = (label: string, value: string, button = "") => `<div class="opt"><span>${label}</span>${value}${button}</div>`;
const text = (v: string, cls = "") => `<span class="val ${cls}" title="${esc(v)}">${cls === "path" ? `<bdi>${esc(v)}</bdi>` : esc(v)}</span>`;
const copyBtn = `<button type="button" class="act" data-a="copy" title="Copy link" aria-label="Copy link">${icon("copy")}</button>`;
const moreBtn = (label: string, id: string, on = false) => `<button type="button" class="morebtn" data-more="${id}" aria-expanded="${on}" aria-controls="${id}">${label} ${icon("chevDown")}</button>`;
const swap = (html: string) => { view.innerHTML = `<div class="swap">${html}</div>`; };

// ---------- New download ----------
/** The question every kind of download starts with. */
function ask(o: { cat: string; name: string; sub: string; url: string; quality?: boolean; files?: boolean; extra?: string }) {
  swap(`${top("New download")}
    <div class="filebox"><span id="c-tile">${tile(o.cat)}</span><span class="fbody">
      <input id="c-name" class="fname" spellcheck="false" autocomplete="off" aria-label="File name" title="Click to rename" placeholder="${esc(o.name)}" ${o.files ? "readonly" : ""}>
      <small class="num" id="c-sub">${o.sub}</small></span></div>
    <p class="err" id="c-err" role="alert" hidden></p>
    ${o.files ? `<div class="t-files" id="t-files" hidden></div>` : ""}
    <div class="opts">
      ${o.quality ? row("Quality", `<span class="val muted" id="c-q">Checking…</span>`) : ""}
      ${row("Save to", text("", "path").replace("<span ", `<span id="c-dir" `), `<button type="button" class="btn sm" id="c-browse">Change</button>`)}
      ${moreBtn("More options", "c-extra")}
      <div class="unfold" id="c-extra" inert><div>${o.extra || ""}${row("Address", text(o.url), copyBtn)}</div></div>
    </div>
    <div class="two"><button type="button" class="btn" id="c-later" disabled>Download later</button><button type="button" class="btn primary" id="c-start" disabled>Download</button></div>`);
  warnDuplicate($("c-err"), o.url);
}
const fail = (message: string) => { $("c-err").textContent = message; $("c-err").hidden = !message; };
const SPIN = `<span class="spinner"></span>`;
function allow(on: boolean) {
  $("c-start").disabled = $("c-later").disabled = !on;
  if (on && (document.activeElement === document.body || !document.activeElement)) $("c-start").focus({ preventScroll: true });
}
/** The folder: follows the file type until the user picks one. */
function folder(settings: Settings) {
  let dir = settings.downloadDir, touched = false;
  const set = (d: string) => { dir = d; $("c-dir").firstElementChild!.textContent = d; $("c-dir").title = d; };
  set(dir);
  $("c-browse").onclick = async () => { const d = await invoke("pick_folder", { start: dir }); if (d) { touched = true; set(d); } };
  return { get dir() { return dir; }, follow: (d: string) => { if (!touched) set(d); } };
}
/** Wires the two buttons. A failed click says why instead of doing nothing. */
function answer(token: number, request: () => Omit<AddRequest, "start" | "window"> | null) {
  let busy = false;
  const add = async (start: boolean) => {
    const req = busy ? null : request();
    if (!req) return;
    busy = true;
    fail("");
    try {
      const id = await invoke("add_download", { req: { ...req, start, window: currentWindow()?.label } });
      invoke("forget_confirm", { token });
      onClose = () => {};
      if (!start) return void closeWindow();
      history.replaceState(null, "", `?id=${id}`);
      await progressView(id);
    } catch (e) {
      if ($("c-err")) fail(`Couldn't add the download: ${e}`);
    } finally { busy = false; }
  };
  $("c-later").onclick = () => add(false);
  $("c-start").onclick = () => add(true);
}

async function confirmView(token: number) {
  setTitle("New download");
  const inc = await invoke("confirm_info", { token });
  if (!inc) { swap(`${top("New download")}<p class="muted gone">This download is no longer available.</p>`); return; }
  onClose = () => { invoke("forget_confirm", { token }); };
  const { settings } = await invoke("get_state");
  const headers: Header[] = [];
  if (inc.cookies) headers.push(["Cookie", inc.cookies]);
  if (inc.referrer) headers.push(["Referer", inc.referrer]);
  if (inc.userAgent) headers.push(["User-Agent", inc.userAgent]);
  if (await invoke("is_media_url", { url: inc.url })) return mediaView(token, inc, settings, headers);
  if (await invoke("is_torrent_url", { url: inc.url, filename: inc.filename || null })) return torrentView(token, inc, settings, headers);
  return fileView(token, inc, settings, headers);
}

async function fileView(token: number, inc: Incoming, settings: Settings, headers: Header[]) {
  const from = esc(host(inc.url));
  ask({ cat: "Other", name: "Getting file details…", sub: `${SPIN}Checking… · ${from}`, url: inc.url, extra:
    row("Type", `<select id="c-cat" aria-label="Type">${Object.keys(CATS).map((c) => `<option>${c}</option>`).join("")}</select>`) +
    row("Mirrors", `<input id="c-mirrors" aria-label="Mirrors" spellcheck="false" autocomplete="off" title="Other addresses of the same file. The parts are shared between all of them, and a failing one is skipped." placeholder="Other links to the same file">`) +
    row("SHA-256", `<input id="c-sum" aria-label="SHA-256" spellcheck="false" autocomplete="off" placeholder="Paste it to check the file">`) });
  const to = folder(settings);
  let typed = false;
  const setCat = (c: string) => { $("c-cat").value = c; $("c-tile").innerHTML = tile(c); };
  styledSelect($("c-cat") as unknown as HTMLSelectElement);
  $("c-cat").onchange = () => { setCat($("c-cat").value); to.follow(catDir(settings, $("c-cat").value)); };
  $("c-name").oninput = () => { typed = true; $("c-start").disabled = $("c-later").disabled = !$("c-name").value.trim(); };
  const bad = (id: string, why: string) => { $(id).classList.add("bad"); fail(why); unfold("c-extra", true); $(id).focus({ preventScroll: true }); return null; };
  for (const id of ["c-sum", "c-mirrors"]) $(id).addEventListener("input", () => { $(id).classList.remove("bad"); fail(""); });
  answer(token, () => {
    const filename = $("c-name").value.trim(), sum = $("c-sum").value.trim().toLowerCase();
    if (!filename) return null;
    if (sum && !/^[a-f0-9]{64}$/.test(sum)) return bad("c-sum", "A SHA-256 is 64 letters and digits.");
    const mirrors = $("c-mirrors").value.split(/[\s,]+/).filter(Boolean);
    if (mirrors.some((m) => !/^https?:\/\/\S+$/i.test(m))) return bad("c-mirrors", "Mirrors are http(s) links, separated by spaces or commas.");
    return { url: inc.url, filename, dir: to.dir, headers, checksum: sum || null, mirrors };
  });

  const own = (inc.filename || "").split(/[\\/]/).pop() || "";
  try {
    const info = await invoke("probe_url", { url: inc.url, headers });
    const suggested = /\.[a-z0-9]{2,5}$/i.test(own) ? own : "";
    const name = suggested || info.filename, cat = suggested ? catOf(name, settings.categories) : info.category;
    if (!typed) $("c-name").value = name;
    setCat(cat);
    to.follow(suggested ? catDir(settings, cat) : info.dir);
    $("c-sub").textContent = `${info.size != null ? bytes(info.size) : "Unknown size"} · ${host(inc.url)} · ${info.resumable ? "can pause and resume" : "can't resume"}`;
  } catch (e) {
    let name = own;
    if (!name) try { name = decodeURIComponent(new URL(inc.url).pathname.split("/").filter(Boolean).pop() || ""); } catch {}
    name ||= "download";
    if (!typed) $("c-name").value = name;
    const cat = catOf(name, settings.categories);
    setCat(cat);
    to.follow(catDir(settings, cat));
    $("c-sub").textContent = `Unknown size · ${host(inc.url)}`;
    fail(`Couldn't check the file: ${e}`);
  }
  allow(!!$("c-name").value.trim());
}

// ---------- New download from a video site (YouTube and others) ----------
// These go through yt-dlp: the page is probed for its qualities, and the
// chosen one becomes the download's format.
const safeName = (s: string) => s.replace(/[<>:"/\\|?*\u0000-\u001f]+/g, " ").replace(/\s+/g, " ").trim().replace(/[. ]+$/, "").slice(0, 150) || "video";
// The whole file name. Only the title is shortened, never the extension: ffmpeg
// picks the output format from it, so a name cut mid-extension can't be joined (#44).
const safeFileName = (s: string, ext: string) => {
  const [, stem, own] = s.trim().match(/^(.*)\.([a-z0-9]{2,4})$/i) || [null, s, ext];
  return `${safeName(stem!)}.${own}`;
};
async function mediaView(token: number, inc: Incoming, settings: Settings, headers: Header[]) {
  const from = host(inc.url);
  ask({ cat: "Video", name: "Getting video details…", sub: `${SPIN}<span id="c-status">Checking…</span>`, url: inc.url, quality: true });
  const to = folder(settings);
  to.follow(catDir(settings, "Video"));
  let info: MediaInfo | null = null;
  // Say what is actually happening, with the seconds so far: fetching the
  // video tools the first time, otherwise waiting on the site.
  const started = Date.now();
  const status = setInterval(async () => {
    const note = await invoke("probe_note").catch(() => null);
    const el = document.getElementById("c-status");
    if (!el) return;
    const s = Math.round((Date.now() - started) / 1000);
    el.textContent = note ? `${note.replace(" · ", "… ")}${note.includes("%") ? "" : "…"}`
      : s < 3 ? "Checking…" : `Asking ${from} about this video… ${s} s`;
  }, 500);
  const quality = (): Quality => info!.qualities[Number($("c-qs").value) || 0];
  const apply = () => {
    const q = quality(), cat = q.ext === "mp4" || q.ext === "webm" ? "Video" : "Music";
    $("c-name").value = $("c-name").value.replace(/\.[a-z0-9]{2,4}$/i, "") + `.${q.ext}`;
    $("c-tile").innerHTML = tile(cat);
    $("c-sub").textContent = [q.size ? bytes(q.size) : "", from, info!.duration ? dur(info!.duration) : ""].filter(Boolean).join(" · ");
    to.follow(catDir(settings, cat));
  };
  answer(token, () => {
    if (!info) return null;
    const q = quality();
    return { url: inc.url, filename: safeFileName($("c-name").value, q.ext), dir: to.dir, headers, format: q.format, size: q.size ?? null };
  });
  try {
    // The extension may have read the qualities from the page already: then
    // there is nothing to wait for.
    const known = inc.qualities?.length ? inc.qualities : null;
    info = known
      ? { title: (inc.filename || "video").replace(/\.[a-z0-9]{2,4}$/i, ""), site: "", duration: null, qualities: known, streams: [], subtitles: [] }
      : await invoke("probe_media", { url: inc.url, headers });
    // A stream's own title is just its playlist's name ("index", "master"),
    // so use the page's title that came with it from the browser.
    const stream = /\.(m3u8|mpd)(?:$|[?#])/i.test(inc.url);
    const title = stream && inc.filename ? inc.filename.replace(/\.[a-z0-9]{2,4}$/i, "") : info.title;
    $("c-name").value = `${safeName(title)}.${info.qualities[0].ext}`;
    $("c-q").outerHTML = `<select id="c-qs" aria-label="Quality">${info.qualities.map((q, i) => `<option value="${i}">${esc(q.label)}${q.size ? ` · ${bytes(q.size)}` : ""}</option>`).join("")}</select>`;
    styledSelect($("c-qs") as unknown as HTMLSelectElement);
    // Default to the best quality up to 1080p: 4K files are huge, and
    // they're one click away.
    const preferred = known && inc.pick != null ? inc.pick : info.qualities.findIndex((q) => /^\d+p/.test(q.label) && parseInt(q.label) <= 1080 && !/HDR/.test(q.label));
    $("c-qs").value = String(Math.max(0, preferred));
    $("c-qs").onchange = apply;
    apply();
    allow(true);
  } catch (e) {
    info = null;
    $("c-name").placeholder = "No video found";
    $("c-sub").textContent = from;
    if ($("c-q")) $("c-q").textContent = "—";
    fail(String(e));
  } finally {
    clearInterval(status);
  }
}

// ---------- New download from a torrent or magnet link ----------
// The torrent is read for its files; the user picks which to download.
async function torrentView(token: number, inc: Incoming, settings: Settings, headers: Header[]) {
  const magnet = inc.url.startsWith("magnet:"), kind = magnet ? "Magnet link" : "Torrent";
  ask({ cat: "Compressed", name: magnet ? "Asking peers for the details…" : "Reading the torrent…", sub: `${SPIN}${magnet ? "This can take a few seconds" : "Reading the file list"}`, url: inc.url, files: true });
  const to = folder(settings), list = $("t-files");
  let info: TorrentInfo | null = null;
  const boxes = () => [...list.querySelectorAll<HTMLInputElement>("input[data-i]")];
  const chosen = () => boxes().filter((c) => c.checked).map((c) => Number(c.dataset.i));
  const sum = (sel: number[]) => sel.reduce((a, i) => a + info!.files[i].size, 0);
  const update = () => {
    const sel = chosen(), n = info!.files.length;
    $("c-sub").textContent = `${n > 1 ? `${sel.length} of ${n} files · ` : ""}${bytes(sum(sel))} · ${kind}`;
    allow(sel.length > 0);
    const all = document.getElementById("t-all") as HTMLInputElement | null;
    if (all) { all.checked = sel.length === n; all.indeterminate = sel.length > 0 && sel.length < n; }
  };
  list.addEventListener("change", (e) => {
    const box = e.target as HTMLInputElement;
    if (box.id === "t-all") boxes().forEach((c) => (c.checked = box.checked));
    update();
  });
  answer(token, () => {
    const sel = info ? chosen() : [];
    if (!info || !sel.length) return null;
    return { url: inc.url, filename: info.name, dir: to.dir, headers, size: sum(sel), torrentFiles: sel.length === info.files.length ? [] : sel };
  });
  try {
    info = await invoke("probe_torrent", { url: inc.url, headers });
    $("c-name").value = info.name;
    list.innerHTML = (info.files.length > 1 ? `<label class="t-file t-allrow"><input type="checkbox" id="t-all" checked><span>All files</span><span class="muted">${bytes(info.size)}</span></label>` : "") +
      info.files.map((f, i) => `<label class="t-file"><input type="checkbox" data-i="${i}" checked><span title="${esc(f.path)}">${esc(f.path)}</span><span class="muted">${bytes(f.size)}</span></label>`).join("");
    list.hidden = false;
    update();
  } catch (e) {
    $("c-name").placeholder = "Couldn't read the torrent";
    $("c-sub").textContent = kind;
    fail(String(e));
  }
}

// ---------- progress, then complete ----------
let connections = 8;
const slotCount = (it: Item) => partCount(it, connections);
let current: Item | null = null, armedTimer = 0, unlisten: (() => void) | null = null;
// How long the download has really been running. Only known when this card
// saw it start; otherwise the time and average speed are left out.
let activeMs: number | null = null, lastTick = 0;
async function progressView(id: number) {
  current = await invoke("get_item", { id });
  connections = await invoke("get_state").then((s) => s.settings.connections).catch(() => 8);
  if (!current) return close();
  lastTick = Date.now();
  activeMs = current.status !== "completed" && (!current.downloaded || (!!current.size && current.downloaded < current.size * .02)) ? 0 : null;
  render();
  unlisten?.();
  unlisten = await listen("downloads", (e) => {
    const it = e.payload.find((i) => i.id === id);
    if (!it) return void close();
    const now = Date.now();
    if (activeMs != null && current!.status === "downloading") activeMs += Math.min(2000, now - lastTick);
    lastTick = now;
    current = it;
    render();
  });
}

let layout = "";
function render() {
  const it = current;
  if (!it) return;
  const cat = it.category || catOf(it.filename), dir = it.path.replace(/[\\/][^\\/]*$/, "");
  const state = it.status === "completed" ? "done" : it.status === "error" ? "error" : "live";
  const torrent = Array.isArray(it.torrentFiles), media = !!it.format || torrent;
  const names = (sub: string) => `<span class="names num"><b title="${esc(it.filename)}">${esc(it.filename)}</b><small id="p-sub">${sub}</small></span>`;
  // The name can change once the server has answered.
  const key = `${state}|${it.filename}|${cat}|${dir}|${it.resumable}`;
  if (layout !== key) {
    const focus = !layout.startsWith(state);
    layout = key;
    if (state === "live") {
      const facts = torrent ? row("Files", text(it.torrentFiles!.length ? `${it.torrentFiles!.length} selected` : "All")) : media ? row("Quality", text(qualityLabel(it.format))) : row("Resume", text(it.resumable ? "Supported" : "Not supported by this server"));
      const open = view.querySelector("#p-more")?.classList.contains("on") || false;
      swap(`${top("")}
        <div class="filebox tall"><div class="who">${tile(cat)}${names("")}</div><div class="strip" id="p-bar"></div></div>
        <div class="opts">${row("Save to", text(dir, "path"))}${row("From", text(host(it.url) || (torrent ? "Torrent" : it.url)))}
          <button type="button" class="morebtn" data-a="details" data-more="p-more" aria-expanded="${open}" aria-controls="p-more">Details ${icon("chevDown")}</button>
          <div class="unfold${open ? " on" : ""}" id="p-more" ${open ? "" : "inert"}><div>${facts}${row("Address", text(it.url), copyBtn)}
            ${media ? "" : `<div class="cscroll"><table class="ctable num"><thead><tr><th>Part</th><th>Size</th><th>Received</th><th>Status</th></tr></thead><tbody id="p-rows"></tbody></table></div>`}
            <button type="button" class="btn quiet stop" data-a="cancel">Cancel download</button></div></div>
        </div>
        <div class="two"><button type="button" class="btn" id="p-toggle"></button><button type="button" class="btn" data-a="show">See in SwiftDL</button></div>`);
    } else if (state === "done") {
      const secs = activeMs != null && activeMs >= 1000 ? activeMs / 1000 : 0;
      const stat = (k: string, v: string) => `<span><small>${k}</small>${esc(v)}</span>`;
      swap(`${top("Download complete")}
        <div class="filebox tall"><div class="who">${tile(cat, `<span class="badge">${icon("check")}</span>`)}${names(esc(dir))}</div><div class="strip whole"></div></div>
        <div class="stats num">${stat("Size", bytes(it.size ?? it.downloaded))}${secs ? stat("Time", dur(secs)) + stat("Average speed", speed((it.size ?? it.downloaded) / secs)) : stat("Finished", when(it.completedAt))}</div>
        <div class="two"><button type="button" class="btn" data-a="folder">${icon("folder")}Show in folder</button><button type="button" class="btn primary" data-a="open">Open</button></div>`);
      bars(view.querySelector<HTMLElement>(".strip")!, Array(slotCount(it)).fill(1));
    } else {
      swap(`${top("Download failed")}
        <div class="filebox tall error"><div class="who">${tile(cat)}${names("")}</div><div class="strip" id="p-bar"></div></div>
        <p class="err" id="p-err" role="alert"></p>
        <div class="two"><button type="button" class="btn" data-a="show">See in SwiftDL</button><button type="button" class="btn primary" data-a="resume">Try again</button></div>`);
    }
    if (focus) (view.querySelector<HTMLElement>(".primary") || view.querySelector<HTMLElement>("#p-toggle"))?.focus({ preventScroll: true });
  }
  if (state === "done") return setTitle("Download complete");

  const amount = it.size ? `${bytes(it.downloaded)} of ${bytes(it.size)}` : bytes(it.downloaded);
  bars($("p-bar"), slots(it, slotCount(it)));
  if (state === "error") {
    setTitle("Download failed");
    put($("p-sub"), amount);
    put($("p-err"), it.error || "Something went wrong.");
    return;
  }
  const running = it.status === "downloading";
  $("w-tray").hidden = !running && it.status !== "queued";
  // Every byte is in but the file is still being put together or checked.
  const finishing = running && !!it.size && it.downloaded >= it.size;
  // Still preparing (fetching the video tools): no numbers to show yet.
  const preparing = running && !!it.note && !it.downloaded;
  const eta = running && it.speed > 0 && it.size ? (it.size - it.downloaded) / it.speed : 0;
  put($("w-title"), !running ? (it.status === "queued" ? "Waiting in line" : "Paused") : finishing ? "Finishing…" : it.speed > 0 ? speed(it.speed) : "Starting…");
  put($("p-sub"), preparing || (it.status === "queued" && it.note) ? it.note! : finishing ? it.note || amount : [amount, eta ? `${dur(eta)} left` : "", media && it.note ? it.note : ""].filter(Boolean).join(" · "));
  const box = view.querySelector(".filebox")!;
  box.classList.toggle("paused", !running);
  box.classList.toggle("indet", running && !it.size);
  const toggle = $("p-toggle"), paused = it.status === "paused";
  toggle.dataset.a = paused ? "resume" : "pause";
  put(toggle, paused ? "Resume" : "Pause");
  setTitle(`${it.size ? `${Math.floor(Math.min(100, (it.downloaded / it.size) * 100))}% · ` : ""}${it.filename}`);

  const rows = document.getElementById("p-rows");
  if (rows) {
    const segs = (it.segments || []).filter(([s, , e]) => e > s);
    rows.innerHTML = segs.map(([s, p, e], n) => {
      const done = p >= e;
      return `<tr class="${done ? "done" : ""}"><td>${n + 1}</td><td>${bytes(e - s)}</td><td>${Math.floor(((p - s) / (e - s)) * 100)}%</td><td>${done ? "Done" : running ? "Receiving" : it.status === "queued" ? "Waiting" : "Paused"}</td></tr>`;
    }).join("") || `<tr><td colspan="4" class="muted">${it.resumable ? "Parts appear once the download starts." : "This server doesn't allow splitting, so it uses one connection."}</td></tr>`;
  }
}

function qualityLabel(format: string | null) {
  const h = /height=(\d+)/.exec(format || "");
  return h ? `${h[1]}p` : /^ba/.test(format || "") ? "Audio only" : /^hls/.test(format || "") ? "Chosen in the browser" : "Best available";
}

function unfold(id: string, on: boolean) {
  const box = $(id), button = view.querySelector<HTMLElement>(`[data-more="${id}"]`)!;
  box.classList.toggle("on", on);
  box.inert = !on;
  button.setAttribute("aria-expanded", String(on));
}

view.addEventListener("click", async (e) => {
  const b = (e.target as HTMLElement).closest<HTMLElement>("button");
  if (!b) return;
  if (b.id === "w-close") return close();
  if (b.id === "w-tray") return void invoke("minimize_to_tray");
  if (b.dataset.more) return unfold(b.dataset.more, !$(b.dataset.more).classList.contains("on"));
  if (b.dataset.a === "copy") {
    await navigator.clipboard.writeText(b.previousElementSibling!.textContent || "");
    b.innerHTML = icon("check");
    setTimeout(() => (b.innerHTML = icon("copy")), 1200);
    return;
  }
  if (!current) return;
  const id = current.id;
  switch (b.dataset.a) {
    case "pause": invoke("pause", { ids: [id] }); break;
    case "resume": invoke("resume", { ids: [id] }); break;
    case "open": invoke("open_file", { id }); close(); break;
    case "folder": invoke("open_folder", { id }); close(); break;
    case "show": await invoke("show_item", { id }); close(); break;
    case "cancel":
      // Ask twice instead of a second dialog: the button arms for 3 s.
      if (!b.classList.contains("armed")) {
        b.classList.add("armed"); b.textContent = "Click again to cancel it";
        clearTimeout(armedTimer);
        armedTimer = window.setTimeout(() => { b.classList.remove("armed"); b.textContent = "Cancel download"; }, 3000);
      } else {
        await invoke("remove", { ids: [id], deleteFiles: false });
        close();
      }
      break;
  }
});
document.addEventListener("keydown", (e) => {
  const menu = document.querySelector(".dd-menu");
  if (e.key === "Escape") { if (menu) document.body.click(); else close(); }
  // Enter answers yes from anywhere but another button.
  else if (e.key === "Enter" && !menu && !(e.target as HTMLElement).closest("button")) {
    const yes = view.querySelector<HTMLButtonElement>(".primary:enabled");
    if (yes) { e.preventDefault(); yes.click(); }
  }
});
document.addEventListener("contextmenu", (e) => { if (!(e.target as HTMLElement).closest("input")) e.preventDefault(); });

// Theme: the saved choice, and any change made in Settings while open.
invoke("get_state").then((s) => window.setTheme(s.settings)).catch(() => {});
listen("settings", (e) => window.setTheme(e.payload));

if (params.has("confirm")) confirmView(Number(params.get("confirm")));
else if (params.has("id")) progressView(Number(params.get("id")));
