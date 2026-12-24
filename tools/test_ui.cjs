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

// System is Terminal following the computer; other themes drop its marker.
const root = { dataset: {} }, system = { matches: true, addEventListener() {} }, window_ = {};
vm.runInNewContext(ts.transpileModule(fs.readFileSync("app/ui/src/theme.ts", "utf8"), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText, {
  document: { documentElement: root }, matchMedia: () => system, localStorage: { getItem: () => null, setItem() {} }, window: window_,
});
assert.deepEqual({ ...root.dataset }, { theme: "dark", term: "1" });
system.matches = false;
window_.setTheme("system"); // the Terminal look, following the computer
assert.deepEqual({ ...root.dataset }, { theme: "light", term: "1" });
window_.setTheme("terminal-dark");
assert.deepEqual({ ...root.dataset }, { theme: "dark", term: "1" });
system.matches = true;
window_.setTheme("terminal-light");
assert.deepEqual({ ...root.dataset }, { theme: "light", term: "1" });
window_.setTheme("terminal"); // an older saved choice
assert.deepEqual({ ...root.dataset }, { theme: "dark", term: "1" });
window_.setTheme("light");
assert.deepEqual({ ...root.dataset }, { theme: "light" });
window_.setTheme("");
assert.deepEqual({ ...root.dataset }, { theme: "dark", term: "1" }); // System is the default
window_.setTheme("win98");
assert.deepEqual({ ...root.dataset }, { theme: "win98", retro: "1" });
window_.setTheme("dark");
assert.deepEqual({ ...root.dataset }, { theme: "dark" });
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
console.log("UI tests passed");
