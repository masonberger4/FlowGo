import { baseName, useFlowJo, useFlowJoState } from "../state/flowjo";
import { useAppState } from "../state/store";
import { savedForFlowJo, unsavedForFlowJo } from "../state/unsaved";
import { CheckIcon } from "./icons";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits).replace(/\.0+$/, "")} ${UNITS[unit]}`;
}

export function StatusBar() {
  const { workspace, memory, busy, info } = useAppState();
  const flowjo = useFlowJo();
  // Drawn again when an import ends, which is when it is first known to match its FlowJo file.
  useFlowJoState();
  // Only a workspace opened from a FlowJo file or saved as one can be behind it.
  const matched = workspace.open ? savedForFlowJo(workspace.path) : null;
  const behind = unsavedForFlowJo(workspace);
  const fraction = memory === null || memory.limit === 0 ? 0 : Math.min(1, memory.used / memory.limit);

  return (
    <footer className="statusbar">
      {busy !== null ? (
        <span className="status-item busy" role="status">
          <span className="spinner" />
          {busy}…
        </span>
      ) : workspace.open ? (
        <>
          <span className="status-item saved" title="FlowGo writes every change to the workspace file as you make it.">
            <CheckIcon />
            {matched === null ? "Every change is saved" : behind === null ? "Saved in FlowGo and for FlowJo" : "Saved in FlowGo"}
          </span>
          {behind !== null && (
            <button
              type="button"
              className="status-item status-behind"
              title={`The workspace has changed since it last matched ${baseName(behind.wsp)}. Click to save it for FlowJo.`}
              onClick={() => void flowjo.save()}
            >
              <span aria-hidden="true">●</span>
              <span>Not yet saved for FlowJo</span>
            </button>
          )}
        </>
      ) : (
        <span className="status-item">No workspace open</span>
      )}
      {workspace.open && (
        <>
          <span className="status-item">
            {workspace.samples.toLocaleString("en-US")} {workspace.samples === 1 ? "sample" : "samples"}
          </span>
          <span className="status-item">{workspace.events.toLocaleString("en-US")} events</span>
        </>
      )}
      <span className="status-space" />
      {memory !== null && (
        <span
          className="status-item memory"
          title={`The engine keeps event data inside a fixed budget. Most used so far: ${formatBytes(memory.peak)}.`}
        >
          Engine memory
          <span className="meter" role="meter" aria-valuemin={0} aria-valuemax={memory.limit} aria-valuenow={memory.used}>
            <span className="meter-fill" style={{ width: `${Math.max(fraction * 100, memory.used > 0 ? 2 : 0)}%` }} />
          </span>
          <span className="tabular">
            {formatBytes(memory.used)} of {formatBytes(memory.limit)}
          </span>
        </span>
      )}
      {info !== null && <span className="status-item version">v{info.version}</span>}
    </footer>
  );
}
