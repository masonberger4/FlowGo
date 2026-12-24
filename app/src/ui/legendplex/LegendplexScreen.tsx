import { Fragment, type KeyboardEvent, useEffect, useState } from "react";
import {
  type Analyte,
  type AnalyteResult,
  type BeadSet,
  curveMfi,
  type Exclusion,
  type FileOrder,
  orderFiles,
  orderStandardsByMfi,
  replicateLayout,
  type ReplicatePattern,
  type Flag,
  FLAG_LABELS,
  kitAnalytes,
  type LegendplexConfig,
  type LegendplexState,
  type LegendplexStore,
  legendplexStore,
  type ModelChoice,
  type SampleResult,
  type SampleWell,
  type WellResult,
  type Setup,
  standardConcentration,
  useLegendplexState,
} from "../../state/legendplex";
import { type MathRequest, mathStore } from "../../state/math";
import { useAppState, useStore } from "../../state/store";
import { BackIcon } from "../comp/icons";
import { WarningIcon } from "../icons";
import { MathNumber } from "../math/MathNumber";
import { GatingReview } from "./GatingReview";
import { decades, Frame, H, PAD, scale, W } from "../qfacs/charts";
import { short } from "../qfacs/format";
import { Choice, NumberField } from "../qfacs/QfacsScreen";
import { useEscape } from "../keys";
import "../../styles/qfacs.css";
import "../../styles/legendplex.css";

const flagText = (flags: readonly Flag[]): string =>
  flags.length === 0 ? "OK" : [...new Set(flags)].map((f) => FLAG_LABELS[f] ?? f).join("; ");

export function LegendplexScreen() {
  const lp = legendplexStore(useStore());
  const state = useLegendplexState(lp);
  const { workspace, busy } = useAppState();

  useEscape(true, lp.hide);

  // An undo, a redo or samples added or removed anywhere: read the setup again.
  useEffect(() => {
    void lp.load();
  }, [lp, workspace.revision]);

  const ready = (state.view?.stored ?? false) && (state.view?.config.setup.analytes.length ?? 0) > 0;
  return (
    <main className="qfacs-screen legendplex-screen">
      <header className="qfacs-head">
        <button type="button" className="button quiet" title="Back to the samples (Esc)" onClick={lp.hide}>
          <BackIcon />
          <span>Samples</span>
        </button>
        <h1>LEGENDplex: analyte concentrations</h1>
        <p>Bead-based multiplex assay: standard curves (5PL or 4PL) and concentrations per sample.</p>
        <div className="qfacs-space" />
        <button
          type="button"
          className="button primary"
          onClick={() => void lp.runAnalysis()}
          disabled={!ready || state.running}
        >
          {state.running ? "Running…" : state.run ? "Run again" : "Run"}
        </button>
        <button
          type="button"
          className="button"
          onClick={() => void lp.exportResults()}
          disabled={!ready || busy !== null}
        >
          Export results…
        </button>
      </header>
      {state.view === null ? (
        <div className="qfacs-body">{state.problem && <p className="qfacs-problem">{state.problem}</p>}</div>
      ) : (
        <div className="qfacs-body">
          <Inputs lp={lp} state={state} />
          <Outputs lp={lp} state={state} />
        </div>
      )}
    </main>
  );
}

/** A text field that commits on Enter or when it loses focus. */
function TextField({
  label,
  value,
  onCommit,
  placeholder,
}: {
  label: string;
  value: string;
  onCommit: (value: string) => void;
  placeholder?: string;
}) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => {
    if (text.trim() !== value) onCommit(text.trim());
  };
  return (
    <input
      aria-label={label}
      value={text}
      placeholder={placeholder}
      onChange={(event) => setText(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") commit();
      }}
    />
  );
}

/** Wells of a standard level, as "A1, B1". */
const wellsOf = (setup: Setup, level: number): string =>
  setup.standards
    .filter((s) => s.level === level)
    .map((s) => s.well)
    .join(", ");

const splitWells = (text: string): string[] =>
  text
    .split(/[\s,;]+/)
    .map((w) => w.trim().toUpperCase())
    .filter((w) => w !== "");

/** Sample wells as lines of "well, sample, dilution"; tabs work too, so a pasted sheet does. */
const samplesText = (samples: SampleWell[]): string =>
  samples.map((s) => `${s.well}, ${s.sample}, ${s.dilution}`).join("\n");

function parseSamples(text: string): SampleWell[] {
  const out: SampleWell[] = [];
  for (const line of text.split(/\r?\n/)) {
    const cells = line.split(/\t|,/).map((c) => c.trim());
    const well = (cells[0] ?? "").toUpperCase();
    if (well === "") continue;
    const dilution = Number(cells[2]);
    out.push({
      well,
      sample: cells[1] || well,
      dilution: Number.isFinite(dilution) && dilution > 0 ? dilution : 1,
    });
  }
  return out;
}

function Inputs({ lp, state }: { lp: LegendplexStore; state: LegendplexState }) {
  const view = state.view;
  const [samples, setSamples] = useState(samplesText(view?.config.setup.samples ?? []));
  const stored = samplesText(view?.config.setup.samples ?? []);
  useEffect(() => setSamples(stored), [stored]);
  if (view === null) return null;
  const config = view.config;
  const setup = config.setup;
  const populations = view.populations.map((p) => ({ value: p, label: p }));
  const parameters = view.parameters.map((p) => ({ value: p, label: p }));
  const change = (next: LegendplexConfig, label: string) => void lp.change(next, label);
  const setSetup = (patch: Partial<Setup>, label: string) => change({ ...config, setup: { ...setup, ...patch } }, label);
  const setAnalyte = (k: number, patch: Partial<Analyte>, label: string) => {
    const analytes = setup.analytes.map((a, i) => (i === k ? { ...a, ...patch } : a));
    // A renamed analyte keeps its gate.
    let gates = config.gates;
    const before = setup.analytes[k];
    if (patch.name !== undefined && before && before.name in gates) {
      const { [before.name]: gate, ...rest } = gates;
      gates = { ...rest, [patch.name]: gate ?? "" };
    }
    change({ ...config, gates, setup: { ...setup, analytes } }, label);
  };
  const setSettings = (patch: Partial<Setup["settings"]>, label: string) =>
    setSetup({ settings: { ...setup.settings, ...patch } }, label);
  const levels = Array.from({ length: setup.top_level + 1 }, (_, k) => setup.top_level - k);
  const nextId = (set: BeadSet) =>
    Math.max(set === "A" ? 3 : 1, ...setup.analytes.filter((a) => a.set === set).map((a) => a.bead_id)) + 1;

  return (
    <section className="qfacs-side" aria-label="LEGENDplex setup">
      <div className="qfacs-side-scroll">
        <div className="qfacs-block">
          <h3>Kit panel</h3>
          <label className="qfacs-field">
            <span>Load a BioLegend panel</span>
            <select
              aria-label="Load a BioLegend panel"
              value=""
              onChange={(e) => {
                const kit = state.kits.find((k) => k.name === e.target.value);
                if (kit) setSetup({ analytes: kitAnalytes(kit) }, `Load the LEGENDplex panel ${kit.name}`);
              }}
            >
              <option value="">Custom panel (choose to load one)…</option>
              {state.kits.map((k) => (
                <option key={k.name} value={k.name}>
                  {k.name}
                </option>
              ))}
            </select>
          </label>
          <p className="qfacs-hint">
            A panel fills in the analytes and bead IDs from its manual. Enter each top standard from your kit lot's
            certificate of analysis: it loads as 10,000 pg/mL.
          </p>
          <table className="qfacs-table compact legendplex-panel">
            <thead>
              <tr>
                <th>Analyte</th>
                <th>Bead</th>
                <th>ID</th>
                <th>Top standard</th>
                <th>Units</th>
                <th aria-label="Remove" />
              </tr>
            </thead>
            <tbody>
              {setup.analytes.map((a, k) => (
                <tr key={k}>
                  <td>
                    <TextField
                      label={`Analyte ${k + 1} name`}
                      value={a.name}
                      onCommit={(name) => setAnalyte(k, { name }, "Rename a LEGENDplex analyte")}
                    />
                  </td>
                  <td>
                    <select
                      aria-label={`Analyte ${k + 1} bead set`}
                      value={a.set}
                      onChange={(e) =>
                        setAnalyte(k, { set: e.target.value as BeadSet }, "Set a LEGENDplex bead set")
                      }
                    >
                      <option value="A">A</option>
                      <option value="B">B</option>
                    </select>
                  </td>
                  <td>
                    <TextField
                      label={`Analyte ${k + 1} bead ID`}
                      value={String(a.bead_id)}
                      onCommit={(text) => {
                        const id = Number(text);
                        if (Number.isInteger(id) && id > 0)
                          setAnalyte(k, { bead_id: id }, "Set a LEGENDplex bead ID");
                      }}
                    />
                  </td>
                  <td>
                    <TextField
                      label={`Analyte ${k + 1} top standard`}
                      value={String(a.top_concentration)}
                      onCommit={(text) => {
                        const top = Number(text);
                        if (Number.isFinite(top) && top > 0)
                          setAnalyte(k, { top_concentration: top }, "Set a LEGENDplex top standard");
                      }}
                    />
                  </td>
                  <td>
                    <TextField
                      label={`Analyte ${k + 1} units`}
                      value={a.units}
                      onCommit={(units) => setAnalyte(k, { units }, "Set LEGENDplex units")}
                    />
                  </td>
                  <td>
                    <button
                      type="button"
                      className="button quiet legendplex-remove"
                      title={`Remove ${a.name || "this analyte"}`}
                      onClick={() =>
                        setSetup(
                          { analytes: setup.analytes.filter((_, i) => i !== k) },
                          "Remove a LEGENDplex analyte",
                        )
                      }
                    >
                      ×
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <button
            type="button"
            className="button"
            onClick={() => {
              const last = setup.analytes[setup.analytes.length - 1];
              const set = last?.set ?? "A";
              setSetup(
                {
                  analytes: [
                    ...setup.analytes,
                    {
                      name: `Analyte ${setup.analytes.length + 1}`,
                      set,
                      bead_id: nextId(set),
                      top_concentration: last?.top_concentration ?? 10000,
                      units: last?.units ?? "pg/mL",
                      model: null,
                    },
                  ],
                },
                "Add a LEGENDplex analyte",
              );
            }}
          >
            Add analyte
          </button>
          <p className="qfacs-hint">
            Bead IDs as on the kit: A4, A5… in the smaller beads, B2, B3… in the larger. The top standard is the
            concentration of the top level.
          </p>
        </div>

        <div className="qfacs-block">
          <h3>Standards</h3>
          <div className="qfacs-fields">
            <NumberField
              label="Dilution per level"
              value={setup.standard_dilution}
              fallback={4}
              onCommit={(v) => setSetup({ standard_dilution: v ?? 4 }, "Set the LEGENDplex standard dilution")}
            />
            <NumberField
              label="Top level"
              value={setup.top_level}
              fallback={7}
              onCommit={(v) =>
                setSetup(
                  { top_level: Math.max(1, Math.min(12, Math.round(v ?? 7))) },
                  "Set the LEGENDplex top level",
                )
              }
            />
          </div>
          <table className="qfacs-table compact legendplex-levels">
            <thead>
              <tr>
                <th>Level</th>
                <th>Wells</th>
              </tr>
            </thead>
            <tbody>
              {levels.map((level) => (
                <tr key={level}>
                  <td>{level === 0 ? "C0 (blank)" : `C${level}`}</td>
                  <td>
                    <TextField
                      label={`Wells of C${level}`}
                      value={wellsOf(setup, level)}
                      placeholder="A1, B1"
                      onCommit={(text) =>
                        setSetup(
                          {
                            standards: [
                              ...setup.standards.filter((s) => s.level !== level),
                              ...splitWells(text).map((well) => ({ well, level })),
                            ].sort((p, q) => q.level - p.level),
                          },
                          `Set the wells of LEGENDplex standard C${level}`,
                        )
                      }
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <button
            type="button"
            className="button"
            disabled={state.run === null || setup.standards.length < 2}
            title={state.run === null ? "Run first: the order comes from each well's reporter MFI" : undefined}
            onClick={() => {
              if (state.run === null) return;
              setSetup(
                { standards: orderStandardsByMfi(setup.standards, state.run.measurements) },
                "Order the LEGENDplex standards by reporter MFI",
              );
            }}
          >
            Order standards by reporter MFI
          </button>
          <p className="qfacs-hint">
            Puts the brightest wells at the top level and the dimmest at C0, keeping the wells per level; fix a misfiled
            well by moving it between levels above.
          </p>
        </div>

        <div className="qfacs-block">
          <h3>Samples</h3>
          <ReplicateLayout
            lp={lp}
            standards={setup.standards.map((s) => s.well)}
            only={config.samples}
            onLayout={(next) => setSetup({ samples: next }, "Lay out the LEGENDplex samples")}
          />
          <label className="qfacs-field">
            <span>One well per line: well, sample, dilution</span>
            <textarea
              aria-label="Sample wells"
              className="legendplex-samples"
              rows={6}
              value={samples}
              placeholder={"C1, Donor 1, 2\nC2, Donor 1, 2"}
              onChange={(e) => setSamples(e.target.value)}
              onBlur={() => {
                const next = parseSamples(samples);
                if (samplesText(next) !== stored) setSetup({ samples: next }, "Set the LEGENDplex sample wells");
              }}
            />
          </label>
          <p className="qfacs-hint">
            Wells with the same sample name are replicates. A well is matched to a file by $WELLID or by the well the
            file name starts with.
          </p>
        </div>

        <div className="qfacs-block">
          <h3>Beads</h3>
          <div className="qfacs-tabs legendplex-source" role="radiogroup" aria-label="Bead source">
            {(
              [
                ["auto", "Find beads automatically"],
                ["gates", "My gates"],
              ] as const
            ).map(([value, label]) => (
              <button
                key={value}
                type="button"
                role="radio"
                aria-checked={config.source === value}
                className={config.source === value ? "on" : ""}
                onClick={() => change({ ...config, source: value }, "Set the LEGENDplex bead source")}
              >
                {label}
              </button>
            ))}
          </div>
          {config.source === "auto" ? (
            <>
              <div className="qfacs-fields">
                <Choice
                  label="FSC"
                  value={config.channels.fsc}
                  options={parameters}
                  onChange={(fsc) =>
                    change({ ...config, channels: { ...config.channels, fsc } }, "Set the LEGENDplex FSC")
                  }
                />
                <Choice
                  label="SSC"
                  value={config.channels.ssc}
                  options={parameters}
                  onChange={(ssc) =>
                    change({ ...config, channels: { ...config.channels, ssc } }, "Set the LEGENDplex SSC")
                  }
                />
                <Choice
                  label="Classification"
                  value={config.channels.classification}
                  options={parameters}
                  onChange={(classification) =>
                    change(
                      { ...config, channels: { ...config.channels, classification } },
                      "Set the LEGENDplex classification channel",
                    )
                  }
                />
                <Choice
                  label="Reporter"
                  value={config.channels.reporter}
                  options={parameters}
                  onChange={(reporter) =>
                    change({ ...config, channels: { ...config.channels, reporter } }, "Set the LEGENDplex reporter")
                  }
                />
              </div>
              <div className="qfacs-fields">
                <Choice
                  label="Find beads in"
                  value={config.parent}
                  options={[{ value: "", label: "All events" }, ...populations]}
                  onChange={(parent) => change({ ...config, parent }, "Set the LEGENDplex bead population")}
                />
              </div>
              <p className="qfacs-hint">
                FlowGo gates Beads A and B on scatter, then each bead ID on the classification channel, in every well.
              </p>
            </>
          ) : (
            <>
              <div className="qfacs-fields">
                <Choice
                  label="Reporter"
                  value={config.channels.reporter}
                  options={parameters}
                  onChange={(reporter) =>
                    change({ ...config, channels: { ...config.channels, reporter } }, "Set the LEGENDplex reporter")
                  }
                />
              </div>
              <div className="qfacs-fields">
                {setup.analytes.map((a) => (
                  <Choice
                    key={a.name}
                    label={`${a.name} gate`}
                    value={config.gates[a.name] ?? ""}
                    options={populations}
                    onChange={(gate) =>
                      change({ ...config, gates: { ...config.gates, [a.name]: gate } }, `Set the ${a.name} gate`)
                    }
                  />
                ))}
              </div>
              <p className="qfacs-hint">The reporter's median in each analyte's gate, in every well.</p>
            </>
          )}
        </div>

        <div className="qfacs-block">
          <h3>Settings</h3>
          <div className="qfacs-fields three">
            <Choice
              label="Curve"
              value={setup.settings.model}
              options={[
                { value: "auto", label: "5PL or 4PL (F-test)" },
                { value: "fivepl", label: "5PL" },
                { value: "fourpl", label: "4PL" },
              ]}
              onChange={(model) => setSettings({ model: model as ModelChoice }, "Set the LEGENDplex curve model")}
            />
            <NumberField
              label="Min beads"
              value={setup.settings.min_beads}
              fallback={100}
              onCommit={(v) => setSettings({ min_beads: Math.round(v ?? 100) }, "Set the LEGENDplex QC limits")}
            />
            <NumberField
              label="Max CV %"
              value={setup.settings.max_cv}
              fallback={30}
              onCommit={(v) => setSettings({ max_cv: v ?? 30 }, "Set the LEGENDplex QC limits")}
            />
            <NumberField
              label="Recovery from %"
              value={setup.settings.recovery[0]}
              fallback={70}
              onCommit={(v) =>
                setSettings({ recovery: [v ?? 70, setup.settings.recovery[1]] }, "Set the LEGENDplex QC limits")
              }
            />
            <NumberField
              label="Recovery to %"
              value={setup.settings.recovery[1]}
              fallback={130}
              onCommit={(v) =>
                setSettings({ recovery: [setup.settings.recovery[0], v ?? 130] }, "Set the LEGENDplex QC limits")
              }
            />
            <NumberField
              label="LOD: blank + SD ×"
              value={setup.settings.lod_sd}
              fallback={2}
              onCommit={(v) => setSettings({ lod_sd: v ?? 2 }, "Set the LEGENDplex QC limits")}
            />
            <NumberField
              label="LOQ: blank + SD ×"
              value={setup.settings.loq_sd}
              fallback={10}
              onCommit={(v) => setSettings({ loq_sd: v ?? 10 }, "Set the LEGENDplex QC limits")}
            />
          </div>
          <label className="legendplex-check">
            <input
              type="checkbox"
              checked={setup.settings.show_below_lod}
              onChange={(e) =>
                setSettings(
                  { show_below_lod: e.target.checked },
                  e.target.checked ? "Show LEGENDplex values below the LOD" : "Hide LEGENDplex values below the LOD",
                )
              }
            />
            <span>Show concentrations below the LOD (flagged, and averaged)</span>
          </label>
        </div>
      </div>
    </section>
  );
}

/** Fills the sample wells from the files: replicate pattern, order and names. */
function ReplicateLayout({
  lp,
  standards,
  only,
  onLayout,
}: {
  lp: LegendplexStore;
  standards: string[];
  only: number[];
  onLayout: (samples: SampleWell[]) => void;
}) {
  const [replicates, setReplicates] = useState(2);
  const [pattern, setPattern] = useState<ReplicatePattern>("AABBCC");
  const [order, setOrder] = useState<FileOrder>("time");
  const [prefix, setPrefix] = useState("Sample");
  const [dilution, setDilution] = useState(1);
  const [note, setNote] = useState<string | null>(null);
  const fill = async () => {
    const files = (await lp.files()).filter(
      (f) =>
        f.well !== null &&
        !standards.some((w) => w.toUpperCase() === f.well) &&
        (only.length === 0 || only.includes(f.sample)),
    );
    const ordered = orderFiles(files, order);
    const timed = files.filter((f) => f.acquired !== null).length;
    setNote(
      files.length === 0
        ? "No files with a well outside the standards."
        : order === "time" && timed < files.length
          ? `${files.length - timed} of ${files.length} files have no acquisition time; they follow by well.`
          : `${files.length} wells laid out.`,
    );
    if (files.length > 0)
      onLayout(replicateLayout(ordered.map((f) => f.well as string), replicates, pattern, prefix, dilution));
  };
  return (
    <div className="legendplex-layout" role="group" aria-label="Replicate layout">
      <div className="qfacs-fields three">
        <NumberField
          label="Replicates"
          value={replicates}
          fallback={2}
          onCommit={(v) => setReplicates(Math.max(1, Math.round(v ?? 2)))}
        />
        <Choice
          label="Pattern"
          value={pattern}
          options={[
            { value: "AABBCC", label: "AABBCC (replicates together)" },
            { value: "ABCABC", label: "ABCABC (all samples, then again)" },
          ]}
          onChange={(v) => setPattern(v as ReplicatePattern)}
        />
        <Choice
          label="File order"
          value={order}
          options={[
            { value: "time", label: "Acquisition time" },
            { value: "column", label: "Well, down columns" },
            { value: "row", label: "Well, across rows" },
          ]}
          onChange={(v) => setOrder(v as FileOrder)}
        />
        <TextField label="Sample name prefix" value={prefix} onCommit={setPrefix} />
        <NumberField label="Sample dilution" value={dilution} fallback={1} onCommit={(v) => setDilution(v && v > 0 ? v : 1)} />
      </div>
      <button type="button" className="button" onClick={() => void fill()}>
        Fill sample wells
      </button>
      {note && <p className="qfacs-hint">{note}</p>}
    </div>
  );
}

/** The math of one number of the last run. */
const lpMath = (args: Record<string, unknown>): MathRequest => ({ command: "math.legendplex", args });

const curveMath = (analyte: string, number: "curve" | "r2" | "f_test_p") => lpMath({ of: "curve", analyte, number });

const wellMath = ({ well, sample, analyte }: WellResult, number: "mfi" | "concentration" | "final") =>
  lpMath({ of: "well", well, sample, analyte, number });

/** What the grid shows for a sample, as the results workbook does: its mean, or why there is none. */
function sampleText(r: SampleResult | undefined): string {
  if (r === undefined) return "–";
  if (r.mean !== null) return short(r.mean, 4);
  if (r.flags.includes("belowLod")) return r.lod !== null ? `< ${short(r.lod, 3)}` : "< LOD";
  return r.flags.includes("aboveCurve") ? "> curve" : "–";
}

/** A standard curve: reporter MFI against concentration, log on both, with the samples on it. Its points open to
 * their math. */
function CurveChart({
  analyte,
  samples,
  excluded,
  onRestore,
}: {
  analyte: AnalyteResult;
  samples: { mfi: number; conc: number | null; label: string; math: MathRequest }[];
  excluded: { well: string; level: string; conc: number; mfi: number }[];
  onRestore: (well: string) => void;
}) {
  const store = useStore();
  const opens = (label: string, request: MathRequest) => ({
    role: "button",
    tabIndex: 0,
    "aria-haspopup": "dialog" as const,
    "aria-label": label,
    onClick: () => mathStore(store).show(request),
    onKeyDown: (event: KeyboardEvent) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      mathStore(store).show(request);
    },
  });
  const points = analyte.standards.filter((p) => p.expected > 0 && p.mfi_mean > 0);
  const blank = analyte.standards.find((p) => p.level === 0);
  const xs = points.map((p) => p.expected);
  const lo = Math.min(...xs, analyte.lowest_standard || Infinity) / 4;
  const hi = Math.max(...xs, analyte.top_standard || 0) * 2;
  if (!Number.isFinite(lo) || !(hi > lo)) {
    return <div className="qfacs-chart-empty">No standards measured</div>;
  }
  const xAxis = { min: 10 ** Math.floor(Math.log10(lo)), max: 10 ** Math.ceil(Math.log10(hi)), log: true };
  const curve = analyte.curve;
  const steps = 80;
  const line: [number, number][] = [];
  if (curve) {
    for (let k = 0; k <= steps; k++) {
      const x = 10 ** (Math.log10(xAxis.min) + (k / steps) * Math.log10(xAxis.max / xAxis.min));
      const y = curveMfi(curve, x);
      if (Number.isFinite(y) && y > 0) line.push([x, y]);
    }
  }
  const ys = [
    ...points.map((p) => p.mfi_mean),
    ...line.map((p) => p[1]),
    ...samples.map((s) => s.mfi),
    ...excluded.map((s) => s.mfi),
    ...(blank && blank.mfi_mean > 0 ? [blank.mfi_mean] : []),
  ].filter((v) => v > 0);
  const yAxis = {
    min: 10 ** Math.floor(Math.log10(Math.min(...ys))),
    max: 10 ** Math.ceil(Math.log10(Math.max(...ys))),
    log: true,
  };
  const x = scale(xAxis, PAD.left, W - PAD.right);
  const y = scale(yAxis, H - PAD.bottom, PAD.top);
  const clampX = (v: number) => Math.min(Math.max(v, xAxis.min), xAxis.max);
  return (
    <Frame
      x={x}
      y={y}
      xTicks={decades(xAxis.min, xAxis.max)}
      yTicks={decades(yAxis.min, yAxis.max)}
      xLabel={`${analyte.name} (${analyte.units})`}
      yLabel="Reporter MFI"
      title={`Standard curve ${analyte.name}`}
    >
      {analyte.lod_mfi !== null && analyte.lod_mfi > yAxis.min && (
        <line
          x1={PAD.left}
          x2={W - PAD.right}
          y1={y(analyte.lod_mfi)}
          y2={y(analyte.lod_mfi)}
          className="legendplex-lod"
        >
          <title>{`LOD: MFI ${short(analyte.lod_mfi, 4)}`}</title>
        </line>
      )}
      {analyte.loq !== null && analyte.loq > xAxis.min && analyte.loq < xAxis.max && (
        <line
          x1={x(analyte.loq)}
          x2={x(analyte.loq)}
          y1={PAD.top}
          y2={H - PAD.bottom}
          className="legendplex-loq"
        >
          <title>{`LOQ: ${short(analyte.loq, 3)} ${analyte.units}`}</title>
        </line>
      )}
      {line.length > 1 && (
        <polyline
          points={line.map(([cx, cy]) => `${x(cx)},${y(cy)}`).join(" ")}
          className="qfacs-fit"
        />
      )}
      {samples.map((s, k) =>
        s.mfi > 0 ? (
          <circle
            key={`s${k}`}
            cx={x(clampX(s.conc ?? xAxis.min))}
            cy={y(s.mfi)}
            r={3}
            className={s.conc === null ? "legendplex-sample legendplex-math off" : "legendplex-sample legendplex-math"}
            {...opens(`See the math of ${s.label} for ${analyte.name}`, s.math)}
          >
            <title>{`${s.label}: MFI ${short(s.mfi, 4)}`}</title>
          </circle>
        ) : null,
      )}
      {points.map((p) => (
        <circle
          key={p.level}
          cx={x(p.expected)}
          cy={y(p.mfi_mean)}
          r={4}
          className={p.flags.length > 0 ? "qfacs-point legendplex-math legendplex-flagged" : "qfacs-point legendplex-math"}
          {...opens(
            `See the math of C${p.level} for ${analyte.name}`,
            lpMath({ of: "standard", analyte: analyte.name, level: p.level }),
          )}
        >
          <title>
            {`C${p.level}: ${short(p.expected, 4)} ${analyte.units}, MFI ${short(p.mfi_mean, 4)}` +
              (p.recovery !== null ? `, recovery ${Math.round(p.recovery)}%` : "") +
              (p.flags.length ? ` (${flagText(p.flags)})` : "")}
          </title>
        </circle>
      ))}
      {excluded.map((e) =>
        e.conc > 0 && e.mfi > 0 ? (
          <g
            key={`x${e.well}`}
            className="legendplex-excluded"
            transform={`translate(${x(e.conc)},${y(e.mfi)})`}
            role="button"
            aria-label={`Restore ${e.well} to the ${analyte.name} curve`}
            onClick={() => onRestore(e.well)}
          >
            <title>{`${e.well} (${e.level}) excluded: click to restore`}</title>
            <line x1={-4} y1={-4} x2={4} y2={4} />
            <line x1={-4} y1={4} x2={4} y2={-4} />
            <rect x={-6} y={-6} width={12} height={12} />
          </g>
        ) : null,
      )}
    </Frame>
  );
}

function Outputs({ lp, state }: { lp: LegendplexStore; state: LegendplexState }) {
  const run = state.run;
  const [overlay, setOverlay] = useState<ReadonlySet<string>>(new Set());
  if (state.running && run === null) {
    return <section className="qfacs-result qfacs-empty">Finding the beads in every well…</section>;
  }
  if (run === null) {
    return (
      <section className="qfacs-result qfacs-empty">
        {state.problem ? (
          <p className="qfacs-problem">{state.problem}</p>
        ) : (
          <p>Fill in the kit panel, the standard wells and the samples, then run to see the curves and concentrations.</p>
        )}
      </section>
    );
  }
  const { results } = run;
  const analytes = results.analytes;
  const sampleNames = [...new Set(results.samples.map((s) => s.sample))];
  const cell = (sample: string, analyte: string) =>
    results.samples.find((s) => s.sample === sample && s.analyte === analyte);
  const config = state.view?.config;
  const setExcluded = (excluded: Exclusion[], label: string) => {
    if (config) void lp.change({ ...config, setup: { ...config.setup, excluded } }, label);
  };
  const excludedNow = config?.setup.excluded ?? [];
  const isExcluded = (well: string, analyte: string) =>
    excludedNow.some((e) => e.well === well && (e.analyte === null || e.analyte === analyte));
  const exclude = (well: string, analyte: string | null) =>
    setExcluded([...excludedNow, { well, analyte }], `Exclude LEGENDplex well ${well}`);
  const restore = (well: string, analyte: string) =>
    setExcluded(
      excludedNow.filter((e) => !(e.well === well && (e.analyte === null || e.analyte === analyte))),
      `Restore LEGENDplex well ${well}`,
    );
  const setModel = (analyte: string, model: ModelChoice | null) => {
    if (!config) return;
    const analytes = config.setup.analytes.map((a) => (a.name === analyte ? { ...a, model } : a));
    void lp.change({ ...config, setup: { ...config.setup, analytes } }, `Set the ${analyte} curve form`);
  };
  const modelOf = (analyte: string) => config?.setup.analytes.find((a) => a.name === analyte)?.model ?? null;
  const toggleOverlay = (name: string) => {
    const next = new Set(overlay);
    if (next.has(name)) next.delete(name);
    else next.add(name);
    setOverlay(next);
  };
  return (
    <section className="qfacs-result" aria-label="LEGENDplex results">
      {state.problem && <p className="qfacs-problem">{state.problem}</p>}
      {(run.problems.length > 0 || results.issues.length > 0) && (
        <ul className="qfacs-issues">
          {results.issues.map((i, k) => (
            <li key={`i${k}`} className="error">
              <WarningIcon />
              <span>
                {i.analyte ? `${i.analyte}: ` : ""}
                {i.message}
              </span>
            </li>
          ))}
          {run.problems.map((p, k) => (
            <li key={`p${k}`} className="warning">
              <WarningIcon />
              <span>{p}</span>
            </li>
          ))}
        </ul>
      )}

      <h2>Concentrations</h2>
      {sampleNames.length === 0 ? (
        <p className="qfacs-hint">No sample wells were measured.</p>
      ) : (
        <div className="legendplex-grid-scroll">
          <table className="qfacs-table legendplex-grid" aria-label="Concentrations">
            <thead>
              <tr>
                <th>
                  <input
                    type="checkbox"
                    aria-label="Show every sample on the curves"
                    checked={sampleNames.length > 0 && sampleNames.every((n) => overlay.has(n))}
                    onChange={(e) => setOverlay(new Set(e.target.checked ? sampleNames : []))}
                  />
                </th>
                <th>Sample</th>
                {analytes.map((a) => (
                  <th key={a.name}>
                    {a.name}
                    <span className="qfacs-hint"> {a.units}</span>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {sampleNames.map((name) => (
                <tr key={name}>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={`Show ${name} on the curves`}
                      checked={overlay.has(name)}
                      onChange={() => toggleOverlay(name)}
                    />
                  </td>
                  <th scope="row">{name}</th>
                  {analytes.map((a) => {
                    const r = cell(name, a.name);
                    const flags = r?.flags ?? [];
                    return (
                      <td
                        key={a.name}
                        className={flags.length > 0 ? "legendplex-value flagged" : "legendplex-value"}
                        title={`${r?.wells.join(", ") ?? ""}${r?.cv != null ? ` · CV ${short(r.cv, 3)}%` : ""} · ${flagText(flags)}`}
                      >
                        <MathNumber request={r ? lpMath({ of: "sample", analyte: a.name, sample: name }) : null}>
                          {sampleText(r)}
                        </MathNumber>
                        {flags.length > 0 && <span className="legendplex-flags">{flagText(flags)}</span>}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <p className="qfacs-hint">
        Mean of replicate wells times the sample's dilution. Flags are QC notes. Tick a sample to show it on the
        curves; exclude a well under Every well. Click a number, or a point of a curve, to see its math.
      </p>

      <h2>Standard curves</h2>
      <div className="qfacs-curves legendplex-curves">
        {analytes.map((a) => {
          const samples = results.wells
            .filter(
              (w) =>
                !w.is_standard &&
                w.analyte === a.name &&
                w.mfi !== null &&
                overlay.has(w.sample) &&
                !w.flags.includes("excluded"),
            )
            .map((w) => ({ mfi: w.mfi as number, conc: w.concentration, label: `${w.sample} (${w.well})`, math: wellMath(w, "concentration") }));
          const excluded = results.wells
            .filter((w) => w.is_standard && w.analyte === a.name && w.flags.includes("excluded") && w.mfi !== null)
            .map((w) => {
              const level = Number(w.sample.slice(1));
              const point = a.standards.find((p) => p.level === level);
              const top = config?.setup.analytes.find((x) => x.name === a.name)?.top_concentration ?? 0;
              const conc =
                point?.expected ??
                (config
                  ? standardConcentration(top, config.setup.standard_dilution, config.setup.top_level, level)
                  : 0);
              return { well: w.well, level: w.sample, conc, mfi: w.mfi as number };
            });
          const own = modelOf(a.name);
          return (
            <figure key={a.name} className="qfacs-figure legendplex-figure">
              <CurveChart analyte={a} samples={samples} excluded={excluded} onRestore={(w) => restore(w, a.name)} />
              <figcaption>
                <strong>{a.name}</strong>
                {a.curve ? (
                  <>
                    {" · "}
                    <MathNumber request={curveMath(a.name, "curve")}>
                      {a.curve.model === "fivepl" ? "5PL" : "4PL"}
                    </MathNumber>
                    {" · R² "}
                    <MathNumber request={curveMath(a.name, "r2")}>{a.curve.r2?.toFixed(4) ?? "–"}</MathNumber>
                    {a.curve.f_test_p !== null && (
                      <>
                        {" · F-test p "}
                        <MathNumber request={curveMath(a.name, "f_test_p")}>{short(a.curve.f_test_p, 2)}</MathNumber>
                      </>
                    )}
                  </>
                ) : (
                  " · no curve"
                )}
                {(["lod", "loq"] as const).map(
                  (of) =>
                    a[of] !== null && (
                      <Fragment key={of}>
                        {` · ${of.toUpperCase()} `}
                        <MathNumber request={lpMath({ of, analyte: a.name })}>{short(a[of], 3)}</MathNumber>
                        {` ${a.units}`}
                      </Fragment>
                    ),
                )}
                <select
                  className="legendplex-model"
                  aria-label={`${a.name} curve form`}
                  value={own ?? ""}
                  onChange={(e) => setModel(a.name, e.target.value === "" ? null : (e.target.value as ModelChoice))}
                >
                  <option value="">Plate setting</option>
                  <option value="auto">5PL or 4PL (F-test)</option>
                  <option value="fivepl">5PL</option>
                  <option value="fourpl">4PL</option>
                </select>
              </figcaption>
            </figure>
          );
        })}
      </div>

      <GatingReview lp={lp} state={state} />

      <details className="legendplex-wells">
        <summary>Every well</summary>
        <table className="qfacs-table compact" aria-label="Wells">
          <thead>
            <tr>
              <th>Well</th>
              <th>Sample</th>
              <th>Analyte</th>
              <th>MFI</th>
              <th>Beads</th>
              <th>Conc.</th>
              <th>× dilution</th>
              <th>Flags</th>
              <th aria-label="Exclude" />
            </tr>
          </thead>
          <tbody>
            {results.wells.map((w) => (
              <tr key={`${w.well}-${w.analyte}`} className={w.flags.length ? "flagged" : ""}>
                <td>{w.well}</td>
                <td>{w.sample}</td>
                <td>{w.analyte}</td>
                <td>
                  <MathNumber request={w.mfi === null ? null : wellMath(w, "mfi")}>{short(w.mfi, 4)}</MathNumber>
                </td>
                <td>{w.count}</td>
                <td>
                  <MathNumber request={wellMath(w, "concentration")}>{short(w.concentration, 4)}</MathNumber>
                </td>
                <td>
                  <MathNumber request={wellMath(w, "final")}>{short(w.final_concentration, 4)}</MathNumber>
                </td>
                <td>{flagText(w.flags)}</td>
                <td>
                  {isExcluded(w.well, w.analyte) ? (
                    <button
                      type="button"
                      className="button quiet"
                      aria-label={`Restore ${w.well} ${w.analyte}`}
                      onClick={() => restore(w.well, w.analyte)}
                    >
                      Restore
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="button quiet"
                        aria-label={`Exclude ${w.well} ${w.analyte}`}
                        title={`Leave ${w.well} out of ${w.analyte}`}
                        onClick={() => exclude(w.well, w.analyte)}
                      >
                        Exclude
                      </button>
                      <button
                        type="button"
                        className="button quiet"
                        aria-label={`Exclude ${w.well} for every analyte`}
                        title={`Leave ${w.well} out of every analyte`}
                        onClick={() => exclude(w.well, null)}
                      >
                        All
                      </button>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </section>
  );
}
