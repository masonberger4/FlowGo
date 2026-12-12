import { legendplexStore } from "../../state/legendplex";
import { useEffect } from "react";
import { compStore } from "../../state/comp";
import { heatmapStore } from "../../state/heatmap";
import { layoutStore } from "../../state/layouts";
import { qfacsStore, useQfacsState } from "../../state/qfacs";
import { useAppState, useStore } from "../../state/store";
import { BeadsIcon } from "./charts";
import "../../styles/qfacs.css";

/** The top bar's way into the qFACS screen, and back out of it. */
export function QfacsButton() {
  const store = useStore();
  const qfacs = qfacsStore(store);
  const { open } = useQfacsState(qfacs);
  const { workspace } = useAppState();

  // Another workspace has another setup: the screen starts over.
  useEffect(() => {
    qfacs.reset();
  }, [qfacs, workspace.path]);

  if (!workspace.open) return null;
  return (
    <button
      type="button"
      className={open ? "button qfacs-button on" : "button qfacs-button"}
      aria-pressed={open}
      aria-label="qFACS"
      title={
        open
          ? "Back to the samples"
          : "Antigens per cell from Quantibrite PE beads (qFACS)"
      }
      onClick={() => {
        if (open) {
          qfacs.hide();
        } else {
          // One screen at a time.
          legendplexStore(store).hide();
          compStore(store).hide();
          layoutStore(store).hide();
          heatmapStore(store).hide();
          qfacs.show();
        }
      }}
    >
      <BeadsIcon />
      <span className="topbar-label">qFACS</span>
    </button>
  );
}
