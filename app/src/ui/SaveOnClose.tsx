import { useEffect, useRef } from "react";
import { baseName, useFlowJo } from "../state/flowjo";
import { useAppState, useStore } from "../state/store";
import { unsavedForFlowJo } from "../state/unsaved";

/**
 * The box shown when the app is closed with changes that are not saved for
 * FlowJo yet: save first, close without saving, or keep working.
 */
export function SaveOnClose() {
  const store = useStore();
  const flowjo = useFlowJo();
  const { closing, workspace, busy } = useAppState();
  const saveButton = useRef<HTMLButtonElement>(null);
  const unsaved = closing ? unsavedForFlowJo(workspace) : null;

  useEffect(() => {
    if (closing) saveButton.current?.focus();
  }, [closing]);

  useEffect(() => {
    if (!closing) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") store.finishClosing(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [closing, store]);

  if (!closing) return null;

  const save = async () => {
    // A cancelled or failed save keeps the app open, so nothing is lost.
    if (await flowjo.save()) store.finishClosing(true);
  };

  return (
    <div className="close-veil">
      <div className="close-dialog" role="alertdialog" aria-modal="true" aria-labelledby="close-title" aria-describedby="close-text">
        <h2 id="close-title">Save changes for FlowJo before closing?</h2>
        <p id="close-text">
          {workspace.name ?? "This workspace"} has changes that are not in a FlowJo file yet
          {unsaved !== null ? ` (last matched ${baseName(unsaved.wsp)})` : ""}. They stay in the FlowGo workspace either way.
        </p>
        <div className="close-dialog-foot">
          <button type="button" className="button" disabled={busy !== null} onClick={() => store.finishClosing(true)}>
            Don't save
          </button>
          <span />
          <button type="button" className="button" disabled={busy !== null} onClick={() => store.finishClosing(false)}>
            Cancel
          </button>
          <button ref={saveButton} type="button" className="button primary" disabled={busy !== null} onClick={() => void save()}>
            Save…
          </button>
        </div>
      </div>
    </div>
  );
}
