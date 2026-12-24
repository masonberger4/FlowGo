// A control behind the plot: another sample's events in grey, under the
// scales and gates of the sample in focus, with both percents of the picked
// gate.

import { useCallback, useEffect, useMemo, useState } from "react";
import { decodePlot, type PlotFrame } from "../engine/frame";
import { type Axis, errorMessage, type SampleRow } from "../engine/types";
import { type AxisChoice, AxisPicker, type AxisSection } from "../plot/AxisPicker";
import { wellOf } from "../plot/steps";
import { useAppState, useStore } from "../state/store";
import { formatPercent } from "./gateTree";
import { MathNumber } from "./math/MathNumber";

export interface Control {
  sample: SampleRow;
  /** Its events on the axes of the plot in front. Null until they arrive. */
  frame: PlotFrame | null;
  /** Percent of its events in the picked gate, of those in the gate's parent. */
  percent: number | null;
  /** The plot in front, for the math of the percent. */
  front: { sample: number; x: number; y: number | null };
  /** Why it cannot be shown. */
  problem: string | null;
}

const sameAxis = (a: Axis, b: Axis): boolean => a.name === b.name && JSON.stringify(a.scale) === JSON.stringify(b.scale);

/** Whether a control's counts can lie behind a plot: on the same axes and in the same population. */
export function fitsBehind(behind: PlotFrame, front: PlotFrame): boolean {
  const [a, b] = [behind.header, front.header];
  if (a.population !== b.population || !sameAxis(a.x, b.x)) return false;
  // A population is a sample's own, but all events are the same for every sample.
  if (a.population !== null && a.sample !== b.sample) return false;
  if (a.kind === "grid") return b.kind === "grid" && sameAxis(a.y, b.y);
  return b.kind === "histogram";
}

/**
 * The control of the plot of `sample`, or null when none is chosen or the
 * sample is the control itself. `x` is undefined while there is nothing to
 * ask for, and `y` is null for a histogram.
 */
export function useControl(
  sample: SampleRow,
  front: PlotFrame | null,
  x: number | undefined,
  y: number | null | undefined,
  view: number | null,
): Control | null {
  const store = useStore();
  const { samples, plot, picked, workspace } = useAppState();
  const chosen = plot.control === sample.id ? undefined : samples.find((other) => other.id === plot.control);
  const id = chosen?.id;
  const [loaded, setLoaded] = useState<{ sample: number; id: number; frame: PlotFrame | null; problem: string | null } | null>(null);

  useEffect(() => {
    if (id === undefined || x === undefined || y === undefined) return;
    let stale = false;
    store.host
      .frame("plot.frame", { sample: sample.id, x, ...(y === null ? {} : { y }), population: view, control: id })
      .then((bytes) => {
        const frame = decodePlot(bytes);
        if (!stale) setLoaded({ sample: sample.id, id, frame, problem: null });
      })
      .catch((error: unknown) => {
        if (!stale) setLoaded({ sample: sample.id, id, frame: null, problem: errorMessage(error) });
      });
    return () => {
      stale = true;
    };
    // The revision is here so that a moved gate or a changed scale counts again.
  }, [store, sample.id, id, x, y, view, workspace.revision]);

  if (chosen === undefined || x === undefined) return null;
  const answer = loaded !== null && loaded.id === id ? loaded : null;
  const frame = answer?.frame ?? null;
  const own = answer !== null && answer.sample === sample.id;
  return {
    sample: chosen,
    frame: frame !== null && front !== null && fitsBehind(frame, front) ? frame : null,
    percent: own ? (frame?.header.gates?.find((gate) => gate.id === picked)?.of_parent ?? null) : null,
    front: { sample: sample.id, x, y: y ?? null },
    problem: own ? answer.problem : null,
  };
}

/** No control, as a value of the list. Samples are numbered from 1. */
const NONE = 0;

function choiceOf(sample: SampleRow): AxisChoice<number> {
  const well = wellOf(sample);
  const named = well === null || sample.name.toUpperCase().includes(well.toUpperCase());
  return named
    ? { value: sample.id, title: sample.name }
    : { value: sample.id, title: `${well} · ${sample.name}`, name: sample.name, detail: well };
}

/** The button that shows the control, and the list it is chosen from. */
export function CompareSelect({ sample }: { sample: SampleRow }) {
  const store = useStore();
  const { samples, plot } = useAppState();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const chosen = samples.find((other) => other.id === plot.control);
  const sections = useMemo<AxisSection<number>[]>(() => {
    if (!open) return [];
    const present = samples.filter((other) => !other.missing);
    return [
      { choices: [{ value: NONE, title: "No control" }] },
      { title: "Samples", choices: present.filter((other) => other.panel === sample.panel).map(choiceOf) },
      { title: "With other parameters", choices: present.filter((other) => other.panel !== sample.panel).map(choiceOf) },
    ];
  }, [open, samples, sample.panel]);
  return (
    <div className="compare">
      <button
        type="button"
        className="compare-button"
        aria-label={`Compare with: ${chosen?.name ?? "no control"}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={
          chosen === undefined
            ? "Shows a control, such as an unstained sample or an FMO, in grey behind the plot. It stays on as you step through samples."
            : `${chosen.name} is the control, in grey behind the plot.`
        }
        onClick={() => setOpen(!open)}
      >
        <span className="clip">{chosen?.name ?? "Compare"}</span>
        <span aria-hidden="true">▾</span>
      </button>
      {open && (
        <AxisPicker
          label="control sample"
          hint="Find a sample"
          sections={sections}
          chosen={chosen?.id ?? NONE}
          searched
          onChoose={(id) => {
            store.setPlot({ control: id === NONE ? null : id });
            setOpen(false);
          }}
          onClose={close}
        />
      )}
    </div>
  );
}

/** Both samples with their percents of the picked gate, for the line under the plot. */
export function CompareLegend({ sample, control }: { sample: SampleRow; control: Control }) {
  const { tree, picked } = useAppState();
  const gate = tree !== null && tree.sample === sample.id ? tree.populations.find((row) => row.id === picked) : undefined;
  const share = (percent: number | null | undefined, of: Record<string, unknown>) =>
    gate === undefined || percent == null ? null : (
      <b className="tabular">
        <MathNumber request={{ command: "math.stat", args: { ...of, population: gate.id, stat: "freq_parent" } }}>
          {formatPercent(percent)}%
        </MathNumber>
      </b>
    );
  return (
    <span
      className="compare-legend"
      data-testid="compare"
      title={
        control.problem ??
        (gate === undefined
          ? "Pick a gate to see its percent in both samples."
          : `Percent in ${gate.name}. ${control.sample.name} is counted in the gates of ${sample.name}, as drawn here.`)
      }
    >
      <i className="front" />
      <span className="clip">{wellOf(sample) ?? sample.name}</span>
      {share(gate?.of_parent, { sample: sample.id })}
      <i className="behind" />
      <span className="clip">{control.sample.name}</span>
      {control.problem === null ? share(control.percent, { sample: control.sample.id, front: control.front }) : <span className="clip problem">{control.problem}</span>}
    </span>
  );
}
