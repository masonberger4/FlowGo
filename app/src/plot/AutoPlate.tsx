// The "Auto gate plate" box: which gates to place, on which parameters, and
// on which samples. Every sample's gates are fitted to its own events.

import { useEffect, useRef, useState } from "react";
import type { AutoStepSpec, ScaleRow } from "../engine/types";
import { type AutoRow, rowsProblem, stepsOf, usualRows } from "./plateGates";

export interface AutoPlateProps {
  parameters: readonly ScaleRow[];
  /** How many samples will be gated, and what they are: "plate Plate_001", "the workspace". */
  count: number;
  where: string;
  onRun: (steps: AutoStepSpec[]) => void;
  onClose: () => void;
}

function title(parameter: ScaleRow): string {
  return parameter.label && parameter.label !== parameter.name ? `${parameter.name} · ${parameter.label}` : parameter.name;
}

export function AutoPlate({ parameters, count, where, onRun, onClose }: AutoPlateProps) {
  const [rows, setRows] = useState<AutoRow[]>(() => usualRows(parameters));
  const root = useRef<HTMLFormElement>(null);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      const within = root.current?.parentElement;
      if (within && event.target instanceof Node && !within.contains(event.target)) onClose();
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", key);
    };
  }, [onClose]);

  const change = (at: number, patch: Partial<AutoRow>) =>
    setRows((current) => current.map((row, index) => (index === at ? { ...row, ...patch } : row)));
  const problem = rowsProblem(rows);

  return (
    <form
      ref={root}
      className="auto-plate"
      aria-label="Auto gate plate"
      onSubmit={(event) => {
        event.preventDefault();
        if (problem === null) onRun(stepsOf(rows));
      }}
    >
      <h3>Auto gate plate</h3>
      <p className="auto-note">
        Each gate is placed inside the one before it and fitted to every sample's own events. They are ordinary gates
        afterwards: move, reshape or remove them, or undo the whole step.
      </p>
      {rows.map((row, at) => (
        <fieldset key={row.kind} className="auto-row">
          <label className="auto-on" title={row.hint}>
            <input type="checkbox" checked={row.on} onChange={(event) => change(at, { on: event.target.checked })} />
            <span>{row.name}</span>
          </label>
          {(["x", "y"] as const).map((side) => (
            <label key={side} className="auto-axis">
              <span>{side.toUpperCase()}</span>
              <select
                aria-label={`${row.name} ${side.toUpperCase()} parameter`}
                value={row[side]}
                disabled={!row.on}
                onChange={(event) => change(at, { [side]: Number(event.target.value) })}
              >
                <option value={-1}>Choose…</option>
                {parameters.map((parameter) => (
                  <option key={parameter.index} value={parameter.index}>
                    {title(parameter)}
                  </option>
                ))}
              </select>
            </label>
          ))}
        </fieldset>
      ))}
      <p className="auto-note" role="status">
        {problem ?? `Gates ${count.toLocaleString("en-US")} ${count === 1 ? "sample" : "samples"} of ${where}.`}
      </p>
      <div className="auto-actions">
        <button type="button" className="button" onClick={onClose}>
          Cancel
        </button>
        <button type="submit" className="button primary" disabled={problem !== null || count === 0}>
          Auto gate {count.toLocaleString("en-US")} {count === 1 ? "sample" : "samples"}
        </button>
      </div>
    </form>
  );
}
