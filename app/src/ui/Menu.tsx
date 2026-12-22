import { type ReactNode, useEffect, useRef, useState } from "react";
import { ChevronIcon } from "./icons";

export interface MenuItem {
  label: string;
  hint?: string;
  icon?: ReactNode;
  disabled?: boolean;
  /** Says more, on hover. */
  title?: string;
  /** What the item opens is open now. */
  on?: boolean;
  run: () => void;
}

/** Items under a heading of their own. */
export interface MenuSection {
  heading: string;
  items: MenuItem[];
}

/** A button that opens a short list of actions. */
export function Menu({
  label,
  icon,
  items,
  primary = false,
  on = false,
  align = "left",
}: {
  label: string;
  icon?: ReactNode;
  items: MenuItem[] | MenuSection[];
  primary?: boolean;
  /** Something the menu opened is on screen. */
  on?: boolean;
  align?: "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (event: Event) => {
      if (event instanceof KeyboardEvent ? event.key === "Escape" : !root.current?.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", close);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", close);
    };
  }, [open]);

  const row = (item: MenuItem) => (
    <button
      key={item.label}
      type="button"
      role="menuitem"
      className={item.on ? "menu-item on" : "menu-item"}
      aria-current={item.on ? "page" : undefined}
      title={item.title}
      disabled={item.disabled}
      onClick={() => {
        setOpen(false);
        item.run();
      }}
    >
      <span className="menu-icon">{item.icon}</span>
      <span className="menu-label">{item.label}</span>
      {item.hint && <kbd>{item.hint}</kbd>}
    </button>
  );

  return (
    <div className="menu" ref={root}>
      <button
        type="button"
        className={primary ? "button primary" : on ? "button on" : "button"}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {icon}
        <span>{label}</span>
        <ChevronIcon />
      </button>
      {open && (
        <div className={`menu-list ${align}`} role="menu">
          {items.map((item) =>
            "heading" in item ? (
              <div key={item.heading} role="group" aria-label={item.heading} className="menu-section">
                <div className="menu-heading" aria-hidden="true">
                  {item.heading}
                </div>
                {item.items.map(row)}
              </div>
            ) : (
              row(item)
            ),
          )}
        </div>
      )}
    </div>
  );
}
