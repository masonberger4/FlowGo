import { legendplexStore } from "../../state/legendplex";
import { qfacsStore } from "../../state/qfacs";
import { heatmapStore } from "../../state/heatmap";
import { useEffect } from "react";
import { compStore, useCompState } from "../../state/comp";
import { layoutStore } from "../../state/layouts";
import { useAppState, useStore } from "../../state/store";
import { MatrixIcon } from "./icons";
import "../../styles/comp.css";

/** The top bar's way into the compensation screen, and back out of it. */
export function CompButton() {
  const store = useStore();
  const comp = compStore(store);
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
      onClick={() => {
        if (open) {
          comp.hide();
        } else {
          // One screen at a time.
          legendplexStore(store).hide();
          layoutStore(store).hide();
          heatmapStore(store).hide();
          qfacsStore(store).hide();
          comp.show();
        }
      }}
    >
      <MatrixIcon />
      <span>Compensation</span>
    </button>
  );
}
