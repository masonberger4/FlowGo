// The box that asks for a new gate's name, beside the gate just drawn.

import { useState } from "react";

export interface GateNamerProps {
  /** Where on the plot surface the gate's top is, in pixels. */
  anchor: { left: number; top: number };
  /** A name to start from. */
  suggestion: string;
  onName: (name: string) => void;
  onCancel: () => void;
}

export function GateNamer({ anchor, suggestion, onName, onCancel }: GateNamerProps) {
  const [name, setName] = useState(suggestion);
  return (
    <form
      className="gate-namer"
      aria-label="Name the new gate"
      style={{
        left: `clamp(176px, ${Math.round(anchor.left)}px, calc(100% - 176px))`,
        top: `max(52px, ${Math.round(anchor.top)}px)`,
        transform: "translate(-50%, calc(-100% - 8px))",
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim() !== "") onName(name.trim());
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") onCancel();
      }}
    >
      <input
        aria-label="Gate name"
        value={name}
        autoFocus
        onFocus={(event) => event.target.select()}
        onChange={(event) => setName(event.target.value)}
      />
      <button type="submit" className="button primary" disabled={name.trim() === ""}>
        Add gate
      </button>
      <button type="button" className="button" onClick={onCancel}>
        Cancel
      </button>
    </form>
  );
}
