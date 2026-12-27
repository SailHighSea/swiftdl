// Checks for the UI's pure helpers. Run from the repository root after `npm install` in app.
const fs = require("fs"), vm = require("vm"), assert = require("assert");
const ts = require("../app/node_modules/typescript");

const js = ts.transpileModule(fs.readFileSync("app/ui/src/util.ts", "utf8"), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const module_ = { exports: {} };
vm.runInNewContext(js, { module: module_, exports: module_.exports, URL });
const { isMissing, rowAction, typeGlyph, textBar, textSpark, termState, trackParts } = module_.exports;

// The Missing filter: only finished downloads whose file is gone.
const gone = new Set([1, 2]);
assert.equal(isMissing({ id: 1, status: "completed" }, gone), true);
assert.equal(isMissing({ id: 3, status: "completed" }, gone), false);
assert.equal(isMissing({ id: 2, status: "downloading" }, gone), false);
// The button at the end of each row does what that row's status allows.
assert.deepEqual(["downloading", "queued", "paused", "error", "completed"].map((s) => rowAction(s)[0]), ["pause", "pause", "resume", "resume", "folder"]);
// The Terminal theme's characters; a category of the user's own gets the plain dot.
assert.deepEqual(["all", "Programs", "Compressed", "Ebooks"].map(typeGlyph), ["≡", ">_", "▤", "·"]);

// Theme, mode and material; "saved" is what the machine remembers.
const themeJs = ts.transpileModule(fs.readFileSync("app/ui/src/theme.ts", "utf8"), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const system = { matches: true, addEventListener() {} };
function themed(saved = {}, pathname = "/index.html") {
  const root = { dataset: {} }, sent = [], moved = [];
  const window_ = { __TAURI__: { core: { invoke: (cmd, args) => { sent.push([cmd, args.material, args.dark]); return Promise.resolve(); } } } };
  vm.runInNewContext(themeJs, {
    document: { documentElement: root }, matchMedia: () => system, window: window_,
    navigator: { userAgent: "Windows NT 10.0" }, location: { pathname, search: "?x", replace: (to) => moved.push(to) },
    localStorage: { getItem: (k) => saved[k] ?? null, setItem: (k, v) => { saved[k] = v; } },
  });
  const set = (look, theme = "system", material = "acrylic") => window_.setTheme({ look, theme, material });
  return { root, sent, moved, window: window_, set, shown: () => ({ ...root.dataset }) };
}
const t = themed();
assert.deepEqual(t.shown(), { theme: "dark", term: "1", material: "acrylic" }); // the default
assert.deepEqual(t.sent, [["set_material", "acrylic", null]]);
system.matches = false;
t.set("terminal");
assert.deepEqual(t.shown(), { theme: "light", term: "1", material: "acrylic" });
t.set("default", "dark", "mica");
assert.deepEqual(t.shown(), { theme: "dark", material: "mica" });
assert.deepEqual(t.sent.at(-1), ["set_material", "mica", true]);
t.set("win98", "dark", "mica"); // classic themes are light and opaque
assert.deepEqual(t.shown(), { theme: "win98", retro: "1", material: "solid" });
t.set("x", "x", "x");
assert.deepEqual(t.shown(), { theme: "light", term: "1", material: "acrylic" });
// One value used to hold the theme and the mode.
assert.deepEqual(themed({ theme: "terminal-dark" }).shown(), { theme: "dark", term: "1", material: "acrylic" });
assert.deepEqual(themed({ theme: "dark" }).shown(), { theme: "dark", material: "acrylic" });
assert.deepEqual(themed({ theme: "cde" }).shown(), { theme: "cde", retro: "1", material: "solid" });
// The Panel theme has its own page; only the main window moves to it.
assert.deepEqual(themed({ look: "panel" }).moved, ["panel.html?x"]);
assert.deepEqual(themed({ look: "panel" }, "/panel.html").moved, []);
assert.deepEqual(themed({ look: "panel" }, "/panel.html").shown(), { theme: "light", material: "solid" });
assert.deepEqual(themed({ look: "panel" }, "/panel-download.html").moved, []);
const back = themed({ look: "panel" }, "/panel.html");
back.window.showLayout("win98");
assert.deepEqual(back.moved, ["index.html?x"]);
// The small download window stays solid and leaves the backdrop alone.
const small = themed({}, "/download.html");
assert.equal(small.shown().material, "solid");
assert.deepEqual(small.sent, []);
// Terminal progress and speed history in characters.
assert.deepEqual([0, 38, 100, 140].map((p) => textBar(p)), ["░░░░░░░░░░", "███░░░░░░░", "██████████", "██████████"]);
assert.equal(textSpark([0, 7, 14]), "▁▅█");
assert.equal(textSpark([0, 0]), "▁▁");
assert.deepEqual(["downloading", "completed", "queued", "paused", "error"].map((s) => termState(s, "38%")), ["38%", "ok", "wait", "hold", "err"]);
assert.equal(termState("queued", "0%", 2), "wait #2");
assert.equal(termState("downloading", "12 MB"), "12 MB"); // total size unknown
assert.equal(textBar(50, 28).length, 28);
let speeds = trackParts(new Map(), [[0, 100, 1000]], 0);
assert.equal(speeds.get(0).speed, 0);
speeds = trackParts(speeds, [[0, 600, 1000], [1000, 1000, 2000]], 500);
assert.equal(speeds.get(0).speed, 1000);
assert.equal(speeds.get(1000).speed, 0); // a part that has just appeared
assert.equal(trackParts(speeds, [[0, 700, 1000]], 550).get(0).speed, 1000); // too soon to re-measure
// The logo is shipped from three places; they must stay the same drawing.
const logos = ["app/icon.svg", "app/ui/public/logo.svg", "extension/logo.svg"].map((p) => require("fs").readFileSync(require("path").join(__dirname, "..", p), "utf8"));
assert.equal(new Set(logos).size, 1);
// The text-field style must not stretch the "Embed in video" checkbox, and the
// slow-page note goes once the video's details are in.
assert.match(fs.readFileSync("app/ui/src/download.css", "utf8"), /\.kv \.v input:where\(:not\(\[type="checkbox"\]\)\) \{ width: 100%/);
assert.match(fs.readFileSync("app/ui/src/download.ts", "utf8"), /clearTimeout\(slow\);\s+\$\("c-first"\)\.hidden = true;/);
assert.match(fs.readFileSync("app/ui/src/download.ts", "utf8"), /bytes\(e - s\)\.padStart\(8\)/); // each logged part shows its size
// The download window's two per-download tabs save through one command.
for (const want of [/"Speed limit"/, /"When done"/, /invoke\("set_options"/]) assert.match(fs.readFileSync("app/ui/src/download.ts", "utf8"), want);
console.log("UI tests passed");
