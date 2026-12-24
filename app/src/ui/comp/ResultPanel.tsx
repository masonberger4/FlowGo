import type { CompQuality, StoredMatrix } from "../../engine/types";
import type { CompState, CompStore, Target } from "../../state/comp";
import { useAppState } from "../../state/store";
import { WarningIcon } from "../icons";
import { TrashIcon } from "./icons";
import { MatrixTable } from "./MatrixTable";
import { describeMatrix, matrixSpectra, percent, previewSpectra, rowTints } from "./series";
import { TargetOptions } from "./PlatePanel";
import { SpectrumChart } from "./SpectrumChart";

const count = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

function Steps() {
  return (
    <div className="comp-steps">
      <h2>Build a matrix from your controls</h2>
      <ol>
        <li>
          <strong>Add the control samples.</strong> One for each stain on its own, and one without any stain.
        </li>
        <li>
          <strong>Say what each one is.</strong> Unstained, or a single stain with its name. FlowGo finds the
          stain's detector and its stained events by itself.
        </li>
        <li>
          <strong>Build the matrix.</strong> You see every control as FlowGo read it, the signatures and the
          matrix before anything is saved.
        </li>
        <li>
          <strong>Apply it.</strong> The matrix is stored in the workspace and given to your samples as one step,
          which undo takes back.
        </li>
      </ol>
      <p>
        <strong>Build and apply</strong> does the last two at once. Keep the wells of your controls as a control
        map, and the next plate with the same layout needs only the map and that button.
      </p>
    </div>
  );
}

/** The bar under a preview: the matrix's name, the samples that get it, and the button that stores it. */
function ApplyBar({ comp, state }: { comp: CompStore; state: CompState }) {
  const { name, target, stale, working, storedAs, saved } = state;
  const stored = saved.find((row) => row.id === storedAs);
  return (
    <div className="comp-apply">
      <label className="comp-apply-field">
        <span>Name</span>
        <input value={name} aria-label="Name of the matrix" onChange={(event) => comp.setName(event.target.value)} />
      </label>
      <label className="comp-apply-field">
        <span>Apply to</span>
        <select value={target} aria-label="Samples to apply to" onChange={(event) => comp.setTarget(event.target.value as Target)}>
          <TargetOptions comp={comp} />
          <option value="none">No sample yet: only save the matrix</option>
        </select>
      </label>
      <button
        type="button"
        className="button primary large"
        disabled={stale || working !== null || storedAs !== null}
        onClick={() => void comp.apply()}
      >
        {working === "apply" ? "Applying…" : target === "none" ? "Save matrix" : "Apply matrix"}
      </button>
      <p className="comp-apply-note">
        {stored !== undefined ? (
          <>
            Stored as {stored.name}.{" "}
            <button type="button" className="link" onClick={() => void comp.view(stored.id)}>
              Show it
            </button>
          </>
        ) : stale ? (
          "The controls changed. Build the matrix again before applying it."
        ) : (
          "Samples that lack the matrix's detectors are left out and listed. Undo takes the matrix off again."
        )}
      </p>
    </div>
  );
}

/** What was said when the matrix was built about light in the samples that none of its rows explains. */
function UnexplainedLight({ quality }: { quality: CompQuality | null | undefined }) {
  const found = quality?.unexplained;
  if (found === undefined) return null;
  return (
    <p className="comp-banner">
      <WarningIcon />
      <span>
        When this was built, {found.samples.length} of {found.looked_at} samples carried light that no row explains, most
        of it in {found.detectors[0] ?? "no one detector"}. It may be a dye without a control. The stains' results are off
        in those samples.
      </span>
    </p>
  );
}

/** The stains that got no row for their color when the matrix was built. */
function WrongColor({ quality }: { quality: CompQuality | null | undefined }) {
  return (quality?.wrong_color ?? []).map((found) => (
    <p className="comp-banner" key={found.stain}>
      <WarningIcon />
      <span>
        {found.stain} has no result here. Its controls had the wrong color: brightest in {found.detector}
        {found.expected !== undefined && `, while ${found.dye} shines in ${found.expected}`}. Build the matrix again with a
        brighter control.
      </span>
    </p>
  ));
}

/** The samples whose cells read below zero when the matrix was built. A preview's notes already say it in words. */
function ReadsLow({ quality, said = false }: { quality: CompQuality | null | undefined; said?: boolean }) {
  const { samples } = useAppState();
  const found = quality?.reads_low;
  if (found === undefined) return null;
  const names = new Map(samples.map((sample) => [sample.id, sample.name]));
  return (
    <>
      {!said && (
        <p className="comp-banner">
          <WarningIcon />
          <span>
            In {found.samples.length} of {found.looked_at} samples, part of the cells read below zero in{" "}
            {found.detectors.join(", ")}. The values are so in the files.{" "}
            {found.stains.length === 0 ? "Stains that shine there" : found.stains.join(", ")} can come out too low in those
            cells.
          </span>
        </p>
      )}
      <details className="comp-low">
        <summary>Samples with cells below zero ({found.samples.length})</summary>
        <ul>
          {found.samples.map((low) => (
            <li key={low.sample}>
              {names.get(low.sample) ?? "A sample no longer here"}: {percent(low.share)}% of its cells in {low.detector}
            </li>
          ))}
        </ul>
      </details>
    </>
  );
}

/** How good the controls of each stain were, one line each. */
function StainGrades({ quality }: { quality: CompQuality | null | undefined }) {
  return (quality?.stains ?? []).map((stain) => (
    <p className="comp-stain-quality" key={stain.stain}>
      {stain.stain}: {stain.grade} control
      {stain.stain_index !== undefined && `, stain index ${stain.stain_index}`}
      {stain.controls > 1 && `, ${stain.used.length} of ${stain.controls} controls used`}
      {stain.background_spread !== undefined &&
        `. Unstained cells land at ${Math.round(stain.background_median ?? 0).toLocaleString()} with a spread of ${Math.round(stain.background_spread).toLocaleString()}`}
      .
    </p>
  ));
}

function Preview({ comp, state }: { comp: CompStore; state: CompState }) {
  const preview = state.preview;
  if (preview === null) return <Steps />;
  const spectra = previewSpectra(preview, state.controls);
  const { matrix, autofluorescence: glow } = preview;
  const failed = preview.controls.filter((row) => row.outcome === "failed").length;
  return (
    <>
      <header className="comp-result-head">
        <h2>
          {matrix === null
            ? "No matrix"
            : `${matrix.spectral ? "Unmixing" : "Compensation"} matrix, ${state.storedAs === null ? "not saved yet" : "saved"}`}
        </h2>
        {matrix !== null && <p>{describeMatrix(matrix)}</p>}
      </header>
      {state.stale && (
        <p className="comp-banner">
          <WarningIcon />
          <span>The controls changed since this was built. It shows the controls as they were.</span>
        </p>
      )}
      {preview.problem !== null && (
        <p className="comp-banner bad">
          <WarningIcon />
          <span>{preview.problem}</span>
        </p>
      )}
      {failed > 0 && matrix !== null && (
        <p className="comp-banner">
          <WarningIcon />
          <span>
            {count(failed, "control was", "controls were")} not used. The reason is beside {failed === 1 ? "it" : "each"} in
            the list.
          </span>
        </p>
      )}
      {preview.notes.map((note) => (
        <p className="comp-banner" key={note}>
          <WarningIcon />
          <span>{note}</span>
        </p>
      ))}
      <ReadsLow quality={preview.quality} said />
      <StainGrades quality={preview.quality} />
      {spectra.series.length > 0 && <SpectrumChart spectra={spectra} title="Signatures of the controls" />}
      {glow !== null && (
        <p className="comp-glow-line">
          Autofluorescence: {count(glow.signatures.length, "signature", "signatures")} found in{" "}
          {count(glow.events, "unstained event", "unstained events")}
          {glow.explained !== null && `, describing ${percent(glow.explained)}% of their light`}. Each is
          unmixed as a signal of its own, so it no longer adds to the stains.
        </p>
      )}
      {matrix !== null && <MatrixTable matrix={matrix} tints={rowTints(matrix, spectra)} />}
      {matrix !== null && <ApplyBar comp={comp} state={state} />}
    </>
  );
}

/** A stored matrix: what it holds, who uses it, and what can be done with it. */
function Stored({ comp, state, stored }: { comp: CompStore; state: CompState; stored: StoredMatrix }) {
  const { samples, selected } = useAppState();
  const { matrix } = stored;
  const spectra = matrixSpectra(matrix);
  const chosen = samples.filter((sample) => selected.has(sample.id)).map((sample) => sample.id);
  const busy = state.working !== null;
  return (
    <>
      <header className="comp-result-head">
        <h2>{matrix.name}</h2>
        <p>
          {matrix.spectral ? "Unmixing matrix" : "Compensation matrix"}: {describeMatrix(matrix)}.{" "}
          {stored.samples.length === 0
            ? "No sample uses it."
            : `Used by ${count(stored.samples.length, "sample", "samples")} of ${samples.length.toLocaleString("en-US")}.`}
        </p>
      </header>
      <div className="comp-actions">
        <button
          type="button"
          className="button"
          disabled={busy || samples.length === 0}
          onClick={() => void comp.assign(stored.id, samples.map((sample) => sample.id))}
        >
          Apply to all samples
        </button>
        <button
          type="button"
          className="button"
          disabled={busy || chosen.length === 0}
          title={chosen.length === 0 ? "Select samples in the sample list first" : undefined}
          onClick={() => void comp.assign(stored.id, chosen)}
        >
          {chosen.length === 0 ? "Apply to the selected samples" : `Apply to the ${count(chosen.length, "selected sample", "selected samples")}`}
        </button>
        <button
          type="button"
          className="button"
          disabled={busy || stored.samples.length === 0}
          onClick={() => void comp.assign(null, stored.samples)}
        >
          Take off its samples
        </button>
        {stored.setup !== null && stored.setup.controls.length > 0 && (
          <button type="button" className="button" disabled={busy} onClick={() => comp.restart(stored)}>
            Start again from its controls
          </button>
        )}
        <span className="comp-space" />
        <button type="button" className="button danger" disabled={busy} onClick={() => void comp.remove(stored.id)}>
          <TrashIcon />
          <span>Delete</span>
        </button>
        <button type="button" className="button quiet" onClick={comp.closeView}>
          Close
        </button>
      </div>
      <WrongColor quality={stored.setup?.quality} />
      <UnexplainedLight quality={stored.setup?.quality} />
      <ReadsLow quality={stored.setup?.quality} />
      <StainGrades quality={stored.setup?.quality} />
      {matrix.spectral && <SpectrumChart spectra={spectra} title="Signatures in the matrix" />}
      <MatrixTable matrix={matrix} tints={rowTints(matrix, spectra)} />
    </>
  );
}

/** The right side of the screen: the matrix being built, or a stored one. */
export function ResultPanel({ comp, state }: { comp: CompStore; state: CompState }) {
  return (
    <section className="comp-result" aria-label="Matrix">
      {state.viewing !== null ? (
        <Stored comp={comp} state={state} stored={state.viewing} />
      ) : (
        <Preview comp={comp} state={state} />
      )}
    </section>
  );
}
