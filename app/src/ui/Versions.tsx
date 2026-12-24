import { useEffect, useState } from "react";
import { errorMessage } from "../engine/types";
import { useAppState, useStore } from "../state/store";
import { useVersionsState, versionsStore } from "../state/versions";
import { CloseIcon } from "./icons";
import { useEscape } from "./keys";

const when = (ms: number) => new Date(ms).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

/**
 * The workspace's named versions: save one, go back to one, delete one.
 * Going back is a step of undo, and the engine keeps what the workspace was
 * as a version of its own, so it needs no question first. Deleting does.
 */
export function Versions() {
  const store = useStore();
  const versions = versionsStore(store);
  const state = useVersionsState(versions);
  const { workspace, busy } = useAppState();
  const [name, setName] = useState("");
  const [deleting, setDeleting] = useState<number | null>(null);

  // An edit from outside, such as an assistant's, changes which one is current.
  useEffect(() => {
    if (state.open) versions.load().catch((error: unknown) => store.toast("error", errorMessage(error)));
  }, [store, versions, state.open, workspace.path, workspace.revision]);

  useEffect(() => {
    if (!state.open) {
      setName("");
      setDeleting(null);
    }
  }, [state.open]);

  useEscape(state.open, versions.hide);

  if (!state.open) return null;

  const working = busy !== null;
  const ready = name.trim() !== "" && !working;

  return (
    <div className="fj-veil">
      <div className="fj-sheet versions-sheet" role="dialog" aria-modal="true" aria-label="Versions">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Versions</span>
            <h2>{workspace.name}</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={versions.hide}>
            <CloseIcon />
          </button>
        </header>
        <div className="versions-body">
          <form
            className="versions-form"
            onSubmit={(event) => {
              event.preventDefault();
              if (ready) void versions.save(name).then((saved) => saved && setName(""));
            }}
          >
            <input
              aria-label="Version name"
              placeholder="Name this version, such as Before regating"
              maxLength={200}
              autoFocus
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
            <button type="submit" className="button primary" disabled={!ready}>
              Save version
            </button>
          </form>
          <p className="derived-hint">
            Every edit is saved as you make it. A version is a point you can go back to later. Going back keeps your current work as a
            version too.
          </p>
          <div className="versions-list">
            {state.rows.length === 0 ? (
              <p className="derived-none">{state.loaded ? "No versions yet." : "Loading…"}</p>
            ) : (
              <table className="fj-table">
                <thead>
                  <tr>
                    <th>Version</th>
                    <th>Saved</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {state.rows.map((row) => (
                    <tr key={row.id}>
                      <td className="versions-name">
                        {row.name}
                        {row.automatic && <span className="versions-note"> (kept by FlowGo)</span>}
                      </td>
                      <td className="versions-when">{when(row.at_unix_ms)}</td>
                      <td className="derived-actions">
                        {deleting === row.id ? (
                          <>
                            <span className="versions-note">Delete for good? </span>
                            <button
                              type="button"
                              className="button"
                              disabled={working}
                              onClick={() => {
                                setDeleting(null);
                                void versions.remove(row.id);
                              }}
                            >
                              Delete
                            </button>
                            <button type="button" className="button quiet" onClick={() => setDeleting(null)}>
                              Keep
                            </button>
                          </>
                        ) : (
                          <>
                            {row.current ? (
                              <span className="versions-note">Open now </span>
                            ) : (
                              <button
                                type="button"
                                className="button"
                                disabled={working}
                                aria-label={`Go back to ${row.name}`}
                                onClick={() => void versions.goBack(row)}
                              >
                                Go back
                              </button>
                            )}
                            <button
                              type="button"
                              className="button quiet"
                              disabled={working}
                              aria-label={`Delete ${row.name}`}
                              onClick={() => setDeleting(row.id)}
                            >
                              Delete…
                            </button>
                          </>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
