import { useState } from "react";
import type { ChannelReply, ControlRow, ControlUse, SampleRow } from "../../engine/types";
import { type CompState, type CompStore, type ControlDraft, notReady, otherwiseNamed } from "../../state/comp";
import { useAppState } from "../../state/store";
import { CheckIcon, CloseIcon, PlusIcon, WarningIcon } from "../icons";
import { MapSaver, PlatePanel } from "./PlatePanel";
import { SamplePicker } from "./SamplePicker";
import { SavedMatrices } from "./SavedMatrices";
import { shortDetector, tintColor } from "./series";

const count = (n: number) => n.toLocaleString("en-US");

/** What the engine found for one control, in a line or two. */
function ControlResult({ row, channels }: { row: ControlRow; channels: ChannelReply | null }) {
  const detector = row.detector === null ? null : (channels?.detectors[row.detector]?.name ?? null);
  let found: string;
  if (row.outcome === "stain") {
    const where = detector === null ? "" : `, brightest in ${shortDetector(detector)}`;
    const strength = row.separation === null ? "" : `, separation ${row.separation.toFixed(row.separation < 10 ? 1 : 0)}`;
    found = `${row.stain ?? "Stain"}${where}. ${count(row.positive ?? 0)} stained events${strength}.`;
  } else if (row.outcome === "unstained") {
    found = `Unstained${row.reference ? ", the reference for the stains" : ""}. ${count(row.gated)} of ${count(row.events)} events used.`;
  } else {
    found = row.problem ?? "It could not be used.";
  }
  return (
    <div className="comp-found">
      <p className={row.outcome === "failed" ? "comp-found-line bad" : "comp-found-line good"}>
        {row.outcome === "failed" ? <WarningIcon /> : <CheckIcon />}
        <span>{row.outcome === "failed" ? `Not used: ${found}` : found}</span>
      </p>
      {row.notices.map((notice) => (
        <p className="comp-found-line note" key={notice}>
          <WarningIcon />
          <span>{notice}</span>
        </p>
      ))}
    </div>
  );
}

function Control({
  draft,
  sample,
  row,
  channels,
  others,
  comp,
}: {
  draft: ControlDraft;
  sample: SampleRow | undefined;
  row: ControlRow | undefined;
  channels: ChannelReply | null;
  /** How many controls of the same color have another stain name. */
  others: number;
  comp: CompStore;
}) {
  const name = sample?.name ?? `Sample ${draft.sample}`;
  return (
    <li className="comp-control" data-use={draft.use}>
      <span className="comp-swatch large" style={{ background: tintColor(draft.tint) }} />
      <div className="comp-control-body">
        <div className="comp-control-top">
          <span className="comp-control-name clip" title={sample?.path}>
            {name}
          </span>
          {sample?.well != null && <span className="comp-control-well">{sample.well}</span>}
          <button
            type="button"
            className="icon-button"
            aria-label={`Take ${name} out of the controls`}
            title="Take out of the controls"
            onClick={() => comp.removeControl(draft.sample)}
          >
            <CloseIcon />
          </button>
        </div>
        <div className="comp-control-fields">
          <select
            aria-label={`Use of ${name}`}
            value={draft.use}
            onChange={(event) => comp.setUse(draft.sample, event.target.value as ControlUse)}
          >
            <option value="unstained">Unstained</option>
            <option value="stain">Single stain</option>
            <option value="auto">Let FlowGo decide</option>
          </select>
          {draft.use !== "unstained" && (
            <>
              <input
                aria-label={`Stain of ${name}`}
                list="comp-stain-names"
                placeholder="Stain name"
                title="The name of the stain, such as PE. Left empty, it is named after its detector."
                value={draft.stain}
                onChange={(event) => comp.setStain(draft.sample, event.target.value)}
              />
              <select
                aria-label={`Detector of ${name}`}
                title="The detector that measures this stain"
                value={draft.detector ?? ""}
                onChange={(event) => comp.setDetector(draft.sample, event.target.value === "" ? null : event.target.value)}
              >
                <option value="">Detector: auto</option>
                {channels?.detectors.map((detector) => (
                  <option key={detector.name} value={detector.name}>
                    {detector.stain === null ? detector.name : `${detector.name} (${detector.stain})`}
                  </option>
                ))}
              </select>
            </>
          )}
        </div>
        {others > 0 && (
          <button type="button" className="link" onClick={() => comp.nameColor(draft)}>
            Name the other {others === 1 ? "control" : `${others} controls`} of this color {draft.stain.trim()} too
          </button>
        )}
        {row !== undefined && <ControlResult row={row} channels={channels} />}
        {row === undefined && draft.why !== undefined && <p className="comp-control-why">{draft.why}</p>}
      </div>
    </li>
  );
}

/** The left side of the screen: the controls and their uses, the method, and the stored matrices. */
export function ControlsPanel({ comp, state }: { comp: CompStore; state: CompState }) {
  const { samples } = useAppState();
  const [picking, setPicking] = useState(false);
  const { controls, channels, method, autofluorescence, preview, stale, working } = state;
  const blocked = notReady(controls);
  const targets = comp.scoped().length;
  const unstained = controls.some((control) => control.use !== "stain");
  // The results belong to the controls as they were when the matrix was built.
  const rows = stale || preview === null ? [] : preview.controls;
  const stains = [...new Set((channels?.detectors ?? []).flatMap((detector) => (detector.stain === null ? [] : [detector.stain])))];

  return (
    <section className="comp-side" aria-label="Controls">
      <div className="comp-side-scroll">
        <PlatePanel comp={comp} state={state} />
        <div className="panel-head">
          <h2>Controls</h2>
          <span className="count">{controls.length}</span>
          <span className="comp-space" />
          {controls.length > 0 && (
            <button type="button" className="link" onClick={comp.clearControls}>
              Clear
            </button>
          )}
        </div>
        {controls.length === 0 ? (
          <p className="comp-empty">
            Add the samples you recorded as controls: one for each stain on its own, and one without any stain.
          </p>
        ) : (
          <ul className="comp-control-list">
            {controls.map((draft) => (
              <Control
                key={draft.sample}
                draft={draft}
                sample={samples.find((sample) => sample.id === draft.sample)}
                row={rows.find((row) => row.sample === draft.sample)}
                channels={channels}
                others={otherwiseNamed(controls, draft).length}
                comp={comp}
              />
            ))}
          </ul>
        )}
        <datalist id="comp-stain-names">
          {stains.map((stain) => (
            <option key={stain} value={stain} />
          ))}
        </datalist>
        <div className="comp-add">
          <button type="button" className="button" onClick={() => setPicking(true)}>
            <PlusIcon />
            <span>Add controls…</span>
          </button>
          {controls.length > 0 && <MapSaver comp={comp} state={state} />}
        </div>

        <div className="comp-options">
          <div className="comp-option">
            <span className="comp-option-name" id="comp-method">
              Method
            </span>
            <div className="comp-segments" role="radiogroup" aria-labelledby="comp-method">
              <button
                type="button"
                role="radio"
                aria-checked={method === "compensation"}
                className={method === "compensation" ? "on" : ""}
                onClick={() => comp.setMethod("compensation")}
              >
                Compensation
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={method === "spectral"}
                className={method === "spectral" ? "on" : ""}
                onClick={() => comp.setMethod("spectral")}
              >
                Spectral unmixing
              </button>
            </div>
          </div>
          <p className="comp-hint">
            {method === "compensation"
              ? "One detector per stain, for a conventional cytometer."
              : "Every detector for every stain, for a spectral cytometer."}
            {channels !== null &&
              ` ${channels.cytometer ?? "This instrument"} has ${channels.detectors.length} fluorescence detectors.`}
          </p>
          {method === "spectral" && (
            <label className="comp-check">
              <input
                type="checkbox"
                checked={autofluorescence}
                onChange={(event) => comp.setAutofluorescence(event.target.checked)}
              />
              <span>
                Find and remove autofluorescence
                <small>
                  {unstained
                    ? "FlowGo finds the cells' own glow in the unstained controls and unmixes it as signals of its own."
                    : "This needs an unstained control. Add one, or set a control's use to Unstained."}
                </small>
              </span>
            </label>
          )}
        </div>

        <SavedMatrices comp={comp} state={state} />
      </div>
      <div className="comp-run">
        <button
          type="button"
          className="button primary large"
          title="Build the matrix, save it and give it to the samples to unmix, as one step of undo"
          disabled={(blocked !== null && controls.length > 0) || working !== null || targets === 0}
          onClick={() => void comp.unmix()}
        >
          {working === "unmix" ? "Unmixing…" : "Build and apply"}
        </button>
        <button
          type="button"
          className="button large"
          title="Build the matrix to look at it. Nothing is saved until you apply it"
          disabled={blocked !== null || working !== null}
          onClick={() => void comp.run()}
        >
          {working === "run" ? "Building…" : preview !== null && !stale ? "Build again" : "Build matrix"}
        </button>
        <span className="comp-run-note">
          {targets === 0
            ? "Pick the samples to unmix first."
            : controls.length === 0
              ? "With no control listed, FlowGo looks for them in the plate map or the samples' names."
              : (blocked ??
                `Build and apply gives the matrix to ${targets.toLocaleString("en-US")} ${targets === 1 ? "sample" : "samples"} in one step, which undo takes back.`)}
        </span>
      </div>
      {picking && (
        <SamplePicker
          samples={samples}
          taken={new Set(controls.map((control) => control.sample))}
          onAdd={comp.addControls}
          onClose={() => setPicking(false)}
        />
      )}
    </section>
  );
}
