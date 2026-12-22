// The keys that work without Ctrl: Esc, which closes what is on top, and
// the single letters of the plot.

import { useEffect, useRef } from "react";

interface Closable {
  close: () => void;
  /** A menu or a small box: Esc closes it even while its field is typed in. */
  small: boolean;
}

/** What Esc can close, the last opened at the end. */
const opened: Closable[] = [];

const NOT_TEXT = /^(button|checkbox|color|file|image|radio|range|reset|submit)$/;

/** The field being typed in, if the keys go to one. */
function textField(target: EventTarget | null): HTMLInputElement | HTMLTextAreaElement | null {
  if (target instanceof HTMLTextAreaElement) return target;
  return target instanceof HTMLInputElement && !NOT_TEXT.test(target.type) ? target : null;
}

/** The list of a select is dropped down. Older browsers cannot tell. */
function listOpen(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLSelectElement)) return false;
  try {
    return target.matches(":open");
  } catch {
    return false;
  }
}

function onEscape(event: KeyboardEvent): void {
  if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
  const top = opened[opened.length - 1];
  if (top === undefined || listOpen(event.target)) return;
  const field = top.small ? null : textField(event.target);
  // A field with something in it is left first. The next Esc closes.
  if (field !== null && field.value !== "") field.blur();
  else top.close();
}

/**
 * Closes a screen, a window or a menu with Esc while it is open. Only the
 * one opened last closes, so Esc goes back one step at a time.
 */
export function useEscape(open: boolean, close: () => void, small = false): void {
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => {
    if (!open) return;
    const entry: Closable = { close: () => latest.current(), small };
    if (opened.length === 0) window.addEventListener("keydown", onEscape);
    opened.push(entry);
    return () => {
      opened.splice(opened.indexOf(entry), 1);
      if (opened.length === 0) window.removeEventListener("keydown", onEscape);
    };
  }, [open, small]);
}

/**
 * The letter or sign pressed on its own, in lower case, or null when the
 * key is not a shortcut: with Ctrl or Alt, in a field or a select, or
 * while something is open over the plot.
 */
export function plainKey(event: KeyboardEvent): string | null {
  if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented || event.isComposing) return null;
  if (opened.length > 0 || textField(event.target) !== null || event.target instanceof HTMLSelectElement) return null;
  return event.key.length === 1 ? event.key.toLowerCase() : null;
}
