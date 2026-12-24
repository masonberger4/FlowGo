import { AnalyzeMenu } from "./AnalyzeMenu";
import { AssistantButton } from "./assistant/Assistant";
import { useFlowJo } from "../state/flowjo";
import { derivedStore } from "../state/derived";
import { keywordsStore } from "../state/keywords";
import { plateMapStore } from "../state/platemap";
import { exportGatingMl, importGatingMl } from "../state/gatingml";
import { newFromTemplate, saveTemplate } from "../state/templates";
import { useAppState, useStore } from "../state/store";
import { updatesStore } from "../state/updates";
import { versionsStore } from "../state/versions";
import { FileIcon, FolderIcon, Mark, PlusIcon, RedoIcon, UndoIcon } from "./icons";
import { LayoutsButton } from "./layouts/LayoutsButton";
import { Menu } from "./Menu";

export function TopBar() {
  const store = useStore();
  const flowjo = useFlowJo();
  const { workspace, busy, focus, selected } = useAppState();
  const working = busy !== null;

  return (
    <header className="topbar">
      <div className="brand">
        <Mark size={22} />
        <span className="brand-name">FlowGo</span>
      </div>
      <Menu
        label={workspace.name ?? "No workspace"}
        items={[
          {
            heading: "Workspace",
            items: [
              { label: "New…", hint: "Ctrl+N", run: () => void store.newWorkspace() },
              { label: "Open…", hint: "Ctrl+O", run: () => void store.openWorkspace() },
              { label: "Save a copy…", disabled: !workspace.open || working, run: () => void store.saveCopy() },
              { label: "Versions…", disabled: !workspace.open || working, run: () => versionsStore(store).show() },
              { label: "Close", disabled: !workspace.open, run: () => void store.closeWorkspace() },
            ],
          },
          {
            heading: "FlowJo",
            items: [
              { label: "Open FlowJo workspace…", run: () => void flowjo.open() },
              { label: "Save for FlowJo…", disabled: !workspace.open || working, run: () => void flowjo.save() },
            ],
          },
          {
            heading: "Sample data",
            items: [
              {
                label: "Derived parameters…",
                disabled: !workspace.open || working,
                run: () => derivedStore(store).show(),
              },
              {
                label: "Keywords…",
                disabled: !workspace.open || working || focus === null,
                run: () => keywordsStore(store).show(),
              },
              {
                label: "Plate map…",
                disabled: !workspace.open || working || workspace.samples === 0,
                run: () => plateMapStore(store).show(),
              },
            ],
          },
          {
            heading: "Templates",
            items: [
              { label: "New workspace from template…", disabled: working, run: () => void newFromTemplate(store) },
              { label: "Save as template…", disabled: !workspace.open || working, run: () => void saveTemplate(store) },
            ],
          },
          {
            heading: "Gating-ML",
            items: [
              {
                label: "Import gates…",
                disabled: !workspace.open || working || (focus === null && selected.size === 0),
                run: () => void importGatingMl(store),
              },
              {
                label: "Export gates…",
                disabled: !workspace.open || working || focus === null,
                run: () => void exportGatingMl(store),
              },
            ],
          },
          {
            heading: "FlowGo",
            items: [{ label: "Check for updates…", run: () => updatesStore(store).show() }],
          },
        ]}
      />
      <div className="history" role="group" aria-label="History">
        <button
          type="button"
          className="button quiet"
          disabled={workspace.undo === null || working}
          title={workspace.undo === null ? "Nothing to undo" : `Undo: ${workspace.undo} (Ctrl+Z)`}
          onClick={() => void store.undo()}
        >
          <UndoIcon />
          <span>Undo</span>
        </button>
        <button
          type="button"
          className="button quiet"
          disabled={workspace.redo === null || working}
          title={workspace.redo === null ? "Nothing to redo" : `Redo: ${workspace.redo} (Ctrl+Y)`}
          onClick={() => void store.redo()}
        >
          <RedoIcon />
          <span>Redo</span>
        </button>
      </div>
      <div className="topbar-space" />
      <AssistantButton />
      <AnalyzeMenu />
      <LayoutsButton />
      {workspace.open && (
        <Menu
          primary
          align="right"
          label="Add samples"
          icon={<PlusIcon />}
          items={[
            { label: "FCS files…", icon: <FileIcon />, run: () => void store.addFiles() },
            { label: "A folder of FCS files…", icon: <FolderIcon />, run: () => void store.addFolder() },
          ]}
        />
      )}
    </header>
  );
}
