// @ts-nocheck -- the format/codec/subtitle pickers and the torrent file tree here are still untyped; main.ts is fully typed.
// The per-download window, like IDM's:
//   download.html?confirm=<token>  "New download": a file caught from the
//                                  browser, waiting for Start / Later / Cancel
//   download.html?id=<id>          live progress, then "Download complete"

import "./styles.css";
import "./download.css";
import "./themes.css";
import "./dropdown.css";
import "./dropdown.js";
import { invoke, listen, currentWindow, LogicalSize, $ } from "./api";
import type { Item, Incoming, Header, MediaInfo, TorrentInfo, AddRequest, ProbeInfo, Settings, Quality } from "./api";
import { icon, CATS, catOf, catDir, bytes, speed, dur, when, esc, host, catInfo, segBar, textBar, trackParts, type PartSpeeds } from "./util";
import { warnDuplicate } from "./duplicate";

const win = currentWindow();

const glyph = (cat: string, _name = "") => `<span class="glyph">${icon(catInfo(cat).icon)}</span>`;
// Download windows show the full date for anything older than an hour.
const whenFull = (ms: number | null) => {
  if (!ms) return "";
  return Date.now() - ms < 3600_000 ? when(ms) : new Date(ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
};

const view = $("view");

// The window grows and shrinks to fit what it shows.
let winW = 552; // the torrent file picker is wider
const fit = () => {
  if (!win || !LogicalSize) return;
  // The card plus the 16px transparent margin on each side (for its shadow).
  const root = $("root");
  const h = Math.ceil(Math.max(root.getBoundingClientRect().height, root.scrollHeight)) + 32;
  // A resize that fails (or lands before the layout settles) must not leave the buttons cut off.
  Promise.resolve(win.setSize(new LogicalSize(winW, Math.min(780, h)))).catch(() => setTimeout(fit, 400));
};
new ResizeObserver(fit).observe($("root"));
// Again once the page and fonts have settled; some screens report their size late.
window.addEventListener("load", () => [100, 400, 1200].forEach((t) => setTimeout(fit, t)));
const setTitle = (t: string) => { $("w-title").textContent = t; document.title = t; win?.setTitle(t); };

$("w-min").onclick = () => win?.minimize();
// Offered while a download runs: the window leaves the taskbar for a tray icon.
$("w-tray").onclick = () => { if (win) invoke("minimize_to_tray"); };
$("w-close").onclick = () => (win ? win.close() : window.close());
document.addEventListener("keydown", (e) => { if (e.key === "Escape") $("w-close").click(); });
document.addEventListener("contextmenu", (e) => { if (!(e.target as HTMLElement & HTMLInputElement).closest<HTMLElement>("input")) e.preventDefault(); });

const params = new URLSearchParams(location.search);

// Adds the download, or shows why it couldn't be added above the buttons
// (a failed click must never just do nothing). Returns its id, or null.

async function addDownload(req: AddRequest): Promise<number | null> {
  view.querySelector<HTMLElement>(".add-err")?.remove();
  try {
    return await invoke("add_download", { req });
  } catch (e) {
    view.querySelector<HTMLElement>(".d-foot")?.insertAdjacentHTML("beforebegin", `<p class="err add-err">Couldn't add the download: ${esc(String(e))}</p>`);
    return null;
  }
}

// ---------- New download (caught from the browser) ----------
async function confirmView(token: number) {
  setTitle("New download");
  const inc = await invoke("confirm_info", { token });
  if (!inc) { view.innerHTML = `<p class="muted">This download is no longer available.</p>`; return; }
  const { settings } = await invoke("get_state");
  const headers: Header[] = [];
  if (inc.cookies) headers.push(["Cookie", inc.cookies]);
  if (inc.referrer) headers.push(["Referer", inc.referrer]);
  if (inc.userAgent) headers.push(["User-Agent", inc.userAgent]);
  // A download the page started with a form POST: the app repeats the POST.
  if (inc.method === "POST" && inc.body) {
    headers.push(["X-SwiftDL-Method", "POST"], ["X-SwiftDL-Body", inc.body]);
    if (inc.contentType) headers.push(["Content-Type", inc.contentType]);
  }
  let dir = settings.downloadDir, dirTouched = false, info: ProbeInfo | null = null;
  if (await invoke("is_media_url", { url: inc.url })) return mediaView(token, inc, settings, headers);
  if (await invoke("is_torrent_url", { url: inc.url, filename: inc.filename || null })) return torrentView(token, inc, settings, headers);

  const dirFor = (cat: string) => catDir(settings, cat);
  view.innerHTML = `
    <div class="d-head"><span id="c-tile">${glyph("Other")}</span><div class="d-name"><input id="c-name" spellcheck="false" placeholder="Getting file details…"><div class="d-sub"><span class="st">${esc(host(inc.url))}</span></div></div></div>
    <div class="kv">
      <span class="k">Address</span><span class="v"><span title="${esc(inc.url)}">${esc(inc.url)}</span></span>
      <span class="k">Size</span><span class="v" id="c-size"><span class="spinner"></span><span class="muted">Checking…</span></span>
      <span class="k">Category</span><span class="v"><select id="c-cat">${Object.keys(CATS).map((c) => `<option>${c}</option>`).join("")}</select></span>
      <span class="k">Save to</span><span class="v"><span class="path" id="c-dir" title=""></span><button class="btn sm" id="c-browse">Change</button></span>
      <span class="k">Mirrors</span><span class="v"><input id="c-mirrors" spellcheck="false" title="Other addresses of the same file. The parts are shared between all of them, and a failing one is skipped." placeholder="Optional: other links to the same file"></span>
      <span class="k">SHA-256</span><span class="v"><input id="c-sum" spellcheck="false" placeholder="Optional: paste it to check the file"></span>
    </div>
    <div class="d-foot">
      <button class="btn" id="c-later">Download later</button>
      <span class="grow"></span>
      <button class="btn" id="c-cancel">Cancel</button>
      <button class="btn primary" id="c-start" disabled>Start download</button>
    </div>`;
  warnDuplicate(view.querySelector(".d-foot"), inc.url);
  const setDir = (d: string) => { dir = d; $("c-dir").textContent = d; $("c-dir").title = d; };
  setDir(dir);
  $("c-start").focus();

  try {
    info = await invoke("probe_url", { url: inc.url, headers, filename: inc.filename || null });
    const suggested = /\.[a-z0-9]{2,5}$/i.test(inc.filename || "") ? inc.filename!.split(/[\\/]/).pop() : "";
    const name = suggested || info.filename;
    const category = suggested ? catOf(name, settings.categories) : info.category;
    $("c-name").value = name;
    $("c-cat").value = category;
    $("c-tile").innerHTML = glyph(category, name);
    setDir(suggested ? dirFor(category) : info.dir);
    $("c-size").innerHTML = `<span>${info.size != null ? bytes(info.size) : "Unknown size"}</span><span class="muted">${info.resumable ? `Resumable · up to ${settings.connections} connections` : "Can't resume · 1 connection"}</span>`;
    $("c-start").disabled = false;
  } catch (e) {
    let fallback = (inc.filename || "").split(/[\\/]/).pop() || "";
    if (!fallback) {
      try { fallback = decodeURIComponent(new URL(inc.url).pathname.split("/").filter(Boolean).pop() || ""); } catch {}
    }
    fallback = fallback || "download";
    $("c-name").value = fallback;
    const category = catOf(fallback, settings.categories);
    $("c-cat").value = category;
    $("c-tile").innerHTML = glyph(category, fallback);
    setDir(dirFor(category));
    $("c-size").innerHTML = `<span>Unknown size</span><span class="err">Couldn't check the file: ${esc(String(e))}</span>`;
    $("c-start").disabled = false;
  }
  $("c-cat").onchange = () => { $("c-tile").innerHTML = glyph($("c-cat").value, $("c-name").value); if (!dirTouched) setDir(dirFor($("c-cat").value)); };
  $("c-browse").onclick = async () => { const d = await invoke("pick_folder", { start: dir }); if (d) { setDir(d); dirTouched = true; } };
  $("c-sum").addEventListener("input", () => $("c-sum").classList.remove("bad"));
  $("c-mirrors").addEventListener("input", () => $("c-mirrors").classList.remove("bad"));
  $("c-cancel").onclick = () => { invoke("forget_confirm", { token }); $("w-close").click(); };
  const add = async (start: boolean) => {
    const filename = $("c-name").value.trim();
    if (!filename) return;
    const sum = $("c-sum").value.trim().toLowerCase();
    if (sum && !/^[a-f0-9]{64}$/.test(sum)) { $("c-sum").classList.add("bad"); $("c-sum").title = "A SHA-256 is 64 letters and digits"; $("c-sum").focus(); return; }
    const mirrors = $("c-mirrors").value.split(/[\s,]+/).filter(Boolean);
    if (mirrors.some((m) => !/^https?:\/\/\S+$/i.test(m))) { $("c-mirrors").classList.add("bad"); $("c-mirrors").title = "Mirrors are http(s) links, separated by spaces or commas"; $("c-mirrors").focus(); return; }
    const id = await addDownload({ url: inc.url, filename, dir, headers, start, window: win?.label, checksum: sum || null, mirrors });
    if (id == null) return;
    invoke("forget_confirm", { token });
    if (!start) { $("w-close").click(); return; }
    history.replaceState(null, "", `?id=${id}`);
    progressView(id);
  };
  $("c-later").onclick = () => add(false);
  $("c-start").onclick = () => add(true);
  document.addEventListener("keydown", (e) => { if (e.key === "Enter" && !$("c-start").disabled && !(e.target as HTMLElement & HTMLInputElement).matches("select")) { e.preventDefault(); $("c-start").click(); } });
}

// ---------- Video tools (yt-dlp, deno, ffmpeg) ----------
// Video sites need three small programs. They're downloaded once, on the
// user's say-so, to a folder shown beforehand.
async function toolsPanel(box, status) {
  const missing = [!status.ytdlp && "yt-dlp", !status.deno && "deno", !status.ffmpeg && status.ffmpegDownloadable && "ffmpeg"].filter(Boolean);
  const size = (!status.ytdlp ? 18 : 0) + (!status.deno ? 40 : 0) + (!status.ffmpeg && status.ffmpegDownloadable ? 130 : 0);
  const needsFfmpeg = !status.ffmpeg && !status.ffmpegDownloadable;
  box.innerHTML = `
    <div class="tools">
      <b>Video downloads need ${missing.length === 1 ? "one more program" : "a few programs"}</b>
      <p class="muted">${missing.length ? `${missing.map(esc).join(", ")} · about ${size} MB, downloaded once from their official GitHub releases.` : ""}
        ${needsFfmpeg ? `<br>ffmpeg isn't installed. Install it with your package manager (brew install ffmpeg, or sudo apt install ffmpeg) to join video and audio.` : ""}</p>
      <p class="muted">Saved to <span class="path-inline" title="${esc(status.dir)}">${esc(status.dir)}</span>${status.portable ? " (portable: stays beside the app)" : ""}</p>
      <div class="tools-bar" hidden><div class="p-bar"><i></i></div><span class="muted" id="tools-note"></span></div>
      <div class="tools-row"><button class="btn primary sm" id="tools-go">Download tools</button><span class="err" id="tools-err"></span></div>
    </div>`;
  return new Promise((resolve) => {
    $("tools-go").onclick = async () => {
      $("tools-go").disabled = true;
      $("tools-err").textContent = "";
      const bar = box.querySelector(".tools-bar");
      bar.hidden = false;
      const poll = setInterval(async () => {
        const note = await invoke("tools_note").catch(() => null);
        if (!note) return;
        $("tools-note").textContent = note;
        const pct = /(\d+)%/.exec(note);
        bar.querySelector("i").style.width = pct ? `${pct[1]}%` : "100%";
        bar.querySelector(".p-bar").classList.toggle("indet", !pct);
      }, 250);
      try {
        await invoke("install_tools");
        clearInterval(poll);
        resolve(true);
      } catch (e) {
        clearInterval(poll);
        bar.hidden = true;
        $("tools-go").disabled = false;
        $("tools-go").textContent = "Try again";
        $("tools-err").textContent = String(e);
      }
    };
  });
}

// ---------- New download from a video site (and similar sites) ----------
// These go through yt-dlp: the page is probed for its qualities, and the
// chosen one becomes the download's format. "All formats" lets you pick the
// video stream, audio stream and container yourself.
const safeName = (s) => s.replace(/[<>:"/\\|?*\u0000-\u001f]+/g, " ").replace(/\s+/g, " ").trim().replace(/[. ]+$/, "").slice(0, 150) || "video";
// The whole file name. Only the title is shortened, never the extension: ffmpeg
// picks the output format from it, so a name cut mid-extension can't be joined.
const safeFileName = (s: string, ext: string) => {
  const [, stem, own] = s.trim().match(/^(.*)\.([a-z0-9]{2,4})$/i) || [null, s, ext];
  return `${safeName(stem!)}.${own}`;
};
const fpsOf = (s) => (s.fps > 30.5 ? Math.round(s.fps) : "");
const vLabel = (s) => [s.height ? `${s.height}p${fpsOf(s)}` : s.note || "video", s.videoCodec, s.kind === "both" && s.audioCodec ? `+ ${s.audioCodec}` : null, s.ext.toUpperCase(), s.size ? bytes(s.size) : null, `id ${s.id}`].filter(Boolean).join(" · ");
const aLabel = (s) => [s.audioCodec || "audio", s.bitrate ? `${Math.round(s.bitrate)} kbps` : null, s.sampleRate ? `${+(s.sampleRate / 1000).toFixed(1)} kHz` : null, s.ext.toUpperCase(), s.size ? bytes(s.size) : null, `id ${s.id}`].filter(Boolean).join(" · ");
const best = (list) => list.reduce((a, b) => (!a || (b.bitrate || 0) > (a.bitrate || 0) ? b : a), null);
const describe = (v, a) => [
  v && `${v.videoCodec || "Video"}${v.width && v.height ? ` ${v.width}×${v.height}` : ""}${v.fps ? ` ${Math.round(v.fps)} fps` : ""}`,
  a && `${a.audioCodec || "Audio"}${a.bitrate ? ` ${Math.round(a.bitrate)} kbps` : ""}`,
].filter(Boolean).join("  +  ");
// Which containers can hold which codecs.
const MP4_OK = { video: ["H.264", "H.265", "AV1", "VP9"], audio: ["AAC", "MP3", "Opus", "AC-3", "E-AC-3"] };
const WEBM_OK = { video: ["VP8", "VP9", "AV1"], audio: ["Opus", "Vorbis"] };
const fits = (ok, v, a) => (!v || ok.video.includes(v)) && (!a || ok.audio.includes(a));

const PREF = ["H.264", "VP9", "AV1", "H.265", "VP8"];
const CODECS_FOR = { mp4: ["H.264", "H.265", "AV1", "VP9"], webm: ["VP8", "VP9", "AV1"], mkv: null };

async function mediaView(token: number, inc: Incoming, settings: Settings, headers: Header[]) {
  let dir = settings.downloadDir, dirTouched = false, info = null, adv = false, legacy = false;
  let choices = [];
  const dirFor = (cat: string) => catDir(settings, cat);
  view.innerHTML = `
    <div class="d-head"><span id="c-tile">${glyph("Video")}</span><div class="d-name"><input id="c-name" spellcheck="false" placeholder="Getting video details…"><div class="d-sub"><span class="st">${esc(host(inc.url))}</span></div></div></div>
    <div class="kv">
      <span class="k">Address</span><span class="v"><span title="${esc(inc.url)}">${esc(inc.url)}</span></span>
      <span class="k" id="c-qk">Quality</span><span class="v" id="c-q"><span class="spinner"></span><span class="muted" id="c-status">Getting video details…</span></span>
      <div class="adv" id="c-simple" hidden>
        <span class="k">Type</span><span class="v"><select id="c-type"><option value="video">Video</option><option value="audio">Audio only</option></select></span>
        <span class="k">Format</span><span class="v"><select id="c-fmt"></select></span>
        <span class="k">Codec</span><span class="v"><select id="c-codec"></select></span>
        <span class="k">Quality</span><span class="v"><select id="c-qs"></select></span>
      </div>
      <span class="v desc" id="c-desc"></span>
      <div class="adv" id="c-adv" hidden>
        <span class="k">Video</span><span class="v"><select id="c-v"></select></span>
        <span class="k">Audio</span><span class="v"><select id="c-a"></select></span>
        <span class="k">Container</span><span class="v"><select id="c-ct"><option value="mp4">MP4</option><option value="mkv">MKV</option><option value="webm">WebM</option></select></span>
        <span class="v desc" id="c-warn"></span>
      </div>
      <span class="k" id="c-subk" hidden>Subtitles</span><span class="v" id="c-subv" hidden><select id="c-sub"></select><label class="chk" id="c-embedl"><input type="checkbox" id="c-embed"> Embed in video</label></span>
      <span class="k">Save to</span><span class="v"><span class="path" id="c-dir" title=""></span><button class="btn sm" id="c-browse">Change</button></span>
    </div>
    <div id="c-tools"></div>
    <p class="muted note" id="c-first" hidden>Reading the page. This can take a few seconds.</p>
    <div class="d-foot">
      <button class="ghost-btn" id="c-more" hidden>${icon("chevDown")}All formats</button>
      <button class="btn" id="c-later" disabled>Download later</button>
      <span class="grow"></span>
      <button class="btn" id="c-cancel">Cancel</button>
      <button class="btn primary" id="c-start" disabled>Start download</button>
    </div>`;
  warnDuplicate(view.querySelector(".d-foot"), inc.url);
  const setDir = (d: string) => { dir = d; $("c-dir").textContent = d; $("c-dir").title = d; };
  setDir(dirFor("Video"));
  // Say what is actually happening, with the seconds so far: fetching the
  // video tools the first time, otherwise waiting on the site.
  const site = host(inc.url).replace(/^www\./, "");
  const started = Date.now();
  const statusTimer = setInterval(async () => {
    const el = document.getElementById("c-status");
    if (!el) return;
    const note = await invoke("probe_note").catch(() => null);
    const s = Math.round((Date.now() - started) / 1000);
    el.textContent = note ? `${note.replace(" · ", "… ")}${note.includes("%") ? "" : "…"}`
      : s < 3 ? "Getting video details…" : `Asking ${site} about this video… ${s} s`;
  }, 500);
  $("c-browse").onclick = async () => { const d = await invoke("pick_folder", { start: dir }); if (d) { setDir(d); dirTouched = true; } };
  $("c-cancel").onclick = () => { invoke("forget_confirm", { token }); $("w-close").click(); };

  const all = () => info.streams;
  const videos = () => { const v = all().filter((s) => s.kind === "video"); return v.length ? v : all().filter((s) => s.kind === "both"); };
  const audios = () => all().filter((s) => s.kind === "audio");
  const allowed = (fmt, codec) => !CODECS_FOR[fmt] || CODECS_FOR[fmt].includes(codec);

  // ---- the simple pickers: Type, Format, Codec, Quality ----
  const setOptions = (sel, opts, keep) => {
    const old = keep ? sel.value : null;
    sel.innerHTML = opts.map(([v, l]) => `<option value="${esc(v)}">${esc(l)}</option>`).join("");
    if (old != null && opts.some(([v]) => v === old)) sel.value = old;
  };
  const fillFormats = () => {
    if ($("c-type").value === "audio") {
      // M4A first: it plays everywhere.
      const exts = [...new Set(audios().map((s) => s.ext))].sort((a, b) => (b === "m4a") - (a === "m4a"));
      const name = { m4a: "M4A (AAC)", webm: "WebM (Opus)", mp3: "MP3", opus: "Opus", ogg: "Ogg" };
      setOptions($("c-fmt"), exts.map((e) => [e, name[e] || e.toUpperCase()]), true);
    } else {
      setOptions($("c-fmt"), [["mp4", "MP4"], ["mkv", "MKV"], ["webm", "WebM"]], true);
    }
  };
  const fillCodecs = () => {
    const fmt = $("c-fmt").value;
    if ($("c-type").value === "audio") {
      const codecs = [...new Set(audios().filter((s) => s.ext === fmt).map((s) => s.audioCodec).filter(Boolean))];
      setOptions($("c-codec"), codecs.map((c) => [c, c]), true);
      $("c-codec").disabled = codecs.length <= 1;
      return;
    }
    const codecs = [...new Set(videos().map((s) => s.videoCodec).filter((c) => c && allowed(fmt, c)))].sort((a, b) => PREF.indexOf(a) - PREF.indexOf(b));
    setOptions($("c-codec"), [["auto", "Auto (best compatible)"], ...codecs.map((c) => [c, c])], true);
    $("c-codec").disabled = false;
  };
  const fillQualities = () => {
    const fmt = $("c-fmt").value, codec = $("c-codec").value;
    const prevH = choices[Number($("c-qs").value)]?.height;
    if ($("c-type").value === "audio") {
      choices = audios().filter((s) => s.ext === fmt && (!codec || s.audioCodec === codec))
        .sort((a, b) => (b.bitrate || 0) - (a.bitrate || 0))
        .map((s) => ({ stream: s, label: `${s.bitrate ? Math.round(s.bitrate) + " kbps" : "Audio"}${s.sampleRate ? ` · ${+(s.sampleRate / 1000).toFixed(1)} kHz` : ""}${s.size ? ` · ${bytes(s.size)}` : ""}` }));
    } else {
      // One entry per height; the highest frame rate, then the preferred codec.
      const byHeight = new Map();
      for (const s of videos()) {
        if (!s.height || !allowed(fmt, s.videoCodec) || (codec !== "auto" && s.videoCodec !== codec)) continue;
        const cur = byHeight.get(s.height);
        const rank = (x) => [-(x.fps || 0) > -30.5 ? 0 : -1, PREF.indexOf(x.videoCodec), -(x.bitrate || 0)];
        const better = !cur || (() => { const a = rank(s), b = rank(cur); for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] < b[i]; return false; })();
        if (better) byHeight.set(s.height, s);
      }
      choices = [...byHeight.entries()].sort((a, b) => b[0] - a[0]).map(([h, s]) => {
        const a = s.kind === "both" ? null : audioFor(fmt);
        const size = s.size ? s.size + (a?.size || 0) : null;
        return { stream: s, height: h, label: `${h}p${fpsOf(s)}${size ? ` · ${bytes(size)}` : ""}` };
      });
    }
    setOptions($("c-qs"), choices.map((c, i) => [String(i), c.label]));
    // Keep the same height if there is one; else the best up to 1080p.
    let i = choices.findIndex((c) => c.height && c.height === prevH);
    if (i < 0) i = Math.max(0, choices.findIndex((c) => !c.height || c.height <= 1080));
    $("c-qs").value = String(i);
  };
  // The audio that goes with a video in this container.
  const audioFor = (fmt) => {
    const as = audios();
    if (fmt === "mp4") return best(as.filter((s) => s.ext === "m4a")) || best(as.filter((s) => s.audioCodec === "Opus")) || best(as);
    if (fmt === "webm") return best(as.filter((s) => ["Opus", "Vorbis"].includes(s.audioCodec)));
    return best(as);
  };
  const warnFor = (fmt, v, a) =>
    fmt === "webm" && a && !fits(WEBM_OK, v.videoCodec, a.audioCodec) ? `WebM can't hold ${v.videoCodec} + ${a.audioCodec}. Choose MKV or another stream.` :
      fmt === "webm" && !a ? "This video has no audio stream that fits WebM. Choose MP4 or MKV." :
      fmt === "mp4" && (v.videoCodec === "VP9" || v.videoCodec === "AV1" || a?.audioCodec === "Opus") ? "MP4 with this codec may not play in every player. H.264 plays everywhere." : "";

  const simplePick = () => {
    if (legacy) { const q = info.qualities[Number($("c-qs").value) || 0]; return { format: q.format, ext: q.ext, size: q.size, v: null, a: null, ok: true }; }
    const c = choices[Number($("c-qs").value) || 0];
    if (!c) return { ok: false };
    if ($("c-type").value === "audio") return { format: c.stream.id, ext: c.stream.ext, size: c.stream.size, v: null, a: c.stream, ok: true };
    const fmt = $("c-fmt").value, v = c.stream, a = v.kind === "both" ? null : audioFor(fmt);
    const warn = warnFor(fmt, v, a);
    return { format: a ? `${v.id}+${a.id}` : v.id, ext: v.kind === "both" ? v.ext : fmt, size: v.size ? v.size + (a?.size || 0) : null, v, a, ok: !warn.includes("can't") && !warn.includes("no audio"), warn };
  };

  // ---- the manual picker: any video stream + any audio stream ----
  const advPick = () => {
    const v = videos().find((s) => s.id === $("c-v").value) || null;
    const a = audios().find((s) => s.id === $("c-a").value) || null;
    if (!v && !a) return { ok: false };
    if (!v) return { format: a.id, ext: a.ext, size: a.size, v, a, ok: true };
    if (v.kind === "both" || !a) return { format: v.id, ext: v.ext, size: v.size, v, a: null, ok: true };
    const ext = $("c-ct").value, warn = warnFor(ext, v, a);
    return { format: `${v.id}+${a.id}`, ext, size: (v.size || 0) + (a.size || 0) || null, v, a, ok: !warn.includes("can't"), warn };
  };
  const pick = () => (adv ? advPick() : simplePick());

  // Subtitles: "file:en" saves a .srt beside the video, "embed:en" puts it inside.
  const subs = () => {
    const code = $("c-sub").value;
    if (!code) return null;
    const p = pick();
    return `${$("c-embed").checked && p.v ? "embed" : "file"}:${code}`;
  };
  const refresh = () => {
    const p = pick();
    // Embedding needs a video container; an audio file gets a separate subtitle file.
    $("c-embed").disabled = !p.v;
    if (!p.v) $("c-embed").checked = false;
    $("c-desc").textContent = adv ? "" : p.v || p.a ? describe(p.v, p.a) : "";
    $("c-warn").textContent = adv ? (p.v || p.a ? describe(p.v, p.a) + (p.warn ? `\n${p.warn}` : "") : "Choose a video or an audio stream") : "";
    if (!adv && p.warn) $("c-desc").textContent += `${$("c-desc").textContent ? "  ·  " : ""}${p.warn}`;
    const bad = p.ok === false && !!(p.warn || (adv && !p.v && !p.a));
    $("c-warn").classList.toggle("err", bad);
    $("c-desc").classList.toggle("err", bad && !adv);
    if (p.ok || p.ext) {
      const cat = p.ext === "m4a" || p.ext === "opus" || (!p.v && p.a) ? "Music" : "Video";
      if (p.ext) $("c-name").value = $("c-name").value.replace(/\.[a-z0-9]{2,4}$/i, "") + `.${p.ext}`;
      $("c-tile").innerHTML = glyph(cat);
      if (!dirTouched) setDir(dirFor(cat));
    }
    $("c-start").disabled = $("c-later").disabled = !p.ok;
  };

  // 1. Tools first, if they aren't there yet.
  const status = await invoke("tools_status").catch(() => null);
  if (status && (!status.ytdlp || !status.deno || (!status.ffmpeg && status.ffmpegDownloadable))) {
    $("c-q").innerHTML = `<span class="muted">Waiting for the video tools</span>`;
    await toolsPanel($("c-tools"), status);
    $("c-tools").innerHTML = "";
    $("c-q").innerHTML = `<span class="spinner"></span><span class="muted" id="c-status">Getting video details…</span>`;
  }

  // 2. Then the page.
  const slow = setTimeout(() => { $("c-first").hidden = false; }, 3000);
  try {
    // The extension may have read the qualities from the page already: then
    // there is nothing to wait for.
    const known = inc.qualities?.length ? inc.qualities : null;
    info = known
      ? { title: (inc.filename || "video").replace(/\.[a-z0-9]{2,4}$/i, ""), site: "", duration: null, qualities: known, streams: [], subtitles: [] }
      : await invoke("probe_media", { url: inc.url, headers });
    legacy = !info.streams.length;
    // A stream's own title is just its playlist's name ("index", "master"),
    // so use the page's title that came with it from the browser.
    const isStream = /\.(m3u8|mpd)(?:$|[?#])/i.test(inc.url);
    const title = isStream && inc.filename ? inc.filename.replace(/\.[a-z0-9]{2,4}$/i, "") : info.title;
    $("c-name").value = safeFileName(`${title}.${info.qualities[0].ext}`, info.qualities[0].ext);
    $("c-qk").hidden = $("c-q").hidden = true;
    $("c-simple").hidden = false;
    if (legacy) {
      // A site where yt-dlp gave no stream details: just the quality list.
      for (const id of ["c-type", "c-fmt", "c-codec"]) { $(id).parentElement.hidden = true; $(id).parentElement.previousElementSibling.hidden = true; }
      setOptions($("c-qs"), info.qualities.map((q, i) => [String(i), `${q.label}${q.size ? ` · ${bytes(q.size)}` : ""}`]));
      const preferred = known && inc.pick != null ? inc.pick : info.qualities.findIndex((q) => /^\d+p/.test(q.label) && parseInt(q.label) <= 1080);
      $("c-qs").value = String(Math.max(0, preferred));
    } else {
      $("c-type").querySelector('[value="audio"]').hidden = !audios().length;
      fillFormats(); fillCodecs(); fillQualities();
      $("c-type").onchange = () => { fillFormats(); fillCodecs(); fillQualities(); refresh(); };
      $("c-fmt").onchange = () => { fillCodecs(); fillQualities(); refresh(); };
      $("c-codec").onchange = () => { fillQualities(); refresh(); };
    }
    $("c-qs").onchange = refresh;
    if (info.subtitles?.length) {
      const tag = (s) => `${s.name}${s.auto ? " (auto-generated)" : ""}`;
      const manual = info.subtitles.filter((s) => !s.auto);
      $("c-sub").innerHTML = `<option value="">None</option>` + info.subtitles.map((s) => `<option value="${esc(s.code)}">${esc(tag(s))}</option>`).join("") +
        (manual.length > 1 ? `<option value="all,-live_chat">All languages (${manual.length})</option>` : "");
      $("c-sub").onchange = refresh;
      $("c-embed").onchange = refresh;
      $("c-subk").hidden = $("c-subv").hidden = false;
    }
    $("c-v").innerHTML = `<option value="">None (audio only)</option>` + videos().map((s) => `<option value="${esc(s.id)}">${esc(vLabel(s))}</option>`).join("");
    $("c-a").innerHTML = `<option value="">None</option>` + audios().map((s) => `<option value="${esc(s.id)}">${esc(aLabel(s))}</option>`).join("");
    $("c-v").onchange = () => {
      const v = videos().find((s) => s.id === $("c-v").value);
      // A ready-made file carries its own sound; otherwise offer the best audio.
      if (v && v.kind === "both") $("c-a").value = "";
      else if (v && !$("c-a").value) $("c-a").value = (best(audios().filter((s) => s.ext === "m4a")) || best(audios()))?.id || "";
      $("c-a").disabled = !!v && v.kind === "both";
      refresh();
    };
    $("c-a").onchange = refresh;
    $("c-ct").onchange = refresh;
    $("c-more").hidden = legacy;
    $("c-more").onclick = () => {
      if (!adv) {
        // Start from what the simple choice would download.
        const p = simplePick();
        $("c-v").value = p.v?.id || "";
        $("c-a").value = p.a?.id || "";
        $("c-a").disabled = !!p.v && p.v.kind === "both";
        $("c-ct").value = ["mp4", "mkv", "webm"].includes(p.ext) ? p.ext : "mp4";
      }
      adv = !adv;
      $("c-adv").hidden = !adv;
      $("c-simple").querySelectorAll("select").forEach((s) => (s.disabled = adv));
      if (!adv) fillCodecs();
      $("c-more").innerHTML = `${icon(adv ? "chevUp" : "chevDown")}${adv ? "Fewer options" : "All formats"}`;
      refresh();
    };
    refresh();
    $("c-start").focus();
  } catch (e) {
    $("c-name").value = "";
    $("c-q").innerHTML = `<span class="err">${esc(String(e))}</span>`;
  } finally {
    clearInterval(statusTimer);
    clearTimeout(slow);
    $("c-first").hidden = true;
  }
  const add = async (start) => {
    const p = info && pick();
    if (!p?.ok) return;
    const filename = safeFileName($("c-name").value, p.ext);
    const id = await addDownload({ url: inc.url, filename, dir, headers, start, window: win?.label, format: p.format, subtitles: subs(), size: p.size ?? null });
    if (id == null) return;
    invoke("forget_confirm", { token });
    if (!start) { $("w-close").click(); return; }
    history.replaceState(null, "", `?id=${id}`);
    progressView(id);
  };
  $("c-later").onclick = () => add(false);
  $("c-start").onclick = () => add(true);
  document.addEventListener("keydown", (e) => { if (e.key === "Enter" && !$("c-start").disabled && !(e.target as HTMLElement & HTMLInputElement).matches("select")) { e.preventDefault(); $("c-start").click(); } });
}

// ---------- New download from a torrent or magnet link ----------
// The torrent is read for its files; the user picks which to download.
async function torrentView(token: number, inc: Incoming, settings: Settings, headers: Header[]) {
  let dir = settings.downloadDir, info: TorrentInfo | null = null;
  const magnet = inc.url.startsWith("magnet:");
  winW = 760;
  fit();
  win?.center?.();
  view.innerHTML = `
    <div class="d-head">${glyph("Torrents")}<div class="d-name"><input id="c-name" spellcheck="false" placeholder="${magnet ? "Asking peers for the details…" : "Reading the torrent…"}" readonly><div class="d-sub"><span class="st">${magnet ? "Magnet link" : "Torrent"}</span></div></div></div>
    <div class="t-files" id="t-files"><div class="t-wait"><span class="spinner"></span><span class="muted">${magnet ? "Finding peers who share it. This can take a few seconds." : "Reading the file list…"}</span></div></div>
    <div class="kv">
      <span class="k">Selected</span><span class="v" id="t-sel">—</span>
      <span class="k">Save to</span><span class="v"><span class="path" id="c-dir" title=""></span><button class="btn sm" id="c-browse">Change</button></span>
    </div>
    <div class="d-foot">
      <button class="btn" id="c-later" disabled>Download later</button>
      <span class="grow"></span>
      <button class="btn" id="c-cancel">Cancel</button>
      <button class="btn primary" id="c-start" disabled>Start download</button>
    </div>`;
  warnDuplicate(view.querySelector(".d-foot"), inc.url);
  const setDir = (d: string) => { dir = d; $("c-dir").textContent = d; $("c-dir").title = d; };
  setDir(dir);
  // The files as a folder tree: ticking a folder ticks everything in it.
  let on = [], prio = [], folders = [], root = null;
  // Priority levels, like a torrent client's menu. "Off" skips the file;
  // the rest download highest first (a lower level starts when the higher ones are done).
  const LEVELS = [["Ultra High", 4], ["Very High", 3], ["High", 2], ["Above Normal", 1], ["Normal", 0], ["Below Normal", -1], ["Low", -2], ["Very Low", -3], ["Ultra Low", -4], ["Off", null]];
  const levelName = (v) => LEVELS.find((l) => l[1] === v)?.[0] ?? "Normal";
  const prioOf = (idx) => {
    const set = new Set(idx.map((i) => (on[i] ? prio[i] : null)));
    return set.size === 1 ? levelName([...set][0]) : "Mixed";
  };
  const chosen = () => on.flatMap((v, i) => (v ? [i] : []));
  const build = () => {
    const mk = (name, depth) => ({ id: folders.length, name, depth, dirs: new Map(), files: [], all: [], open: depth === 0 });
    root = { dirs: new Map(), files: [], all: [], depth: -1 };
    info.files.forEach((f, i) => {
      const parts = f.path.split(/[\\/]/).filter(Boolean);
      let n = root;
      n.all.push(i);
      for (const part of parts.slice(0, -1)) {
        if (!n.dirs.has(part)) { const d = mk(part, n.depth + 1); folders.push(d); n.dirs.set(part, d); }
        n = n.dirs.get(part);
        n.all.push(i);
      }
      n.files.push([i, parts[parts.length - 1] || f.path]);
    });
  };
  const sizeOf = (idx) => idx.reduce((a, i) => a + info.files[i].size, 0);
  const draw = () => {
    const box = $("t-files"), top = box.scrollTop;
    const rows = [];
    const row = (depth, chev, box, ic, label, title, size, pidx) =>
      `<div class="t-row"><div class="t-n" style="padding-left:${depth * 20}px"><span class="t-chev"${chev ? ` data-f="${chev.id}"` : ""}>${chev ? icon(chev.open ? "chevDown" : "chevRight") : ""}</span>${box}<span class="t-ic">${icon(ic)}</span><span class="t-nm"${chev ? ` data-f="${chev.id}"` : ""} title="${esc(title)}">${esc(label)}</span></div><span class="t-sz">${bytes(size)}</span><button class="t-pr" data-p="${chev ? "f" + chev.id : "i" + pidx}" title="Change priority">${prioOf(chev ? chev.all : [pidx])}</button></div>`;
    const walk = (n) => {
      for (const d of n.dirs.values()) {
        rows.push(row(d.depth, d, `<input type="checkbox" data-f="${d.id}" aria-label="${esc(d.name)}">`, "folder", d.name, d.name, sizeOf(d.all)));
        if (d.open) walk(d);
      }
      for (const [i, name] of n.files) {
        rows.push(row(n.depth + 1, null, `<input type="checkbox" data-i="${i}"${on[i] ? " checked" : ""} aria-label="${esc(name)}">`, "file", name, info.files[i].path, info.files[i].size, i));
      }
    };
    walk(root);
    box.innerHTML = `<div class="t-row t-head"><div class="t-n"><input type="checkbox" id="t-all" aria-label="Select all files"><span>Name</span></div><span class="t-sz">Size</span><span class="t-pr">Priority</span></div>` + rows.join("");
    const state = (idx, el) => { const c = idx.filter((i) => on[i]).length; el.checked = c === idx.length; el.indeterminate = c > 0 && c < idx.length; };
    box.querySelectorAll("input[data-f]").forEach((el) => state(folders[el.dataset.f].all, el));
    state(root.all, $("t-all"));
    box.scrollTop = top;
    const sel = chosen();
    $("t-sel").textContent = `${sel.length} of ${info.files.length} file${info.files.length === 1 ? "" : "s"} · ${bytes(sizeOf(sel))}`;
    $("c-start").disabled = $("c-later").disabled = sel.length === 0;
  };
  const openPrio = (btn) => {
    document.getElementById("t-menu")?.remove();
    const key = btn.dataset.p, idx = key[0] === "f" ? folders[key.slice(1)].all : [Number(key.slice(1))];
    const cur = prioOf(idx);
    const m = document.createElement("div");
    m.id = "t-menu";
    m.innerHTML = LEVELS.map(([n]) => `<button data-l="${n}"><span class="rd${n === cur ? " on" : ""}"></span>${n}</button>`).join("");
    document.body.appendChild(m);
    const r = btn.getBoundingClientRect();
    m.style.left = `${Math.max(8, Math.min(r.right - m.offsetWidth, innerWidth - m.offsetWidth - 8))}px`;
    m.style.top = `${Math.max(8, Math.min(r.bottom + 2, innerHeight - m.offsetHeight - 8))}px`;
    const close = () => { m.remove(); document.removeEventListener("mousedown", away, true); document.removeEventListener("keydown", esc, true); };
    const away = (e) => { if (!m.contains(e.target)) close(); };
    const esc = (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } };
    document.addEventListener("mousedown", away, true);
    document.addEventListener("keydown", esc, true);
    m.onclick = (e) => {
      const b = e.target.closest("button[data-l]");
      if (!b) return;
      const v = LEVELS.find((l) => l[0] === b.dataset.l)[1];
      idx.forEach((i) => { if (v === null) on[i] = false; else { on[i] = true; prio[i] = v; } });
      close();
      draw();
    };
  };
  try {
    info = await invoke("probe_torrent", { url: inc.url, headers });
    $("c-name").value = info.name;
    on = info.files.map(() => true);
    prio = info.files.map(() => 0);
    build();
    $("t-files").addEventListener("change", (e) => {
      const t = e.target;
      if (t.id === "t-all") on.fill(t.checked);
      else if (t.dataset.f != null) folders[t.dataset.f].all.forEach((i) => (on[i] = t.checked));
      else if (t.dataset.i != null) on[t.dataset.i] = t.checked;
      draw();
    });
    $("t-files").addEventListener("click", (e) => {
      const pb = e.target.closest("button[data-p]");
      if (pb) { openPrio(pb); return; }
      const f = e.target.closest("[data-f]:not(input)");
      if (f) { folders[f.dataset.f].open = !folders[f.dataset.f].open; draw(); }
    });
    draw();
    $("c-start").focus();
  } catch (e) {
    $("t-files").innerHTML = `<div class="t-wait"><span class="err">${esc(String(e))}</span></div>`;
  }
  $("c-browse").onclick = async () => { const d = await invoke("pick_folder", { start: dir }); if (d) setDir(d); };
  $("c-cancel").onclick = () => { invoke("forget_confirm", { token }); $("w-close").click(); };
  const add = async (start: boolean) => {
    if (!info) return;
    const sel = chosen();
    if (!sel.length) return;
    const ordered = sel.some((i) => prio[i] !== 0);
    const files = sel.length === info.files.length && !ordered ? [] : sel;
    const size = sel.reduce((a, i) => a + info.files[i].size, 0);
    const id = await addDownload({ url: inc.url, filename: info.name, dir, headers, start, window: win?.label, size, torrentFiles: files, torrentPrio: ordered ? prio : [] });
    if (id == null) return;
    invoke("forget_confirm", { token });
    if (!start) { $("w-close").click(); return; }
    history.replaceState(null, "", `?id=${id}`);
    progressView(id);
  };
  $("c-later").onclick = () => add(false);
  $("c-start").onclick = () => add(true);
}

// ---------- progress / complete ----------
let current: Item | null = null, details = false, armedTimer = 0, unlisten: (() => void) | null = null;
async function progressView(id: number) {
  current = await invoke("get_item", { id });
  settings = await invoke("get_state").then((s) => s.settings).catch(() => null);
  extractDefault = !!settings?.extractArchives;
  remember = !!settings?.siteLimits?.[host(current.url).toLowerCase()];
  render();
  unlisten?.();
  unlisten = await listen("downloads", (e) => {
    const it = e.payload.find((i) => i.id === id);
    if (!it) { $("w-close").click(); return; }
    current = it;
    render();
  });
}

let layout = "", partSpeeds: PartSpeeds = new Map();

// ---------- the Speed limit and When done tabs ----------
let tab: "status" | "speed" | "done" = "status";
let settings: Settings | null = null, extractDefault = false, remember = false;
const LIMITS: [number, string][] = [[256, "256 KB/s"], [1024, "1 MB/s"], [5120, "5 MB/s"]];
const noWishes = () => ({ quiet: false, openFile: false, openFolder: false, unpack: null, then: "nothing" });
const check = (id: string, label: string, on: boolean) => `<label class="check"><input type="checkbox" id="${id}" ${on ? "checked" : ""}> ${label}</label>`;
function speedPane(it: Item) {
  return `${check("o-limit", "Limit this download", !!it.limitKib)}
    <div class="o-row"><label class="muted" for="o-kib">Maximum</label><input type="number" id="o-kib" min="1" step="1" value="${it.limitKib || 500}"><span>KB/s</span></div>
    <div class="o-row">${LIMITS.map(([kib, label]) => `<button class="btn sm" data-a="preset" data-kib="${kib}">${label}</button>`).join("")}</div>
    ${check("o-remember", "Remember for this site", remember)}`;
}
function donePane(it: Item) {
  const w = it.whenDone || noWishes();
  const archive = !Array.isArray(it.torrentFiles) && /\.(tar\.gz|tgz|tar|zip|7z)$/i.test(it.filename);
  return `${check("o-show", `Show "Download complete"`, !w.quiet)}${check("o-file", "Open the file", w.openFile)}${check("o-folder", "Open its folder", w.openFolder)}
    ${archive ? check("o-unpack", "Unpack the archive", w.unpack ?? extractDefault) : ""}
    <div class="o-row"><label class="muted" for="o-then">Then</label><select id="o-then">${[["nothing", "Do nothing"], ["close", "Exit SwiftDL"], ["sleep", "Sleep"], ["shutdown", "Shut down"]]
      .map(([v, label]) => `<option value="${v}" ${(w.then || "nothing") === v ? "selected" : ""}>${label}</option>`).join("")}</select></div>`;
}
// Saved as soon as something changes; only the open tab's fields are read.
function saveOptions() {
  const it = current;
  if (!it) return;
  const on = (id: string) => ($(id) as HTMLInputElement | null)?.checked;
  if ($("o-limit")) {
    it.limitKib = on("o-limit") ? Math.max(1, Math.round(Number($("o-kib").value)) || 500) : 0;
    remember = !!on("o-remember") && it.limitKib > 0;
  }
  if ($("o-then")) {
    it.whenDone = { quiet: !on("o-show"), openFile: !!on("o-file"), openFolder: !!on("o-folder"), unpack: on("o-unpack") ?? it.whenDone?.unpack ?? null, then: $("o-then").value };
  }
  invoke("set_options", { id: it.id, limitKib: it.limitKib || 0, whenDone: it.whenDone || noWishes(), remember }).catch(() => {});
  render();
}
view.addEventListener("change", (e) => { if ((e.target as HTMLElement).id.startsWith("o-")) saveOptions(); });
function render() {
  const it = current;
  if (!it) return;
  const cat = Array.isArray(it.torrentFiles) ? "Torrents" : it.category || catOf(it.filename);
  const pct = it.size ? Math.min(100, (it.downloaded / it.size) * 100) : it.status === "completed" ? 100 : 0;
  const eta = it.speed > 0 && it.size ? (it.size - it.downloaded) / it.speed : Infinity;

  // One card for every state; only the status line, bar colour, stats and
  // buttons change, so finishing a download feels like the same window.
  const state = it.status === "completed" ? "done" : it.status === "error" ? "error" : it.status === "downloading" ? "run" : "paused";
  const paused = state === "paused";
  const torrent = Array.isArray(it.torrentFiles);
  const media = !!it.format || torrent;
  // Only plain files go through the downloader that can hold to a limit.
  const tabbed = state === "run" || state === "paused";
  const limitable = !media && !/^ftps?:/i.test(it.url);
  const shownTab = !tabbed || (tab === "speed" && !limitable) ? "status" : tab;
  const showDetails = details && !media && tabbed && shownTab === "status";
  // The Terminal themes show the parts as a live log instead of a table.
  const term = !!document.documentElement.dataset.term;
  const key = `${state}:${showDetails}:${term}:${shownTab}`;
  if (layout !== key) {
    layout = key;
    const buttons = {
      run: `<button class="btn" data-a="cancel">Cancel</button><button class="btn" data-a="pause">Pause</button>`,
      paused: `<button class="btn" data-a="cancel">Cancel</button><button class="btn primary" data-a="resume">Resume</button>`,
      done: `<button class="btn" data-a="folder">Show in folder</button><button class="btn" data-a="close">Close</button><button class="btn primary" data-a="open">Open</button>`,
      error: `<button class="btn" data-a="close">Close</button><button class="btn primary" data-a="resume">Retry</button>`,
    }[state];
    view.innerHTML = `
      <div class="d-head">${glyph(cat, it.filename)}<div class="d-name"><b title="${esc(it.filename)}">${esc(it.filename)}</b><div class="d-sub" id="p-sub"></div></div></div>
      <div class="p-top"><span id="p-left"></span><span class="p-pct" id="p-pct"></span></div>
      <div class="segbar" id="p-bar"></div>
      <div class="p-meta" id="p-right"></div>
      ${!tabbed ? "" : `<div class="tabs" role="tablist">${[["status", "Status"], ...(limitable ? [["speed", "Speed limit"]] : []), ["done", "When done"]]
        .map(([v, label]) => `<button role="tab" aria-selected="${v === shownTab}" class="${v === shownTab ? "on" : ""}" data-a="tab" data-tab="${v}">${label}</button>`).join("")}</div>`}
      ${shownTab === "status" ? `<div class="kv" id="p-kv"></div>` : `<div class="o-pane">${shownTab === "speed" ? speedPane(it) : donePane(it)}</div>`}
      ${!showDetails ? "" : term
        ? `<div class="conn plog"><div class="plog-cmd"><b>$</b> parts --watch</div><div class="cscroll" id="p-rows"></div><div class="plog-map" id="p-map" aria-hidden="true"></div></div>`
        : `<div class="conn"><div class="cscroll"><table class="ctable"><thead><tr><th>Part</th><th>Size</th><th>Received</th><th>Status</th></tr></thead><tbody id="p-rows"></tbody></table></div></div>`}
      <div class="d-foot">
        ${!media && tabbed && shownTab === "status" ? `<button class="ghost-btn" data-a="details">${icon(showDetails ? "chevUp" : "chevDown")}${showDetails ? "Hide details" : "Show details"}</button>` : ""}
        <span class="grow"></span>${buttons}
      </div>`;
  }

  const dir = it.path.replace(/[\\/][^\\/]*$/, "");
  // Every byte is in but the file is still being put together or checked.
  const finishing = state === "run" && !!it.size && it.downloaded >= it.size;
  const status = {
    run: [it.note || (finishing ? "Finishing…" : media ? (it.downloaded ? "Downloading" : "Starting…") : it.connections ? "Downloading" : "Connecting…"), "var(--accent)"],
    paused: [it.status === "queued" ? it.note || "Waiting in queue" : "Paused", "var(--amber)"],
    done: ["Completed", "var(--green)"],
    error: [it.error || "Failed", "var(--red)"],
  }[state];
  setTitle(state === "done" ? "Download complete" : state === "error" ? "Download failed" : `${Math.floor(pct)}% · ${it.filename}`);
  $("p-sub").innerHTML = `<span class="st ${state === "error" ? "err" : ""}" title="${esc(status[0])}">${esc(status[0])}</span><span class="from">from ${esc(host(it.url))}</span>`;
  $("p-pct").textContent = it.size || state === "done" ? `${Math.floor(pct)}%` : "";
  // Still preparing (fetching the video tools): no numbers to show yet.
  const preparing = state === "run" && !!it.note && !it.downloaded;
  $("w-tray").hidden = state !== "run";
  $("p-left").textContent = preparing ? "" : state === "done" ? bytes(it.size) : it.size ? `${bytes(it.downloaded)} of ${bytes(it.size)}` : bytes(it.downloaded);
  const conns = it.connections ? `${it.connections} connection${it.connections === 1 ? "" : "s"}` : "";
  $("p-right").textContent = state === "run" && !finishing && !preparing ? [speed(it.speed), `${dur(eta)} left`, conns, it.limitKib && limitable ? "limited" : ""].filter(Boolean).join("   ·   ")
    : state === "done" ? `Finished ${whenFull(it.completedAt)}` : "";
  const bar = $("p-bar");
  bar.className = `segbar ${state} ${!it.size && state === "run" ? "indet" : ""}`;
  segBar(bar, null, undefined, pct);
  const row = (k: string, v: string, cls = "") => `<span class="k">${k}</span><span class="v"><span class="${cls}" title="${esc(v)}">${esc(v)}</span></span>`;
  const kv = row("Location", dir, "path") +
    (state === "done" ? "" : torrent ? row("Files", it.torrentFiles!.length ? `${it.torrentFiles!.length} selected` : "All") : media ? row("Quality", qualityLabel(it.format)) : row("Resume", it.resumable ? "Supported" : "Not supported by this server")) +
    row("Address", it.url);
  if ($("p-kv") && $("p-kv").innerHTML !== kv) $("p-kv").innerHTML = kv;

  const segs = (it.segments || []).filter(([s, , e]) => e > s);
  partSpeeds = state === "run" ? trackParts(partSpeeds, segs, performance.now()) : new Map();
  if (showDetails && term) {
    segs.sort((a, b) => a[0] - b[0]);
    const part = ([s, p, e]: [number, number, number]) => Math.min(100, ((p - s) / (e - s)) * 100);
    $("p-rows").innerHTML = segs.map((seg, n) => {
      const [s, p, e] = seg, done = p >= e, rate = partSpeeds.get(s)?.speed || 0;
      const note = done ? "done" : paused ? "hold" : rate ? speed(rate) : p > s ? "recv" : "wait";
      return `<div class="${done ? "done" : ""}"><span>${`[${n + 1}]`.padEnd(4)}</span> <b aria-hidden="true">${textBar(part(seg), 28)}</b> ${`${Math.floor(part(seg))}%`.padStart(4)}  ${bytes(e - s).padStart(8)}  <span class="note">${note}</span></div>`;
    }).join("") || `<div class="muted">${it.resumable ? "Parts appear once the download starts." : "This server doesn't allow splitting, so it uses one connection."}</div>`;
    // Each block is as wide as its part of the file.
    $("p-map").innerHTML = segs.map((seg) => `<i class="${seg[1] >= seg[2] ? "done" : ""}" style="flex-grow:${seg[2] - seg[0]};--got:${part(seg)}%"></i>`).join("");
  } else if (showDetails) {
    $("p-rows").innerHTML = segs.map(([s, p, e], n) => {
      const done = p >= e;
      return `<tr class="${done ? "done" : ""}"><td>${n + 1}</td><td>${bytes(e - s)}</td><td>${Math.floor(((p - s) / Math.max(1, e - s)) * 100)}%</td><td>${done ? "Done" : paused ? "Paused" : "Receiving"}</td></tr>`;
    }).join("") || `<tr><td colspan="4" class="muted">${it.resumable ? "Parts appear once the download starts." : "This server doesn't allow splitting, so it uses one connection."}</td></tr>`;
  }
}

function qualityLabel(format: string | null) {
  const h = /height=(\d+)/.exec(format || "");
  if (h) return `${h[1]}p`;
  if (/^ba/.test(format || "")) return "Audio only";
  if (/^hls/.test(format || "")) return "Chosen in the browser";
  return /^[\w-]+(\+[\w-]+)?$/.test(format || "") ? `Format ${format}` : "Best available";
}

view.addEventListener("click", async (e) => {
  const b = (e.target as HTMLElement & HTMLInputElement).closest<HTMLElement>("[data-a]");
  if (!b || !current) return;
  const id = current.id;
  switch (b.dataset.a) {
    case "details": details = !details; render(); break;
    case "tab": tab = b.dataset.tab as typeof tab; render(); break;
    case "preset": $("o-kib").value = b.dataset.kib!; ($("o-limit") as HTMLInputElement).checked = true; saveOptions(); break;
    case "pause": invoke("pause", { ids: [id] }); break;
    case "resume": layout = ""; invoke("resume", { ids: [id] }); break;
    case "open": invoke("open_file", { id }); $("w-close").click(); break;
    case "folder": invoke("open_folder", { id }); $("w-close").click(); break;
    case "close": $("w-close").click(); break;
    case "cancel":
      // Ask twice instead of a second dialog: the button arms for 3 s.
      if (!b.classList.contains("armed")) {
        b.classList.add("armed"); b.textContent = "Cancel download?";
        clearTimeout(armedTimer);
        armedTimer = window.setTimeout(() => { b.classList.remove("armed"); b.textContent = "Cancel"; }, 3000);
      } else {
        await invoke("remove", { ids: [id], deleteFiles: false });
        $("w-close").click();
      }
      break;
  }
});

// Theme: the saved choice, and any change made in Settings while open.
invoke("get_state").then((s) => window.setTheme(s.settings)).catch(() => {});
listen("settings", (e) => window.setTheme(e.payload));

if (params.has("confirm")) confirmView(Number(params.get("confirm")));
else if (params.has("id")) progressView(Number(params.get("id")));
