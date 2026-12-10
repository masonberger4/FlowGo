import type { MatrixSpec } from "../../engine/types";
import { percent, shortDetector, tintColor } from "./series";

/**
 * The matrix as a table: one row per result, one column per detector, each value as a percentage of the
 * row's own detector and shaded by its size. A spectral matrix is wide, so the table scrolls sideways under
 * its first column.
 */
export function MatrixTable({ matrix, tints }: { matrix: MatrixSpec; tints: readonly number[] }) {
  const columns = matrix.detectors.length;
  const upright = columns > 12;
  return (
    <div className="comp-matrix-scroll">
      <table className={upright ? "comp-matrix upright" : "comp-matrix"}>
        <caption>
          {matrix.spectral
            ? "Each row is a signal's share in every detector, in percent of its brightest."
            : "Each row is a stain's spill into every other stain's detector, in percent of its own."}
        </caption>
        <thead>
          <tr>
            <th scope="col" className="comp-matrix-corner">
              {matrix.spectral ? "Signal" : "Stain"}
            </th>
            {matrix.detectors.map((detector) => (
              <th scope="col" key={detector} title={detector}>
                <span>{shortDetector(detector)}</span>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {matrix.outputs.map((output, row) => (
            <tr key={output.detector}>
              <th scope="row" title={`Stored as the parameter ${output.name}`}>
                <div className="comp-matrix-row">
                  <span className="comp-swatch" style={{ background: tintColor(tints[row] ?? -1) }} />
                  <span className="comp-matrix-label clip">{output.label ?? shortDetector(output.detector)}</span>
                  <span className="comp-matrix-name clip">{output.name}</span>
                </div>
              </th>
              {matrix.detectors.map((detector, column) => {
                const value = matrix.values[row * columns + column] ?? 0;
                const shade = Math.round(Math.min(1, Math.max(0, value)) * 46);
                return (
                  <td
                    key={detector}
                    className={value === 0 ? "tabular zero" : "tabular"}
                    style={{ background: `color-mix(in srgb, var(--accent) ${shade}%, transparent)` }}
                    title={`${output.label ?? output.detector} in ${detector}: ${percent(value)}%`}
                  >
                    {percent(value)}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
