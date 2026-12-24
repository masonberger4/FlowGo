import { useCallback, useEffect, useState } from "react";
import { compStore, useCompState } from "../state/comp";
import { legendplexStore, useLegendplexState } from "../state/legendplex";
import { qfacsStore, useQfacsState } from "../state/qfacs";
import { heatmapStore, useHeatmapState } from "../state/heatmap";
import { layoutStore, useLayoutState } from "../state/layouts";
import { useAppState, useStore } from "../state/store";
import { CellCycle } from "./cellcycle/CellCycle";
import { Kinetics } from "./platforms/Kinetics";
import { Proliferation } from "./platforms/Proliferation";
import { Embed } from "./embed/Embed";
import { AssistantPanel } from "./assistant/Assistant";
import { CellImages } from "./cells/CellImages";
import { CompScreen } from "./comp/CompScreen";
import { LegendplexScreen } from "./legendplex/LegendplexScreen";
import { QfacsScreen } from "./qfacs/QfacsScreen";
import { DerivedParameters } from "./derived/DerivedParameters";
import { PlateMap } from "./keywords/PlateMap";
import { KeywordEditor } from "./keywords/KeywordEditor";
import { Versions } from "./Versions";
import { MathSheet } from "./math/MathSheet";
import { TableEditor } from "./tables/TableEditor";
import { FlowJoImport } from "./flowjo/FlowJoImport";
import { GateTreePanel } from "./GateTreePanel";
import { HeatmapScreen } from "./heatmap/HeatmapScreen";
import { LayoutsScreen } from "./layouts/LayoutsScreen";
import { PanelEdge } from "./PanelEdge";
import { PlotPanel } from "./PlotPanel";
import { SampleList } from "./SampleList";
import { SaveOnClose } from "./SaveOnClose";
import { plainKey } from "./keys";
import { Shortcuts } from "./Shortcuts";
import { StatsPanel } from "./StatsPanel";
import { StatusBar } from "./StatusBar";
import { Toasts } from "./Toasts";
import { TopBar } from "./TopBar";
import { Updates } from "./Updates";
import { Welcome } from "./Welcome";

export function App() {
  const store = useStore();
  const { ready, workspace, dropping } = useAppState();
  const comp = useCompState(compStore(store));
  const qfacs = useQfacsState(qfacsStore(store));
  const legendplex = useLegendplexState(legendplexStore(store));
  const layouts = useLayoutState(layoutStore(store));
  const heat = useHeatmapState(heatmapStore(store));

  const [shortcuts, setShortcuts] = useState(false);
  const closeShortcuts = useCallback(() => setShortcuts(false), []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (plainKey(event) === "?" && store.get().workspace.open) {
        event.preventDefault();
        setShortcuts(true);
        return;
      }
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      // Typing in a field keeps the field's own undo.
      const target = event.target;
      const typing = target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;
      const key = event.key.toLowerCase();
      if (key === "z" && !typing) {
        event.preventDefault();
        void (event.shiftKey ? store.redo() : store.undo());
      } else if (key === "y" && !typing) {
        event.preventDefault();
        void store.redo();
      } else if (key === "o") {
        event.preventDefault();
        void store.openWorkspace();
      } else if (key === "n") {
        event.preventDefault();
        void store.newWorkspace();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [store]);

  if (!ready) return <div className="app starting" />;

  return (
    <div className="app">
      <TopBar />
      {workspace.open && heat.open ? (
        <HeatmapScreen />
      ) : workspace.open && layouts.open ? (
        <LayoutsScreen />
      ) : workspace.open && comp.open ? (
        <CompScreen />
      ) : workspace.open && qfacs.open ? (
        <QfacsScreen />
      ) : workspace.open && legendplex.open ? (
        <LegendplexScreen />
      ) : workspace.open ? (
        <main className="workbench">
          <SampleList />
          <PlotPanel />
          <aside className="inspector">
            <GateTreePanel />
            <StatsPanel />
          </aside>
          <PanelEdge side="samples" label="Width of the sample list" />
          <PanelEdge side="inspector" label="Width of the gating tree" />
        </main>
      ) : (
        <Welcome />
      )}
      <StatusBar />
      <FlowJoImport />
      {workspace.open && <CellImages />}
      {workspace.open && <CellCycle />}
      {workspace.open && <Proliferation />}
      {workspace.open && <Kinetics />}
      {workspace.open && <Embed />}
      {workspace.open && <DerivedParameters />}
      {workspace.open && <KeywordEditor />}
      {workspace.open && <PlateMap />}
      {workspace.open && <Versions />}
      {workspace.open && <TableEditor />}
      {workspace.open && <MathSheet />}
      {workspace.open && shortcuts && <Shortcuts onClose={closeShortcuts} />}
      <AssistantPanel />
      <Toasts />
      <Updates />
      <SaveOnClose />
      {dropping && (
        <div className="drop-veil">
          <div className="drop-card">{workspace.open ? "Drop to add to this workspace" : "Drop a workspace to open it"}</div>
        </div>
      )}
    </div>
  );
}
