// Appearance is three choices (Settings > General): the theme ("terminal", the
// default, "default" for the plain look, or a classic one; see themes.css), the
// mode ("system", "light" or "dark") and the window material ("acrylic",
// "mica", "micaalt" or "solid"). On <html>, data-theme is "light" or "dark" (a
// classic theme's name, with data-retro), data-term marks the Terminal theme
// and data-material the backdrop. Inlined into each page's <head> at build time
// (see vite.config.ts), so it runs before the page draws, using the last choice
// remembered on this machine: a window never flashes the wrong theme. The app
// then confirms it from its settings.

const RETRO = ["flat98", "win98", "system7", "platinum", "cde", "gnome2"];
const LOOKS = ["terminal", "default", "panel", ...RETRO];
const MODES = ["system", "light", "dark"];
const MATERIALS = ["acrylic", "mica", "micaalt", "solid"];
const media = matchMedia("(prefers-color-scheme: dark)");
// Materials are Windows backdrops behind the main window. The small download
// windows draw their own card on nothing, so they stay solid.
const backdrop = navigator.userAgent.includes("Windows") && !location.pathname.endsWith("download.html");

const stored = (key: string) => {
  try { return localStorage.getItem(key) || ""; } catch { return ""; }
};
let look = stored("look");
let mode = stored("theme");
let material = stored("material");
// Before 0.6.8 one value held both the theme and the mode.
if (!look) {
  if (mode === "light" || mode === "dark") look = "default";
  else if (RETRO.includes(mode)) look = mode;
  if (mode.startsWith("terminal-")) mode = mode.slice("terminal-".length);
}

const known = (value: string, list: string[]) => (list.includes(value) ? value : list[0]);
// What the window was last told, so it is only told of changes.
let sent = "";

const apply = () => {
  const root = document.documentElement;
  const retro = RETRO.includes(look);
  if (retro) {
    root.dataset.theme = look;
    root.dataset.retro = "1";
  } else {
    delete root.dataset.retro;
    root.dataset.theme = mode === "dark" || (mode === "system" && media.matches) ? "dark" : "light";
  }
  if (look === "terminal") root.dataset.term = "1";
  else delete root.dataset.term;

  // The Panel theme draws its own opaque window.
  const shown = retro || look === "panel" || !backdrop ? "solid" : material;
  root.dataset.material = shown;
  if (!backdrop) return;
  // The backdrop takes its tint from the window's theme; null follows Windows.
  const dark = retro ? false : mode === "system" ? null : mode === "dark";
  const next = `${shown} ${dark}`;
  if (next === sent) return;
  sent = next;
  window.__TAURI__?.core.invoke("set_material", { material: shown, dark }).catch(() => {
    root.dataset.material = "solid";
  });
};
media.addEventListener("change", apply);

// The Panel theme is a layout of its own, on its own page. Only the main
// window moves; the app opens the right download window itself.
window.showLayout = (next) => {
  const panel = next === "panel";
  const page = location.pathname.split("/").pop() || "index.html";
  if (page.endsWith("download.html") || panel === (page === "panel.html")) return;
  try { localStorage.setItem("look", next); } catch { /* the app says again */ }
  location.replace((panel ? "panel.html" : "index.html") + location.search);
};

window.setTheme = (next) => {
  look = known(next.look, LOOKS);
  mode = known(next.theme, MODES);
  material = known(next.material, MATERIALS);
  try {
    localStorage.setItem("look", look);
    localStorage.setItem("theme", mode);
    localStorage.setItem("material", material);
  } catch { /* not remembered, still applied */ }
  apply();
};

look = known(look, LOOKS);
mode = known(mode, MODES);
material = known(material, MATERIALS);
apply();
window.showLayout(look);
