// The "Auto gate plate" box: which gates to place, on which parameters, and
// on which samples. Every sample's gates are fitted to its own events.

import { useEffect, useRef, useState } from "react";
import type { AutoStepSpec, AutoTightness, ScaleRow } from "../engine/types";
import { type AutoRow, rowsProblem, stepsOf, TIGHTNESS, usualRows } from "./plateGates";
import { useEscape } from "../ui/keys";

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
  const [tightness, setTightness] = useState<AutoTightness>("usual");
  const root = useRef<HTMLFormElement>(null);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      const within = root.current?.parentElement;
      if (within && event.target instanceof Node && !within.contains(event.target)) onClose();
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [onClose]);
  useEscape(true, onClose, true);

  const change = (at: number, patch: Partial<AutoRow>) =>
    setRows((current) => current.map((row, index) => (index === at ? { ...row, ...patch } : row)));
  const problem = rowsProblem(rows);
  const outlined = rows.some((row) => row.on && row.kind !== "live");

  return (
    <form
      ref={root}
      className="auto-plate"
      aria-label="Auto gate plate"
      onSubmit={(event) => {
        event.preventDefault();
        if (problem === null) onRun(stepsOf(rows, tightness));
      }}
    >
      <h3>Auto gate plate</h3>
      <p className="auto-note">
        Each gate is placed inside the one before it and fitted to every sample's own events. They are ordinary gates
        afterwards: move, reshape or remove them, or undo the whole step. Right-click one in the gating tree and choose
        "Why the gate is here" to see the rule and settings that placed it.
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
      <div className="auto-row auto-tightness">
        <label htmlFor="auto-tightness">Outlines</label>
        <select
          id="auto-tightness"
          value={tightness}
          disabled={!outlined}
          onChange={(event) => setTightness(event.target.value as AutoTightness)}
        >
          {TIGHTNESS.map(({ value, name }) => (
            <option key={value} value={value}>
              {name}
            </option>
          ))}
        </select>
        <span>{TIGHTNESS.find(({ value }) => value === tightness)?.hint} The live gate has no such setting.</span>
      </div>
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
