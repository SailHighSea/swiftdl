// How things move. Everything here does nothing (or jumps straight to the
// end) when the system asks for reduced motion.

const reduced = matchMedia("(prefers-reduced-motion: reduce)");
export const calm = () => reduced.matches;
export const EASE = "cubic-bezier(.2, .9, .25, 1)";
export const TIME = 420;
export const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, calm() ? 0 : ms));

/** One highlight that slides to the chosen button, instead of each button
 *  lighting up by itself. Follows the `.on` class, so whatever sets that class
 *  needs to know nothing about it. */
export function glide(box: HTMLElement) {
  const bar = document.createElement("span");
  bar.className = "glide";
  bar.setAttribute("aria-hidden", "true");
  let placed = false;
  const move = (still: boolean) => {
    if (bar.parentNode !== box) { box.prepend(bar); placed = false; }
    const on = box.querySelector<HTMLElement>(".on");
    if (!on?.offsetWidth) { bar.style.opacity = "0"; placed = false; return; }
    if (still || !placed) bar.style.transition = "none";
    Object.assign(bar.style, { opacity: "1", width: `${on.offsetWidth}px`, height: `${on.offsetHeight}px`, transform: `translate(${on.offsetLeft}px, ${on.offsetTop}px)` });
    if (bar.style.transition) { void bar.offsetWidth; bar.style.transition = ""; }
    placed = true;
  };
  new MutationObserver((all) => { if (all.some((m) => m.target !== bar)) move(false); })
    .observe(box, { subtree: true, childList: true, attributes: true, attributeFilter: ["class", "hidden"] });
  // Shown for the first time, or the window changed size: no sliding.
  new ResizeObserver(() => move(true)).observe(box);
}

type Box = { left: number; top: number; width: number; height: number };
const app = () => document.querySelector<HTMLElement>(".app");
/** Where an element will be once the page behind a dialog is back at full size. */
function restingBox(el: HTMLElement): Box {
  const a = app();
  if (!a?.contains(el)) return el.getBoundingClientRect();
  const was = a.style.cssText;
  a.style.transition = "none"; a.style.transform = "none";
  const { left, top, width, height } = el.getBoundingClientRect();
  a.style.cssText = was;
  return { left, top, width, height };
}
const onScreen = (b: Box) => b.width > 0 && b.height > 0 && b.top < innerHeight && b.top + b.height > 0;

const origin = new WeakMap<HTMLDialogElement, HTMLElement>();
const opening = new WeakMap<HTMLDialogElement, Promise<void>>();
const leaving = new WeakSet<HTMLDialogElement>();
const frame = (b: Box, radius: number): Keyframe => ({ left: `${b.left}px`, top: `${b.top}px`, width: `${b.width}px`, height: `${b.height}px`, borderRadius: `${radius}px` });

/** Holds a dialog's content at its full size while the dialog around it changes size. */
function hold(dlg: HTMLDialogElement, size: Box) {
  const inner = dlg.firstElementChild as HTMLElement;
  dlg.classList.add("morph");
  Object.assign(inner.style, { width: `${size.width}px`, height: `${size.height}px` });
  return () => { dlg.classList.remove("morph"); inner.style.width = inner.style.height = ""; };
}

/** Opens a dialog. With `from`, it grows out of that button. */
export function enter(dlg: HTMLDialogElement, from?: HTMLElement | null) {
  if (dlg.open) return;
  const start = from?.getBoundingClientRect();
  dlg.showModal();
  app()?.classList.add("back");
  // However it closes, the page comes back once no window is left.
  dlg.addEventListener("close", () => { if (!document.querySelector("dialog[open]")) app()?.classList.remove("back"); }, { once: true });
  origin.delete(dlg);
  if (!from || !start || !onScreen(start)) return;
  origin.set(dlg, from);
  if (calm()) return;
  const end = dlg.getBoundingClientRect();
  const release = hold(dlg, end);
  const move = dlg.animate([frame(start, 10), frame(end, 18)], { duration: TIME, easing: EASE, fill: "both" });
  (dlg.firstElementChild as HTMLElement).animate([{ opacity: 0 }, { opacity: 1 }], { duration: 220, delay: 60, fill: "backwards" });
  opening.set(dlg, wait(TIME).then(() => { opening.delete(dlg); if (!leaving.has(dlg)) { move.cancel(); release(); } }));
}
/** Done once a dialog has finished growing, so its content can change size. */
export const settled = (dlg: HTMLDialogElement): Promise<void> => opening.get(dlg) || Promise.resolve();

/** Closes a dialog: back into its button, or into `into` (a new download's row). */
export async function leave(dlg: HTMLDialogElement, into?: HTMLElement | null) {
  if (!dlg.open || leaving.has(dlg)) return;
  const goal = into || origin.get(dlg);
  const end = goal && restingBox(goal);
  // A dialog opened from another one (Settings) leaves the page as it is.
  const a = app(), last = document.querySelectorAll("dialog[open]").length < 2;
  if (last) a?.classList.remove("back");
  if (last && goal && !calm()) a?.animate([{ transform: "scale(.985)" }, { transform: "none" }], { duration: TIME, easing: EASE });
  if (calm()) return dlg.close();
  leaving.add(dlg);
  dlg.classList.add("out");
  const start = dlg.getBoundingClientRect();
  let release = () => {}, time = 160;
  const moves: Animation[] = [];
  if (end && onScreen(end)) {
    time = into ? 360 : 280;
    dlg.getAnimations().forEach((a) => a.cancel());
    release = hold(dlg, start);
    moves.push(dlg.animate([frame(start, 18), frame(end, into ? 12 : 10)], { duration: time, easing: EASE, fill: "forwards" }),
      dlg.animate([{ opacity: 1 }, { opacity: 1, offset: .55 }, { opacity: 0 }], { duration: time, fill: "forwards" }),
      (dlg.firstElementChild as HTMLElement).animate([{ opacity: 1 }, { opacity: 0 }], { duration: 130, fill: "forwards" }));
  } else moves.push(dlg.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateY(6px) scale(.985)" }], { duration: time, easing: "ease-in", fill: "forwards" }));
  await wait(time);
  dlg.close();
  moves.forEach((a) => a.cancel());
  release();
  dlg.classList.remove("out");
  leaving.delete(dlg);
}

let gliding: Animation[] = [];
/** A list whose rows are kept and moved, never redrawn: what moved glides to
 *  its place, what is new fades in, what left fades out underneath. */
export function reorder(list: HTMLElement, want: HTMLElement[], still: boolean) {
  const had = ([...list.children] as HTMLElement[]).filter((e) => !e.dataset.ghost);
  const keep = new Set(want), focus = document.activeElement as HTMLElement | null;
  const seen = (top: number, h: number) => top < innerHeight && top + h > 0;
  const first = new Map<HTMLElement, DOMRect>();
  if (!still) for (const e of had) first.set(e, e.getBoundingClientRect());
  const top = list.getBoundingClientRect().top;
  for (const e of had) {
    if (keep.has(e)) continue;
    const r = first.get(e);
    if (r && seen(r.top, r.height)) {
      const ghost = e.cloneNode(true) as HTMLElement;
      ghost.dataset.ghost = "1"; ghost.inert = true;
      Object.assign(ghost.style, { position: "absolute", left: "0", right: "0", top: `${r.top - top}px` });
      list.append(ghost);
      ghost.animate([{ opacity: 1 }, { opacity: 0, transform: "scale(.97)" }], { duration: 200, fill: "forwards" });
      setTimeout(() => ghost.remove(), 210);
    }
    e.remove();
  }
  let next = list.firstElementChild;
  for (const e of want) { if (e === next) next = next.nextElementSibling; else list.insertBefore(e, next); }
  if (focus && focus !== document.activeElement && list.contains(focus)) focus.focus({ preventScroll: true });
  if (still) { list.querySelectorAll("[data-ghost]").forEach((g) => g.remove()); return; }
  // Read every place first, then animate, so the page is laid out only once.
  for (const a of gliding) a.cancel();
  gliding = [];
  const last = want.map((e) => e.getBoundingClientRect());
  want.forEach((e, n) => {
    const from = first.get(e), to = last[n];
    if (!from) { if (seen(to.top, to.height)) e.animate([{ opacity: 0, transform: "translateY(10px)" }, { opacity: 1, transform: "none" }], { duration: 300, easing: EASE }); return; }
    const d = from.top - to.top;
    if (Math.abs(d) > 1 && (seen(from.top, from.height) || seen(to.top, to.height))) gliding.push(e.animate([{ transform: `translateY(${d}px)` }, { transform: "none" }], { duration: TIME, easing: EASE }));
  });
}
