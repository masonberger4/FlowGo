import { useState } from "react";
import { type Toast, useAppState, useStore } from "../state/store";
import { CloseIcon, WarningIcon } from "./icons";

function ToastCard({ toast }: { toast: Toast }) {
  const store = useStore();
  const [open, setOpen] = useState(false);
  return (
    <div className={`toast ${toast.tone}`} role={toast.tone === "error" ? "alert" : "status"}>
      <div className="toast-row">
        {toast.tone === "error" && <WarningIcon />}
        <span className="toast-text">{toast.text}</span>
        {toast.detail.length > 0 && (
          <button type="button" className="link" onClick={() => setOpen(!open)}>
            {open ? "Hide" : "Details"}
          </button>
        )}
        <button type="button" className="icon-button" aria-label="Dismiss" onClick={() => store.dismiss(toast.id)}>
          <CloseIcon />
        </button>
      </div>
      {open && (
        <ul className="toast-detail">
          {toast.detail.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function Toasts() {
  const { toasts } = useAppState();
  return (
    <div className="toasts">
      {toasts.map((toast) => (
        <ToastCard key={toast.id} toast={toast} />
      ))}
    </div>
  );
}
