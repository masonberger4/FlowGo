import { useEffect } from "react";
import "../../styles/embed.css";
import { cellImagesStore, useCellImagesState } from "../../state/cellImages";
import {
  cellMeasureStore,
  measureArguments,
  MEASURES,
  numberingNote,
  threeDigits,
  useCellMeasureState,
  type Measure,
} from "../../state/cellMeasure";
import { progressShare } from "../../state/embed";
import { useStore } from "../../state/store";

const number = (value: number) => value.toLocaleString("en-US");

function Checks<T extends string>(props: {
  label: string;
  items: { id: T; title: string; about?: string }[];
  on: (id: T) => boolean;
  disabled: boolean;
  toggle: (id: T, on: boolean) => void;
}) {
  return (
    <fieldset className="cm-checks">
      <legend>{props.label}</legend>
      {props.items.map((item) => (
        <label key={item.id} title={item.about}>
          <input type="checkbox" checked={props.on(item.id)} disabled={props.disabled} onChange={(event) => props.toggle(item.id, event.target.checked)} />
          {item.title}
        </label>
      ))}
    </fieldset>
  );
}

/** The part of the gallery that measures the cells it shows. */
export function CellMeasure() {
  const store = useStore();
  const cells = cellImagesStore(store);
  const gallery = useCellImagesState(cells);
  const panel = cellMeasureStore(store);
  const state = useCellMeasureState(panel);
  const { sample, population, folder, first, list } = gallery;

  useEffect(() => {
    panel.aim(sample === null || folder === null ? null : { sample, population, folder, first });
  }, [panel, sample, population, folder, first]);

  // What the comparison settled holds for the gallery too.
  const { check } = state;
  const settled = check?.numbering === "matched" && first === null ? check.first : null;
  useEffect(() => {
    if (settled !== null) void cells.setFirst(settled === 0 ? 0 : 1);
  }, [cells, settled]);

  const share = progressShare(state.status);
  const off = state.running;
  const args = measureArguments(state);
  const everyone = list === null || list.population_events === list.with_images || population === null;

  return (
    <section className="cm-panel" aria-label="Measure cells">
      {check === null ? (
        state.problem === null && (
          <p className="cm-note">
            <span className="spinner" /> Looking at the images…
          </p>
        )
      ) : (
        <>
          <p className={check.numbering === "assumed" ? "cm-note cm-stop" : "cm-note"}>{numberingNote(check)}</p>
          {check.warning !== null && (
            <p className="cm-note cm-stop" role="alert">
              {check.warning}
            </p>
          )}
          <div className="cm-row">
            <label>
              Outline cells in
              <select aria-label="Outline cells in" value={check.outline} disabled={off || state.checking} onChange={(event) => panel.setOutline(event.target.value)}>
                {check.channels.map((name) => (
                  <option key={name}>{name}</option>
                ))}
              </select>
            </label>
            <label title="How far above the background a pixel has to be to count as the cell. One value for the whole sample. The outline is drawn on the images below.">
              Threshold
              <input
                type="number"
                aria-label="Threshold"
                min={0}
                step="any"
                disabled={off}
                placeholder={check.threshold === null ? "Type one" : `${threeDigits(check.threshold)} (automatic)`}
                value={state.threshold ?? ""}
                onChange={(event) => {
                  const value = Number(event.target.value);
                  panel.change({ threshold: event.target.value.trim() !== "" && Number.isFinite(value) && value > 0 ? value : null });
                }}
              />
            </label>
            <label>
              Measure
              <select aria-label="Cells to measure" value={state.scope} disabled={off} onChange={(event) => panel.change({ scope: event.target.value === "all" ? "all" : "population" })}>
                <option value="all">Every cell with an image{list ? ` (up to ${number(list.images)})` : ""}</option>
                {population !== null && <option value="population">Only {gallery.populationName}{list ? ` (${number(list.with_images)})` : ""}</option>}
              </select>
            </label>
          </div>
          <Checks
            label="Channels"
            items={check.channels.map((name) => ({ id: name, title: name }))}
            on={(name) => !state.without.includes(name)}
            disabled={off}
            toggle={(name, on) => panel.change({ without: on ? state.without.filter((other) => other !== name) : [...state.without, name] })}
          />
          <Checks<Measure>
            label="Measurements"
            items={MEASURES}
            on={(id) => state.measures.includes(id)}
            disabled={off}
            toggle={(id, on) => panel.change({ measures: on ? [...state.measures, id] : state.measures.filter((other) => other !== id) })}
          />
          {off ? (
            <div className="em-progress" role="status" aria-label="Measuring progress">
              <div className="em-track">
                <div className={share === null ? "em-fill em-unknown" : "em-fill"} style={share === null ? undefined : { width: `${(share * 100).toFixed(1)}%` }} />
              </div>
              <span>{share !== null && state.status ? `${number(state.status.step)} of ${number(state.status.of)} cells` : "Looking at the images…"}</span>
              <button type="button" className="button" onClick={() => void panel.cancel()}>
                Stop
              </button>
            </div>
          ) : (
            <div className="cm-row">
              <button type="button" className="button primary" disabled={args === null || state.checking} onClick={() => void panel.run()}>
                Measure cells
              </button>
              <span className="cm-soft">
                Adds parameters you can plot, gate and use in statistics.
                {state.scope === "population" && !everyone ? " Events outside this population get no value." : ""} Not yet compared with the A8's own image measurements.
              </span>
            </div>
          )}
        </>
      )}
      {state.problem !== null && (
        <p className="em-problem" role="alert">
          {state.problem}
        </p>
      )}
      {state.done !== null && <p className="em-done">{state.done}</p>}
      {state.runs.length > 0 && (
        <ul className="em-runs" aria-label="Measurements of this sample">
          {state.runs.map((run) => (
            <li key={run.id}>
              <span title={run.outputs.map((output) => output.name).join(", ")}>
                {run.summary}, {run.outputs.length} {run.outputs.length === 1 ? "parameter" : "parameters"}
              </span>
              <button type="button" className="link-button" disabled={off} onClick={() => void panel.remove(run.id)}>
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
