import { Fragment, type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import { TwistIcon } from "./panelIcons";

interface PopupEntry {
  label: string;
  hint?: string;
  disabled?: boolean;
  /** Draws a line above the item. */
  divided?: boolean;
}

export interface PopupAction extends PopupEntry {
  /** For an action that takes something away. */
  danger?: boolean;
  run: () => void;
}

/** A heading that opens in place to show its own actions. */
export interface PopupGroup extends PopupEntry {
  items: PopupAction[];
}

export type PopupItem = PopupAction | PopupGroup;

/**
 * A short list of actions at a point of the window, for a right-click. It
 * moves itself inside the window, and closes on a click elsewhere, on
 * Escape and when the window changes. Groups open in place, one at a time,
 * with a click or the right arrow key.
 */
export function PopupMenu({
  x,
  y,
  label,
  items,
  onClose,
}: {
  x: number;
  y: number;
  label: string;
  items: PopupItem[];
  onClose: () => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ left: x, top: y });
  /** The label of the group that is open. */
  const [open, setOpen] = useState<string | null>(null);

  // An open group makes the menu taller, so it is placed again then.
  useLayoutEffect(() => {
    const box = root.current?.getBoundingClientRect();
    if (box === undefined) return;
    setAt({
      left: Math.max(4, Math.min(x, window.innerWidth - box.width - 4)),
      top: Math.max(4, Math.min(y, window.innerHeight - box.height - 4)),
    });
  }, [x, y, open]);

  useLayoutEffect(() => {
    root.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, [x, y]);

  useEffect(() => {
    const outside = (event: Event) => {
      if (!root.current?.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", outside, true);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", outside, true);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    // The keys stay with the menu: the list under it must not act on them too.
    event.stopPropagation();
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      onClose();
      return;
    }
    if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
      event.preventDefault();
      const label = (document.activeElement as HTMLElement | null)?.dataset.group;
      if (label === undefined) return;
      if (event.key === "ArrowRight") setOpen(label);
      else if (open === label) {
        // From inside the group, back to its heading.
        root.current?.querySelector<HTMLButtonElement>("button[aria-expanded=true]")?.focus();
        setOpen(null);
      }
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const buttons = [...(root.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
    if (buttons.length === 0) return;
    const from = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const step = event.key === "ArrowDown" ? 1 : -1;
    buttons[(from + step + buttons.length) % buttons.length]?.focus();
  };

  const action = (item: PopupAction, key: number, group?: string) => (
    <button
      key={key}
      type="button"
      role="menuitem"
      data-group={group}
      className={`menu-item${item.danger ? " danger" : ""}${item.divided ? " divided" : ""}`}
      disabled={item.disabled}
      onClick={() => {
        onClose();
        item.run();
      }}
    >
      <span className="menu-label">{item.label}</span>
      {item.hint && <kbd>{item.hint}</kbd>}
    </button>
  );

  return (
    <div
      ref={root}
      className="menu-list popup"
      role="menu"
      aria-label={label}
      style={at}
      onKeyDown={onKey}
      onContextMenu={(event) => event.preventDefault()}
    >
      {items.map((item, index) => {
        if (!("items" in item)) return action(item, index);
        const opened = open === item.label && !item.disabled;
        return (
          <Fragment key={index}>
            <button
              type="button"
              role="menuitem"
              data-group={item.label}
              aria-expanded={opened}
              className={`menu-item menu-group${opened ? " open" : ""}${item.divided ? " divided" : ""}`}
              disabled={item.disabled}
              onClick={() => setOpen(opened ? null : item.label)}
            >
              <span className="menu-label">{item.label}</span>
              {item.hint && <kbd>{item.hint}</kbd>}
              <TwistIcon />
            </button>
            {opened && (
              <div role="group" aria-label={item.label} className="menu-sub">
                {item.items.map((child, at) => action(child, at, item.label))}
              </div>
            )}
          </Fragment>
        );
      })}
    </div>
  );
}
