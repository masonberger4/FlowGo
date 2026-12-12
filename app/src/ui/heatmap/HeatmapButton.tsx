import { legendplexStore } from "../../state/legendplex";
import { qfacsStore } from "../../state/qfacs";
import { useEffect } from "react";
import { compStore } from "../../state/comp";
import { heatmapStore, useHeatmapState } from "../../state/heatmap";
import { layoutStore } from "../../state/layouts";
import { useAppState, useStore } from "../../state/store";
import "../../styles/heatmap.css";

/** A plate: a grid of wells. */
const PlateIcon = () => (
  <svg className="icon" width={16} height={16} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <circle cx="5" cy="6" r="1" fill="currentColor" stroke="none" />
    <circle cx="8" cy="6" r="1" />
    <circle cx="11" cy="6" r="1" fill="currentColor" stroke="none" />
    <circle cx="5" cy="10" r="1" />
    <circle cx="8" cy="10" r="1" fill="currentColor" stroke="none" />
    <circle cx="11" cy="10" r="1" />
  </svg>
);

/** The top bar's way into the plate heat map, and back out of it. */
export function HeatmapButton() {
  const store = useStore();
  const heat = heatmapStore(store);
  const { open } = useHeatmapState(heat);
  const { workspace } = useAppState();

  // Another workspace has other plates: the screen starts over.
  useEffect(() => {
    heat.reset();
  }, [heat, workspace.path]);

  if (!workspace.open) return null;
  return (
    <button
      type="button"
      className={open ? "button heat-button on" : "button heat-button"}
      aria-pressed={open}
      title={open ? "Back to the samples" : "Colour each well of a plate by a statistic"}
      onClick={() => {
        if (open) {
          heat.hide();
        } else {
          // One screen at a time.
          legendplexStore(store).hide();
          compStore(store).hide();
          layoutStore(store).hide();
          qfacsStore(store).hide();
          heat.show();
        }
      }}
    >
      <PlateIcon />
      <span>Heat map</span>
    </button>
  );
}
