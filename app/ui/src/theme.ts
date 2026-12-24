// "system" (the default) is the Terminal look, light or dark as the operating
// system is; "terminal-light" and "terminal-dark" hold it to one. All three mark
// data-term. "light" and "dark" are the plain look, and the classic themes (Flat
// 98, Win98, Mac System 7, Mac Platinum, Linux CDE, Linux GNOME 2) are set by
// name (Settings > General > Appearance; see themes.css). Inlined into each
// page's <head> at build time (see vite.config.ts), so it runs before the page
// draws, using the last choice remembered on this machine: a window never
// flashes the wrong theme. The app then confirms it from its settings.

const RETRO = ["flat98", "win98", "system7", "platinum", "cde", "gnome2"];
const media = matchMedia("(prefers-color-scheme: dark)");

// System is the default: a new install, or a value this build does not know
// (including "terminal", which used to be a choice of its own).
let pref = "system";
try {
  pref = localStorage.getItem("theme") || "system";
} catch {
  // Storage can be unavailable; use the default.
}

if (pref === "terminal") pref = "system";

const apply = () => {
  const root = document.documentElement;
  if (RETRO.includes(pref)) {
    root.dataset.theme = pref;
    root.dataset.retro = "1";
    delete root.dataset.term;
    return;
  }
  delete root.dataset.retro;
  if (pref !== "light" && pref !== "dark") root.dataset.term = "1";
  else delete root.dataset.term;
  const dark = pref === "dark" || pref === "terminal-dark" || (pref === "system" && media.matches);
  root.dataset.theme = dark ? "dark" : "light";
};
media.addEventListener("change", apply);

window.setTheme = (next: string) => {
  pref = ["system", "light", "dark", "terminal-light", "terminal-dark", ...RETRO].includes(next) ? next : "system";
  try { localStorage.setItem("theme", pref); } catch { /* not remembered, still applied */ }
  apply();
};
apply();
