// The theme, mode and material pickers, the same in both layouts' Settings and
// welcome dialogs.
import "./looks.css";
import { $ } from "./api";
import type { Settings } from "./api";

export type Appearance = { look: string; theme: string; material: string };
const LOOKS: [string, string][] = [
  ["terminal", "Terminal"], ["default", "Default"], ["panel", "Panel"], ["flat98", "Flat 98"], ["win98", "Win98"],
  ["system7", "Mac System 7"], ["platinum", "Mac Platinum"], ["cde", "Linux CDE"], ["gnome2", "Linux GNOME 2"],
];
const choices = (list: [string, string][]) => list.map(([v, label]) => `<button type="button" data-v="${v}">${label}</button>`).join("");
export function buildPickers() {
  // The theme is picked from a picture of each.
  const cards = LOOKS.map(([v, label]) =>
    `<button type="button" data-v="${v}"><span class="picture of-${v}" aria-hidden="true"><span>${v === "terminal" ? "~/_" : ""}</span><i></i><i></i></span><span>${label}</span></button>`).join("");
  for (const id of ["set-look", "welcome-look"]) $(id).innerHTML = cards;
  for (const id of ["set-theme", "welcome-theme"]) $(id).innerHTML = choices([["system", "Auto"], ["light", "Light"], ["dark", "Dark"]]);
  $("set-material").innerHTML = choices([["acrylic", "Acrylic"], ["mica", "Mica"], ["micaalt", "Mica Alt"], ["solid", "Solid"]]);
  $("row-material").hidden = !navigator.userAgent.includes("Windows");
}
export const appearanceOf = (s: Settings): Appearance => ({ look: s.look || "terminal", theme: s.theme || "system", material: s.material || "acrylic" });
export function renderAppearance(prefix: "set" | "welcome", a: Appearance) {
  // Panel is opaque; the classic themes are opaque and light only.
  const panel = a.look === "panel", classic = !panel && a.look !== "terminal" && a.look !== "default";
  for (const [key, value] of Object.entries(a)) {
    const group = document.getElementById(`${prefix}-${key}`);
    group?.querySelectorAll<HTMLButtonElement>("[data-v]").forEach((b) => {
      b.classList.toggle("on", b.dataset.v === value);
      b.setAttribute("aria-pressed", String(b.dataset.v === value));
      b.disabled = (classic && key !== "look") || (panel && key === "material");
    });
  }
}
export function onAppearance(prefix: "set" | "welcome", pick: (key: keyof Appearance, value: string) => void) {
  for (const key of ["look", "theme", "material"] as const) {
    document.getElementById(`${prefix}-${key}`)?.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLElement>("[data-v]");
      if (b) pick(key, b.dataset.v!);
    });
  }
}
