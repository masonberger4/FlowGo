import type { MatrixRow } from "../../engine/types";
import type { CompState, CompStore } from "../../state/comp";
import { isGlow } from "./series";

function summary(row: MatrixRow): string {
  const glow = row.outputs.filter((output) => isGlow(output)).length;
  const stains = row.outputs.length - glow;
  const parts = [row.spectral ? "Unmixing" : "Compensation", `${stains} ${stains === 1 ? "stain" : "stains"}`];
  if (glow > 0) parts.push(`${glow} autofluorescence`);
  parts.push(row.samples.length === 0 ? "not in use" : `${row.samples.length.toLocaleString("en-US")} ${row.samples.length === 1 ? "sample" : "samples"}`);
  return parts.join(" · ");
}

/** The matrices stored in the workspace. Picking one shows it in place of the preview. */
export function SavedMatrices({ comp, state }: { comp: CompStore; state: CompState }) {
  const { saved, viewing } = state;
  return (
    <div className="comp-saved">
      <div className="panel-head">
        <h2>Matrices in this workspace</h2>
        <span className="count">{saved.length}</span>
      </div>
      {saved.length === 0 ? (
        <p className="comp-empty">None yet. A matrix you apply is kept here, and undo takes it away again.</p>
      ) : (
        <ul>
          {saved.map((row) => (
            <li key={row.id}>
              <button
                type="button"
                className={viewing?.id === row.id ? "comp-saved-row on" : "comp-saved-row"}
                aria-pressed={viewing?.id === row.id}
                onClick={() => (viewing?.id === row.id ? comp.closeView() : void comp.view(row.id))}
              >
                <span className="comp-saved-name clip">{row.name}</span>
                <span className="comp-saved-sub clip">{summary(row)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
