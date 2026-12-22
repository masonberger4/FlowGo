import { useEffect, useRef } from "react";
import { TOOLS } from "./gateTools";
import { CloseIcon } from "./icons";
import { useEscape } from "./keys";
import "../styles/shortcuts.css";

const KEYS: { name: string; key: string }[] = [
  ...TOOLS.map(({ name, key }) => ({ name, key })),
  { name: "Next sample", key: "N" },
  { name: "Previous sample", key: "Shift+N" },
  { name: "Undo", key: "Ctrl+Z" },
  { name: "Redo", key: "Ctrl+Y" },
];

/** The list of keyboard shortcuts, opened with "?". */
export function Shortcuts({ onClose }: { onClose: () => void }) {
  const closeButton = useRef<HTMLButtonElement>(null);
  useEscape(true, onClose);

  // The keys leave the plot, where Delete would remove a gate under the list.
  useEffect(() => {
    const before = document.activeElement;
    closeButton.current?.focus();
    return () => {
      if (before instanceof HTMLElement) before.focus();
    };
  }, []);

  return (
    <div className="fj-veil" onPointerDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className="fj-sheet shortcuts" role="dialog" aria-modal="true" aria-label="Keyboard shortcuts">
        <header className="fj-head">
          <div className="fj-title">
            <h2>Keyboard shortcuts</h2>
          </div>
          <button ref={closeButton} type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={onClose}>
            <CloseIcon />
          </button>
        </header>
        <dl className="shortcuts-list">
          {KEYS.map(({ name, key }) => (
            <div key={name}>
              <dt>{name}</dt>
              <dd>
                <kbd>{key}</kbd>
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
}
