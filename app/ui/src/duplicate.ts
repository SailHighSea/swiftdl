// The "already in your list" line shown before a link is added again.
import { invoke } from "./api";

/** Puts the warning for `url` just before `before`, or takes an old one away. */
export async function warnDuplicate(before: Element | null, url: string) {
  const parent = before?.parentElement;
  if (!parent) return;
  let line = parent.querySelector<HTMLElement>(":scope > .dup-note");
  if (!line) {
    line = document.createElement("p");
    line.className = "dup-note";
    line.setAttribute("role", "status");
    parent.insertBefore(line, before);
  }
  line.dataset.url = url;
  line.hidden = true;
  const note = url ? await invoke("duplicate_note", { url }).catch(() => null) : null;
  // The address may have changed while asking.
  if (!note || line.dataset.url !== url) return;
  line.textContent = note;
  line.hidden = false;
}
