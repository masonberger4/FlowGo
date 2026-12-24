import { useEffect, useRef } from "react";
import type { Asking, CompStore } from "../../state/comp";
import { useEscape } from "../keys";

const count = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** How many gates the box lists before it only counts them. */
const LISTED = 8;

/** The box shown before a change of matrix that takes away parameters the samples' gates are on. */
export function LostGates({ comp, asking }: { comp: CompStore; asking: Asking | null }) {
  const cancel = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (asking !== null) cancel.current?.focus();
  }, [asking]);

  useEscape(asking !== null, comp.leave);

  if (asking === null) return null;
  const { gates, inside, samples } = asking.lost;
  return (
    <div className="close-veil">
      <div className="close-dialog" role="alertdialog" aria-modal="true" aria-labelledby="lost-title" aria-describedby="lost-text">
        <h2 id="lost-title">
          {gates.length === 1 ? "A gate" : count(gates.length, "gate", "gates")} would show no events
        </h2>
        <div id="lost-text">
          <p>
            Gates of {count(samples, "sample", "samples")} are on parameters these samples would no longer have:
          </p>
          <ul className="comp-lost">
            {gates.slice(0, LISTED).map((lost) => (
              <li key={lost.gate}>
                <strong>{lost.gate}</strong> on {lost.parameters.join(" and ")}, {count(lost.samples, "sample", "samples")}
              </li>
            ))}
            {gates.length > LISTED && <li>and {count(gates.length - LISTED, "more gate", "more gates")}</li>}
          </ul>
          <p>
            {inside.length > 0 &&
              `${count(inside.length, "population that depends", "populations that depend")} on ${gates.length === 1 ? "it" : "them"} would be empty too. `}
            The gates stay stored, and work again once the parameters are back. Undo takes this step back.
          </p>
        </div>
        <div className="close-dialog-foot">
          <span />
          <button ref={cancel} type="button" className="button" onClick={comp.leave}>
            Cancel
          </button>
          <button type="button" className="button danger" onClick={() => void comp.goOn()}>
            {asking.action} anyway
          </button>
        </div>
      </div>
    </div>
  );
}
