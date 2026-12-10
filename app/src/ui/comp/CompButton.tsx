import { useEffect } from "react";
import { compStore, useCompState } from "../../state/comp";
import { useAppState, useStore } from "../../state/store";
import { MatrixIcon } from "./icons";
import "../../styles/comp.css";

/** The top bar's way into the compensation screen, and back out of it. */
export function CompButton() {
  const comp = compStore(useStore());
  const { open } = useCompState(comp);
  const { workspace, selected } = useAppState();

  // Another workspace has other samples: the screen starts over.
  useEffect(() => {
    comp.reset();
  }, [comp, workspace.path]);

  if (!workspace.open) return null;
  return (
    <button
      type="button"
      className={open ? "button comp-button on" : "button comp-button"}
      aria-pressed={open}
      title={
        open
          ? "Back to the samples"
          : selected.size >= 2
            ? "Build a compensation or unmixing matrix, starting with the selected samples as controls"
            : "Build a compensation or unmixing matrix from control samples"
      }
      onClick={() => (open ? comp.hide() : comp.show())}
    >
      <MatrixIcon />
      <span>Compensation</span>
    </button>
  );
}
