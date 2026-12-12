import { legendplexStore } from "../../state/legendplex";
import { qfacsStore } from "../../state/qfacs";
import { useEffect } from "react";
import { compStore } from "../../state/comp";
import { heatmapStore } from "../../state/heatmap";
import { layoutStore, useLayoutState } from "../../state/layouts";
import { useAppState, useStore } from "../../state/store";
import { PageIcon } from "./icons";
import "../../styles/layouts.css";

/** The top bar's way into the layouts screen, and back out of it. */
export function LayoutsButton() {
  const store = useStore();
  const layouts = layoutStore(store);
  const { open } = useLayoutState(layouts);
  const { workspace } = useAppState();

  // Another workspace has other layouts: the screen starts over.
  useEffect(() => {
    layouts.reset();
  }, [layouts, workspace.path]);

  if (!workspace.open) return null;
  return (
    <button
      type="button"
      className={open ? "button layouts-button on" : "button layouts-button"}
      aria-pressed={open}
      title={open ? "Back to the samples" : "Arrange plots on a page and export it as a picture"}
      onClick={() => {
        if (open) {
          layouts.hide();
        } else {
          compStore(store).hide();
          heatmapStore(store).hide();
          qfacsStore(store).hide();
          legendplexStore(store).hide();
          layouts.show();
        }
      }}
    >
      <PageIcon />
      <span>Layouts</span>
    </button>
  );
}
