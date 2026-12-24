import { useEffect, useState } from "react";
import type { SampleRow } from "../../engine/types";
import {
  qfacsStore,
  useQfacsState,
  type FitRow,
  type QfacsConfig,
  type QfacsState,
  type QfacsStore,
  type Setup,
} from "../../state/qfacs";
import { useAppState, useStore } from "../../state/store";
import type { MathRequest } from "../../state/math";
import { CheckIcon, WarningIcon } from "../icons";
import { BackIcon } from "../comp/icons";
import { BeadChart, BindingChart, PlateMap } from "./charts";
import { flagText, sig3, short, whole } from "./format";
import { useEscape } from "../keys";
import { MathNumber } from "../math/MathNumber";
import "../../styles/qfacs.css";

const SERIES = 8;

/** One colour per reagent, from the compensation screen's series. */
function reagentColors(setup: Setup): (name: string) => string {
  const names = setup.reagents.map((r) => r.name);
  return (name) => {
    const at = names.indexOf(name);
    return at < 0
      ? "var(--comp-glow)"
      : `var(--comp-series-${(at % SERIES) + 1})`;
  };
}

/**
 * The qFACS screen: antigens per cell from Quantibrite PE beads. The setup comes from the qFACS setup
 * workbook and is kept in the workspace; the gMFIs and counts come from FlowGo's own gates.
 */
export function QfacsScreen() {
  const qfacs = qfacsStore(useStore());
  const state = useQfacsState(qfacs);
  const { workspace, samples, busy } = useAppState();

  useEscape(true, qfacs.hide);

  // An undo, a redo or samples added or removed anywhere: read the setup again.
  useEffect(() => {
    void qfacs.load();
  }, [qfacs, workspace.revision]);

  const stored = state.view?.stored ?? false;
  const errors =
    state.view?.issues.filter((issue) => issue.level === "error").length ?? 0;
  return (
    <main className="qfacs-screen">
      <header className="qfacs-head">
        <button type="button" className="button quiet" title="Back to the samples (Esc)" onClick={qfacs.hide}>
          <BackIcon />
          <span>Samples</span>
        </button>
        <h1>qFACS: antigens per cell</h1>
        <p>
          Quantibrite PE bead calibration, isotype-subtracted and NS binding
          fits.
        </p>
        <div className="qfacs-space" />
        <button
          type="button"
          className="button"
          onClick={() => void qfacs.importSetup()}
          disabled={busy !== null}
        >
          Import setup…
        </button>
        <button
          type="button"
          className="button"
          title="Save an empty setup workbook to fill in and import"
          onClick={() => void qfacs.saveBlankSetup()}
          disabled={busy !== null}
        >
          Blank workbook…
        </button>
        <button
          type="button"
          className="button primary"
          onClick={() => void qfacs.runAnalysis()}
          disabled={!stored || state.running}
        >
          {state.running ? "Running…" : state.run ? "Run again" : "Run"}
        </button>
        <button
          type="button"
          className="button"
          onClick={() => void qfacs.exportResults()}
          disabled={!stored || errors > 0 || busy !== null}
        >
          Export results…
        </button>
      </header>
      {state.view === null ? (
        <div className="qfacs-body">
          {state.problem && <p className="qfacs-problem">{state.problem}</p>}
        </div>
      ) : !stored ? (
        <div className="qfacs-start">
          <h2>Start from a qFACS setup workbook</h2>
          <p>
            The workbook names the experiment, the bead lot, the reagents, the
            cell lines and the plate layout. FlowGo keeps it in this workspace
            and measures every well through your gates. No workbook yet? Save
            a blank one, fill it in and import it.
          </p>
          <div className="qfacs-start-actions">
            <button
              type="button"
              className="button primary"
              onClick={() => void qfacs.importSetup()}
            >
              Import setup…
            </button>
            <button
              type="button"
              className="button"
              onClick={() => void qfacs.saveBlankSetup()}
              disabled={busy !== null}
            >
              Save a blank workbook…
            </button>
          </div>
        </div>
      ) : (
        <div className="qfacs-body">
          <Inputs qfacs={qfacs} state={state} samples={samples} />
          <Outputs state={state} />
        </div>
      )}
    </main>
  );
}

export function NumberField({
  label,
  value,
  fallback,
  onCommit,
}: {
  label: string;
  value: number | null;
  fallback: number;
  onCommit: (value: number | null) => void;
}) {
  const [text, setText] = useState(value === null ? "" : String(value));
  useEffect(() => setText(value === null ? "" : String(value)), [value]);
  const commit = () => {
    const trimmed = text.trim();
    const next = trimmed === "" ? null : Number(trimmed);
    if (next !== null && !(Number.isFinite(next) && next > 0)) {
      setText(value === null ? "" : String(value));
      return;
    }
    if (next !== value) onCommit(next);
  };
  return (
    <label className="qfacs-field">
      <span>{label}</span>
      <input
        inputMode="decimal"
        value={text}
        placeholder={String(fallback)}
        onChange={(event) => setText(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") commit();
        }}
      />
    </label>
  );
}

export function Choice({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: { value: string; label: string }[];
  onChange: (value: string) => void;
}) {
  const all = options.some((o) => o.value === value)
    ? options
    : [{ value, label: value || "Choose…" }, ...options];
  return (
    <label className="qfacs-field">
      <span>{label}</span>
      <select value={value} onChange={(event) => onChange(event.target.value)}>
        {all.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    </label>
  );
}

function Inputs({
  qfacs,
  state,
  samples,
}: {
  qfacs: QfacsStore;
  state: QfacsState;
  samples: SampleRow[];
}) {
  const { busy } = useAppState();
  const view = state.view;
  if (view === null) return null;
  const config = view.config;
  const { setup } = config;
  const experiment = setup.experiment;
  const populations = view.populations.map((p) => ({ value: p, label: p }));
  const parameters = view.parameters.map((p) => ({ value: p, label: p }));
  const change = (next: QfacsConfig, label: string) =>
    void qfacs.change(next, label);
  const setExperiment = (patch: Partial<Setup["experiment"]>, label: string) =>
    change(
      {
        ...config,
        setup: { ...setup, experiment: { ...experiment, ...patch } },
      },
      label,
    );
  const colors = reagentColors(setup);
  const plate = state.plate;
  return (
    <section className="qfacs-side" aria-label="qFACS inputs">
      <div className="qfacs-side-scroll">
        <div className="qfacs-block">
          <h2>{experiment.experiment_id || "Experiment"}</h2>
          {config.source && (
            <p className="qfacs-hint">Setup from {config.source}</p>
          )}
          {view.issues.length > 0 && (
            <ul className="qfacs-issues" aria-label="Setup problems">
              {view.issues.map((issue, k) => (
                <li key={k} className={issue.level}>
                  <WarningIcon />
                  <span>
                    {issue.section}
                    {issue.index !== null ? ` ${issue.index + 1}` : ""}:{" "}
                    {issue.message}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="qfacs-block">
          <h3>Measurement</h3>
          <div className="qfacs-fields">
            <Choice
              label="Live gate"
              value={experiment.live_gate}
              options={populations}
              onChange={(live_gate) =>
                setExperiment({ live_gate }, "Set the qFACS live gate")
              }
            />
            <Choice
              label="PE parameter"
              value={experiment.pe_parameter}
              options={parameters}
              onChange={(pe_parameter) =>
                setExperiment({ pe_parameter }, "Set the qFACS PE parameter")
              }
            />
          </div>
          <h3>QC limits</h3>
          <div className="qfacs-fields three">
            <NumberField
              label="Min live events"
              value={experiment.min_live_events}
              fallback={1000}
              onCommit={(min_live_events) =>
                setExperiment({ min_live_events }, "Change the qFACS QC limits")
              }
            />
            <NumberField
              label="Bead R² min"
              value={experiment.bead_r2_min}
              fallback={0.98}
              onCommit={(bead_r2_min) =>
                setExperiment({ bead_r2_min }, "Change the qFACS QC limits")
              }
            />
            <NumberField
              label="Saturation k"
              value={experiment.saturation_k}
              fallback={5}
              onCommit={(saturation_k) =>
                setExperiment({ saturation_k }, "Change the qFACS QC limits")
              }
            />
          </div>
        </div>

        <div className="qfacs-block">
          <h3>Beads</h3>
          {config.beads.map((source, i) => {
            const run = setup.beads.find((b) => b.bead_run === source.bead_run);
            const setSource = (patch: Partial<typeof source>, label: string) =>
              change(
                {
                  ...config,
                  beads: config.beads.map((b, j) =>
                    j === i ? { ...b, ...patch } : b,
                  ),
                },
                label,
              );
            return (
              <div key={source.bead_run} className="qfacs-bead">
                <div className="qfacs-bead-top">
                  <strong>{source.bead_run}</strong>
                  <span className="qfacs-hint">
                    lot {run?.kit_lot || "?"} · PE/bead{" "}
                    {run?.pe.map((v) => whole(v)).join(" / ")}
                  </span>
                </div>
                <div className="qfacs-fields">
                  <Choice
                    label="Bead sample"
                    value={source.sample === null ? "" : String(source.sample)}
                    options={[
                      { value: "", label: "Find the sample with these gates" },
                      ...samples.map((s) => ({
                        value: String(s.id),
                        label: s.name,
                      })),
                    ]}
                    onChange={(value) =>
                      setSource(
                        { sample: value === "" ? null : Number(value) },
                        `Choose the bead sample of ${source.bead_run}`,
                      )
                    }
                  />
                </div>
                <div className="qfacs-fields four">
                  {(["Low", "Med-Low", "Med-High", "High"] as const).map(
                    (level, k) => (
                      <Choice
                        key={level}
                        label={level}
                        value={source.gates[k] ?? ""}
                        options={populations}
                        onChange={(gate) => {
                          const gates = [
                            ...source.gates,
                          ] as typeof source.gates;
                          gates[k] = gate;
                          setSource({ gates }, `Choose the ${level} bead gate`);
                        }}
                      />
                    ),
                  )}
                </div>
                <button
                  type="button"
                  className="button qfacs-find"
                  title="Finds the four PE peaks of the bead sample and gates them. When it is not sure of them it places nothing and says what it found."
                  onClick={() => void qfacs.gateBeads(source.bead_run)}
                  disabled={busy !== null}
                >
                  Gate the four peaks
                </button>
              </div>
            );
          })}
        </div>

        <div className="qfacs-block">
          <h3>Reagents</h3>
          <table className="qfacs-table compact">
            <thead>
              <tr>
                <th>Name</th>
                <th>Target</th>
                <th>F/P</th>
                <th>Valency</th>
                <th>Isotype</th>
              </tr>
            </thead>
            <tbody>
              {setup.reagents.map((r) => (
                <tr key={r.name}>
                  <td>
                    <span
                      className="qfacs-swatch"
                      style={{ background: colors(r.name) }}
                    />
                    {r.name}
                  </td>
                  <td>{r.is_isotype ? "isotype control" : r.target}</td>
                  <td>{r.fp_ratio ?? (r.is_isotype ? "–" : "1 (assumed)")}</td>
                  <td>{r.valency ?? 1}</td>
                  <td>
                    {r.is_isotype
                      ? ""
                      : (r.matched_isotype ?? "only one on the line")}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <div className="qfacs-block">
          <h3>Plates</h3>
          {setup.plates.length > 1 && (
            <div className="qfacs-tabs" role="tablist">
              {setup.plates.map((p) => (
                <button
                  key={p.plate_id}
                  type="button"
                  role="tab"
                  aria-selected={p.plate_id === plate}
                  className={p.plate_id === plate ? "on" : ""}
                  onClick={() => qfacs.pickPlate(p.plate_id)}
                >
                  {p.plate_id}
                </button>
              ))}
            </div>
          )}
          {config.plates
            .filter((p) => p.plate_id === plate)
            .map((p) => {
              const i = config.plates.indexOf(p);
              const group = state.groups.find(
                (g) =>
                  g.members.length === p.samples.length &&
                  g.members.every((m) => p.samples.includes(m)),
              );
              const value =
                p.samples.length === 0
                  ? "auto"
                  : group
                    ? `group:${group.id}`
                    : "chosen";
              const options = [
                {
                  value: "auto",
                  label:
                    setup.plates.length > 1
                      ? "Samples whose plate is this plate"
                      : "Every sample",
                },
                ...state.groups.map((g) => ({
                  value: `group:${g.id}`,
                  label: `Group ${g.name} (${g.members.length})`,
                })),
                ...(value === "chosen"
                  ? [
                      {
                        value: "chosen",
                        label: `${p.samples.length} chosen samples`,
                      },
                    ]
                  : []),
              ];
              return (
                <div key={p.plate_id}>
                  <div className="qfacs-fields">
                    <Choice
                      label={`Samples of ${p.plate_id}`}
                      value={value}
                      options={options}
                      onChange={(next) => {
                        if (next === "chosen") return;
                        const members =
                          next === "auto"
                            ? []
                            : (state.groups.find(
                                (g) => `group:${g.id}` === next,
                              )?.members ?? []);
                        change(
                          {
                            ...config,
                            plates: config.plates.map((q, j) =>
                              j === i ? { ...q, samples: members } : q,
                            ),
                          },
                          `Choose the samples of plate ${p.plate_id}`,
                        );
                      }}
                    />
                  </div>
                  <p className="qfacs-hint">
                    Bead run{" "}
                    {setup.plates.find((q) => q.plate_id === p.plate_id)
                      ?.bead_run || "?"}{" "}
                    · wells by $WELLID or by the well the file name starts with
                  </p>
                </div>
              );
            })}
          {plate !== null && (
            <PlateMap
              plate={plate}
              layout={setup.layout}
              reagentColor={colors}
              wells={state.run?.results.wells ?? null}
              uses={state.run?.samples ?? null}
            />
          )}
          <ul className="qfacs-legend">
            {setup.layout
              .filter((line) => line.plate_id === plate)
              .map((line) => (
                <li key={`${line.row}-${line.reagent}`}>
                  <span
                    className="qfacs-swatch"
                    style={{ background: colors(line.reagent) }}
                  />
                  {line.row}: {line.cell_line} · {line.reagent},{" "}
                  {short(line.top_conc_ug_ml)} µg/mL ÷{" "}
                  {short(line.dilution_factor)} × {line.n_points}
                  {line.blank_cols.length > 0
                    ? `, no antibody in ${line.blank_cols.join(", ")}`
                    : ""}
                </li>
              ))}
          </ul>
        </div>
      </div>
    </section>
  );
}

type Pair = {
  line: string;
  reagent: string;
  iso: FitRow | null;
  ns: FitRow | null;
};

function pairsOf(fits: FitRow[]): Pair[] {
  const out: Pair[] = [];
  for (const f of fits) {
    let pair = out.find(
      (p) => p.line === f.cell_line && p.reagent === f.reagent,
    );
    if (!pair) {
      pair = { line: f.cell_line, reagent: f.reagent, iso: null, ns: null };
      out.push(pair);
    }
    if (f.model === "NS") pair.ns = f;
    else pair.iso = f;
  }
  return out;
}

/** The math of one number of a fit. */
function fitMath(row: FitRow, number: "antigens" | "kd" | "r2" | "ns_vs_iso"): MathRequest {
  const { cell_line, reagent, model } = row;
  return { command: "math.qfacs", args: { of: "fit", cell_line, reagent, model, number } };
}

/** The math of one number of a bead line. */
function beadMath(bead_run: string, number: "slope" | "r2"): MathRequest {
  return { command: "math.qfacs", args: { of: "bead", bead_run, number } };
}

function Antigens({ row, missing }: { row: FitRow | null; missing: string }) {
  if (row === null) return <td className="qfacs-cell none">{missing}</td>;
  const text = row.fit.nd
    ? "ND"
    : row.antigens !== null
      ? whole(sig3(row.antigens))
      : "not fitted";
  const flags = flagText(row.flags);
  const ok = flags === "OK";
  return (
    <td className={ok ? "qfacs-cell ok" : "qfacs-cell flagged"} title={flags}>
      <span className="qfacs-value">
        <MathNumber request={fitMath(row, "antigens")}>{text}</MathNumber>
      </span>
      <span className="qfacs-flag">
        {ok ? <CheckIcon /> : <WarningIcon />}
        {ok ? "OK" : flags}
      </span>
    </td>
  );
}

function AntigenTable({
  pairs,
  model,
}: {
  pairs: Pair[];
  model: "iso" | "ns";
}) {
  const lines = [...new Set(pairs.map((p) => p.line))];
  const reagents = [...new Set(pairs.map((p) => p.reagent))];
  return (
    <table className="qfacs-table antigens">
      <thead>
        <tr>
          <th>Cell line</th>
          {reagents.map((r) => (
            <th key={r}>{r}</th>
          ))}
        </tr>
      </thead>
      <tbody>
        {lines.map((line) => (
          <tr key={line}>
            <th scope="row">{line}</th>
            {reagents.map((r) => {
              const pair = pairs.find(
                (p) => p.line === line && p.reagent === r,
              );
              if (!pair) return <td key={r} />;
              return model === "iso" ? (
                <Antigens
                  key={r}
                  row={pair.iso}
                  missing="no isotype: see NS fit"
                />
              ) : (
                <Antigens key={r} row={pair.ns} missing="–" />
              );
            })}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Outputs({ state }: { state: QfacsState }) {
  const run = state.run;
  if (state.running && run === null) {
    return (
      <section className="qfacs-result qfacs-empty">
        Measuring every well through the gates…
      </section>
    );
  }
  if (run === null) {
    return (
      <section className="qfacs-result qfacs-empty">
        {state.problem ? (
          <p className="qfacs-problem">{state.problem}</p>
        ) : (
          <p>
            Run the analysis to see the bead curve and the antigens per cell.
          </p>
        )}
      </section>
    );
  }
  const { results } = run;
  const errors = results.issues.filter((i) => i.level === "error");
  const pairs = pairsOf(results.fits);
  return (
    <section className="qfacs-result" aria-label="qFACS results">
      {state.problem && <p className="qfacs-problem">{state.problem}</p>}
      {(run.problems.length > 0 ||
        errors.length > 0 ||
        results.notes.length > 0) && (
        <ul className="qfacs-issues">
          {errors.map((i, k) => (
            <li key={`e${k}`} className="error">
              <WarningIcon />
              <span>
                {i.section}: {i.message}
              </span>
            </li>
          ))}
          {run.problems.map((p, k) => (
            <li key={`p${k}`} className="warning">
              <WarningIcon />
              <span>{p}</span>
            </li>
          ))}
          {results.notes.map((n, k) => (
            <li key={`n${k}`} className="note">
              <span>{n}</span>
            </li>
          ))}
        </ul>
      )}

      <h2>Bead curve</h2>
      <div className="qfacs-beads">
        {results.beads.map((curve) => (
          <figure key={curve.bead_run} className="qfacs-figure">
            <BeadChart curve={curve} />
            <figcaption>
              <strong>{curve.bead_run}</strong>
              {run.bead_samples[curve.bead_run]
                ? ` · ${run.bead_samples[curve.bead_run]}`
                : ""}{" "}
              · slope{" "}
              <MathNumber request={beadMath(curve.bead_run, "slope")}>
                {curve.slope.toFixed(4)}
              </MathNumber>{" "}
              · R²{" "}
              <MathNumber request={beadMath(curve.bead_run, "r2")}>
                {curve.r2.toFixed(5)}
              </MathNumber>{" "}
              ·{" "}
              <span
                className={curve.qc === "PASS" ? "qfacs-pass" : "qfacs-check"}
              >
                {curve.qc}
              </span>
            </figcaption>
          </figure>
        ))}
        {results.beads.length === 0 && (
          <p className="qfacs-hint">No bead curve: see the problems above.</p>
        )}
      </div>

      {pairs.length > 0 && (
        <>
          <h2>Antigens per cell: isotype subtracted</h2>
          <AntigenTable pairs={pairs} model="iso" />
          <h2>Antigens per cell: NS fit (no isotype subtraction)</h2>
          <AntigenTable pairs={pairs} model="ns" />
          <p className="qfacs-hint">
            Antigens/cell = fitted Bmax × valency, 3 significant figures. ND =
            no specific binding. Flags are QC notes; no values were excluded.
            Click a number, or a well of the plate, to see its math.
          </p>

          <h2>Binding curves</h2>
          <div className="qfacs-curves">
            {pairs.map((pair) => (
              <div
                key={`${pair.line}-${pair.reagent}`}
                className="qfacs-curve-pair"
              >
                <h3>
                  {pair.line} · {pair.reagent}
                  {pair.ns?.ns_vs_iso != null && (
                    <span className="qfacs-hint">
                      {" "}
                      · NS ÷ isotype{" "}
                      <MathNumber request={fitMath(pair.ns, "ns_vs_iso")}>
                        {pair.ns.ns_vs_iso.toFixed(2)}
                      </MathNumber>
                    </span>
                  )}
                </h3>
                <div className="qfacs-curve-charts">
                  {[pair.iso, pair.ns].map((row, k) =>
                    row ? (
                      <figure key={k} className="qfacs-figure">
                        <BindingChart row={row} />
                        <figcaption>
                          {row.model === "NS" ? "NS fit" : "Isotype subtracted"}
                          {row.fit.nd ? (
                            " · ND"
                          ) : (
                            <>
                              {" · Kd "}
                              <MathNumber request={fitMath(row, "kd")}>
                                {short(row.fit.kd)}
                              </MathNumber>
                              {" µg/mL · R² "}
                              <MathNumber request={fitMath(row, "r2")}>
                                {short(row.fit.r2, 4)}
                              </MathNumber>
                            </>
                          )}
                        </figcaption>
                      </figure>
                    ) : (
                      <figure
                        key={k}
                        className="qfacs-figure qfacs-chart-empty"
                      >
                        No isotype data: see the NS fit
                      </figure>
                    ),
                  )}
                </div>
              </div>
            ))}
          </div>
        </>
      )}
    </section>
  );
}
