import { useEffect } from "react";
import { compStore, useCompState } from "../../state/comp";
import { useAppState, useStore } from "../../state/store";
import { ControlsPanel } from "./ControlsPanel";
import { BackIcon } from "./icons";
import { LostGates } from "./LostGates";
import { ResultPanel } from "./ResultPanel";
import { useEscape } from "../keys";
import "../../styles/comp.css";

/**
 * The compensation screen. The person picks the control samples and says what each is for; the engine
 * builds the matrix; applying it is one step of undo.
 */
export function CompScreen() {
  const comp = compStore(useStore());
  const state = useCompState(comp);
  const { workspace } = useAppState();

  useEscape(true, comp.hide);

  // An undo, a redo or samples added or removed anywhere: follow the workspace.
  useEffect(() => {
    comp.workspaceChanged();
  }, [comp, workspace.revision]);

  return (
    <main className="comp-screen">
      <header className="comp-head">
        <button type="button" className="button quiet" title="Back to the samples (Esc)" onClick={comp.hide}>
          <BackIcon />
          <span>Samples</span>
        </button>
        <h1>Compensation and unmixing</h1>
        <p>Pick your control samples and say what each one is. FlowGo builds the matrix from them.</p>
      </header>
      <div className="comp-body">
        <ControlsPanel comp={comp} state={state} />
        <ResultPanel comp={comp} state={state} />
      </div>
      <LostGates comp={comp} asking={state.asking} />
    </main>
  );
}
