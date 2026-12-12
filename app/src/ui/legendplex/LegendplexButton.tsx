import { useEffect } from "react";
import { compStore } from "../../state/comp";
import { heatmapStore } from "../../state/heatmap";
import { layoutStore } from "../../state/layouts";
import { legendplexStore, useLegendplexState } from "../../state/legendplex";
import { qfacsStore } from "../../state/qfacs";
import { useAppState, useStore } from "../../state/store";
import "../../styles/legendplex.css";

/** Two bead sets: small beads and large beads. */
const PlexIcon = () => (
  <svg
    className="icon"
    width={16}
    height={16}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    aria-hidden="true"
  >
    <circle cx="3.5" cy="4" r="1.5" />
    <circle cx="3.5" cy="9" r="1.5" />
    <circle cx="10.5" cy="5" r="2.6" />
    <circle cx="10.5" cy="11.5" r="2.6" />
  </svg>
);

/** The top bar's way into the LEGENDplex screen, and back out of it. */
export function LegendplexButton() {
  const store = useStore();
  const lp = legendplexStore(store);
  const { open } = useLegendplexState(lp);
  const { workspace } = useAppState();

  // Another workspace has another setup: the screen starts over.
  useEffect(() => {
    lp.reset();
  }, [lp, workspace.path]);

  if (!workspace.open) return null;
  return (
    <button
      type="button"
      className={open ? "button legendplex-button on" : "button legendplex-button"}
      aria-pressed={open}
      aria-label="LEGENDplex"
      title={open ? "Back to the samples" : "Analyte concentrations from a LEGENDplex bead assay"}
      onClick={() => {
        if (open) {
          lp.hide();
        } else {
          // One screen at a time.
          compStore(store).hide();
          layoutStore(store).hide();
          heatmapStore(store).hide();
          qfacsStore(store).hide();
          lp.show();
        }
      }}
    >
      <PlexIcon />
      <span className="topbar-label">LEGENDplex</span>
    </button>
  );
}
