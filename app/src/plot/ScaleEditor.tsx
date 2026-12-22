// The editor of one axis's scale: its kind and settings, for this sample or
// for every sample that has the parameter. The settings are the ones FlowJo
// has for the same scale, under the names its own dialog uses.
//
// Picking a kind of scale is enough: the engine fits its settings to the
// events the plot shows (`scales.fit`) and the fitted scale is applied at
// once. The settings stay in the editor to be changed by hand.

import { useEffect, useRef, useState } from "react";
import { type Axis, errorMessage, type FitType, type ScaleSpec } from "../engine/types";

type ScaleType = ScaleSpec["type"];

const NAMES: Record<ScaleType, string> = {
  linear: "Linear",
  log: "Log",
  biex: "Biexponential",
  arcsinh: "Arcsinh",
  logicle: "Logicle",
  hyperlog: "Hyperlog",
};

const TOP = { key: "t", label: "Top of scale" };
const DECADES = { key: "m", label: "Decades" };
const NEGATIVE = { key: "a", label: "Extra negative decades" };
const LINEAR_PART = { key: "w", label: "Linear decades" };

/** The settings of each scale, in the order they are shown. */
const FIELDS: Record<ScaleType, { key: string; label: string }[]> = {
  linear: [
    { key: "min", label: "Minimum" },
    { key: "max", label: "Maximum" },
  ],
  log: [
    { key: "offset", label: "Starts at" },
    { key: "decades", label: "Decades" },
  ],
  biex: [
    { key: "width_basis", label: "Width basis" },
    { key: "pos", label: "Positive decades" },
    { key: "neg", label: "Extra negative decades" },
    { key: "max_range", label: "Top of scale" },
  ],
  arcsinh: [TOP, DECADES, NEGATIVE],
  logicle: [TOP, LINEAR_PART, DECADES, NEGATIVE],
  hyperlog: [TOP, LINEAR_PART, DECADES, NEGATIVE],
};

/**
 * The scales anyone can change an axis to, which are the ones the engine
 * fits to the events. Another kind is offered only while the axis has it.
 */
const OFFERED: FitType[] = ["linear", "log", "biex"];

const fitted = (type: ScaleType): type is FitType => (OFFERED as ScaleType[]).includes(type);

const rounded = (value: number, digits: number): number => Number(value.toFixed(digits));

/**
 * Settings to start from when an axis changes to another kind of scale and
 * the engine has none fitted to the events: the same top as now, and
 * FlowJo's usual shape below it.
 */
export function startingScale(type: ScaleType, axis: Axis): ScaleSpec {
  if (axis.scale.type === type) return axis.scale;
  const top = axis.max > 0 ? axis.max : 262144;
  switch (type) {
    case "linear":
      return { type, min: 0, max: top };
    case "log":
      return { type, offset: 1, decades: rounded(Math.max(1, Math.log10(top)), 4) };
    case "biex":
      return { type, pos: rounded(Math.max(1, Math.log10(top) - 1), 2), neg: 0, width_basis: -10, max_range: top };
    case "arcsinh":
      return { type, t: top, m: 4.5, a: 0 };
    default:
      return { type, t: top, w: 0.5, m: 4.5, a: 0 };
  }
}

/** A setting as it is shown: seven digits are plenty to read, and fit the box. */
const shown = (value: number): string => String(Number(value.toPrecision(7)));

const settingsOf = (scale: ScaleSpec) => scale as unknown as Record<string, number>;

function fieldsOf(scale: ScaleSpec): Record<string, string> {
  return Object.fromEntries(FIELDS[scale.type].map(({ key }) => [key, shown(settingsOf(scale)[key] as number)]));
}

export interface ScaleEditorProps {
  /** "X" or "Y". */
  side: string;
  axis: Axis;
  /** Null goes back to FlowGo's default for the parameter. */
  onApply: (scale: ScaleSpec | null, all: boolean) => void;
  /** The settings of a scale of this kind that suit the events the plot shows. */
  onFit?: (type: FitType) => Promise<ScaleSpec>;
  /** Names the events the plot shows. A fit that is on its way when they change is dropped. */
  shown?: string;
  onClose: () => void;
}

export function ScaleEditor({ side, axis, onApply, onFit, shown: events, onClose }: ScaleEditorProps) {
  const [type, setType] = useState<ScaleType>(axis.scale.type);
  const [values, setValues] = useState(() => fieldsOf(axis.scale));
  const [all, setAll] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // What the engine is doing about a fit: nothing asked, working, or done.
  const [fit, setFit] = useState<"idle" | "fitting" | "fitted">("idle");
  const root = useRef<HTMLFormElement>(null);
  // Only the answer to the latest question is used.
  const asked = useRef(0);
  const forAll = useRef(all);
  forAll.current = all;
  const shownNow = useRef(axis);
  shownNow.current = axis;

  // The settings follow the axis when it changes under the editor: an
  // applied scale, an undo, another sample.
  const current = JSON.stringify(axis.scale);
  useEffect(() => {
    const scale = JSON.parse(current) as ScaleSpec;
    setType(scale.type);
    setValues(fieldsOf(scale));
    setProblem(null);
  }, [current]);

  // A fit belongs to the events it was made from.
  useEffect(() => {
    setFit("idle");
    return () => {
      asked.current += 1;
    };
  }, [events, axis.index]);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      const within = root.current?.parentElement;
      if (within && event.target instanceof Node && !within.contains(event.target)) onClose();
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [onClose]);

  /** Fits a scale of this kind to the events the plot shows, and applies it. */
  const autoScale = (kind: ScaleType) => {
    if (onFit === undefined || !fitted(kind)) return;
    const mine = ++asked.current;
    setFit("fitting");
    onFit(kind).then(
      (scale) => {
        if (asked.current !== mine) return;
        setFit("fitted");
        setType(scale.type);
        setValues(fieldsOf(scale));
        // A fit that finds the scale the axis already has is not a step to undo.
        const now = shownNow.current;
        const same = now.stored && JSON.stringify(now.scale) === JSON.stringify(scale);
        if (!same || forAll.current) onApply(scale, forAll.current);
      },
      (error: unknown) => {
        if (asked.current !== mine) return;
        // The settings to start from stay in the editor, to be set by hand.
        setFit("idle");
        setProblem(errorMessage(error));
      },
    );
  };

  const choose = (next: ScaleType) => {
    asked.current += 1;
    setFit("idle");
    setType(next);
    setValues(fieldsOf(startingScale(next, axis)));
    setProblem(null);
    autoScale(next);
  };

  const apply = (event: React.FormEvent) => {
    event.preventDefault();
    asked.current += 1;
    setFit("idle");
    const settings: Record<string, number> = {};
    for (const { key, label } of FIELDS[type]) {
      const text = (values[key] ?? "").trim();
      const value = Number(text);
      if (text === "" || !Number.isFinite(value)) {
        setProblem(`${label} needs a number.`);
        return;
      }
      // A setting that was left alone keeps every digit it has, not only the ones shown.
      const before = type === axis.scale.type ? settingsOf(axis.scale)[key] : undefined;
      settings[key] = before !== undefined && shown(before) === text ? before : value;
    }
    setProblem(null);
    onApply({ type, ...settings } as unknown as ScaleSpec, all);
  };

  const offered: ScaleType[] = fitted(axis.scale.type) ? OFFERED : [...OFFERED, axis.scale.type];
  return (
    <form
      ref={root}
      className="scale-editor"
      aria-label={`${side} axis scale`}
      onSubmit={apply}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        // The keys go back to the axis title.
        root.current?.parentElement?.querySelector<HTMLElement>(":scope > button")?.focus();
        onClose();
      }}
    >
      <h3 className="clip">
        {side} axis scale · {axis.name}
      </h3>
      <label className="field">
        Scale
        <select
          aria-label="Scale"
          value={type}
          autoFocus
          onChange={(event) => choose(event.target.value as ScaleType)}
        >
          {offered.map((name) => (
            <option key={name} value={name}>
              {NAMES[name]}
            </option>
          ))}
        </select>
      </label>
      {FIELDS[type].map(({ key, label }) => (
        <label key={key} className="field">
          {label}
          <input
            type="number"
            step="any"
            aria-label={label}
            value={values[key] ?? ""}
            onChange={(event) => {
              setValues({ ...values, [key]: event.target.value });
              if (fit === "fitted") setFit("idle");
            }}
          />
        </label>
      ))}
      {onFit !== undefined && fitted(type) && (
        <div className="auto-scale">
          <button
            type="button"
            className="button"
            title="Fit this scale to the events the plot shows"
            disabled={fit === "fitting"}
            onClick={() => {
              setProblem(null);
              autoScale(type);
            }}
          >
            Auto scale
          </button>
          <span role="status">
            {fit === "fitting" ? "Fitting…" : fit === "fitted" ? "Fitted to the events shown." : ""}
          </span>
        </div>
      )}
      <fieldset>
        <label>
          <input type="radio" name={`scale-for-${side}`} checked={!all} onChange={() => setAll(false)} />
          This sample
        </label>
        <label>
          <input type="radio" name={`scale-for-${side}`} checked={all} onChange={() => setAll(true)} />
          All samples
        </label>
      </fieldset>
      {problem !== null && (
        <p className="problem" role="alert">
          {problem}
        </p>
      )}
      <div className="actions">
        <button
          type="button"
          className="button quiet"
          onClick={() => {
            asked.current += 1;
            setFit("idle");
            onApply(null, all);
          }}
        >
          Default
        </button>
        <span className="spring" />
        <button type="button" className="button" onClick={onClose}>
          Close
        </button>
        <button type="submit" className="button primary">
          Apply
        </button>
      </div>
    </form>
  );
}
