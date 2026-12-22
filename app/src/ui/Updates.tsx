import { useEffect, useRef } from "react";
import { useAppState, useStore } from "../state/store";
import { updatesStore, useUpdatesState } from "../state/updates";
import { useEscape } from "./keys";
import { formatBytes } from "./StatusBar";

/** The version in the status bar, or the offer of a newer one. */
export function VersionButton() {
  const store = useStore();
  const { info } = useAppState();
  const updates = updatesStore(store);
  const { step, update } = useUpdatesState(updates);

  useEffect(() => updates.start(), [updates]);

  if (info === null) return null;
  if (update === null) {
    return (
      <button type="button" className="status-item status-version" title="Check for updates" onClick={updates.show}>
        v{info.version}
      </button>
    );
  }
  return (
    <button
      type="button"
      className="status-item status-behind"
      title={`You have FlowGo ${info.version}. Version ${update.version} is available.`}
      onClick={updates.show}
    >
      <span aria-hidden="true">●</span>
      <span>
        {step === "downloading"
          ? `Downloading FlowGo ${update.version}`
          : step === "downloaded"
            ? `FlowGo ${update.version} is ready to install`
            : `Update to FlowGo ${update.version}`}
      </span>
    </button>
  );
}

/** Checks for, downloads and installs a newer FlowGo. */
export function Updates() {
  const store = useStore();
  const { info, busy } = useAppState();
  const updates = updatesStore(store);
  const { open, step, update, received, error } = useUpdatesState(updates);
  const dialog = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open) dialog.current?.focus();
  }, [open]);

  useEscape(open, updates.hide);

  if (!open) return null;

  const have = info?.version ?? "";
  const title =
    update !== null
      ? `FlowGo ${update.version} is available`
      : step === "checking"
        ? "Checking for updates…"
        : step === "current"
          ? "FlowGo is up to date"
          : "Could not check for updates";
  const text =
    update === null
      ? `You have version ${have}.`
      : step === "downloaded"
        ? "The download is ready. Installing closes FlowGo and starts the new version. Your workspaces stay as they are."
        : `You have version ${have}. The download is ${formatBytes(update.size)}.`;

  return (
    <div className="close-veil">
      <div ref={dialog} className="close-dialog" role="dialog" aria-modal="true" aria-labelledby="update-title" tabIndex={-1}>
        <h2 id="update-title">{title}</h2>
        <p>{text}</p>
        {step === "downloading" && update !== null && (
          <progress className="update-progress" aria-label="Download" max={update.size} value={received} />
        )}
        {error !== null && (
          <p className="update-error" role="alert">
            {error}
          </p>
        )}
        <div className="close-dialog-foot">
          <span />
          <button type="button" className="button" onClick={updates.hide}>
            {update === null ? "Close" : step === "downloading" ? "Hide" : "Later"}
          </button>
          {step === "idle" && (
            <button type="button" className="button primary" onClick={updates.retry}>
              Try again
            </button>
          )}
          {step === "found" && (
            <button type="button" className="button primary" onClick={() => void updates.download()}>
              Download
            </button>
          )}
          {step === "downloaded" && (
            <button type="button" className="button primary" disabled={busy !== null} onClick={() => void updates.install()}>
              Install and restart
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
