import { useEffect, useState } from "react";
import { errorMessage } from "../../engine/types";
import { derivedStore, useDerivedState, type DerivedEdit, type DerivedRow } from "../../state/derived";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";

const BLANK: DerivedEdit = { id: null, name: "", formula: "", min: 0, max: 262144 };

const edited = (row: DerivedRow): DerivedEdit => ({ id: row.id, name: row.name, formula: row.formula, min: row.min, max: row.max });

const FUNCTIONS =
  "+ - * / % ^ and parentheses, abs ceil floor neg round max min pow exp ln log sqrt sin cos tan asin acos atan sinh cosh tanh, pi";

/**
 * The derived parameters of the workspace: parameters computed by a formula
 * from a sample's others, such as [FSC-A] / [SSC-A]. Every sample that has
 * the parameters a formula names gets the new one.
 */
export function DerivedParameters() {
  const store = useStore();
  const derived = derivedStore(store);
  const state = useDerivedState(derived);
  const { workspace, busy } = useAppState();
  const [edit, setEdit] = useState<DerivedEdit>(BLANK);
  const [problem, setProblem] = useState<string | null>(null);
  const [readsAs, setReadsAs] = useState<string | null>(null);

  // An undo or a redo can change the list while the dialog is open.
  useEffect(() => {
    if (state.open) void derived.load();
  }, [derived, state.open, workspace.revision]);

  useEffect(() => {
    if (!state.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") derived.hide();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [derived, state.open]);

  // The formula is read as it is typed, against the sample in focus.
  useEffect(() => {
    if (!state.open || edit.formula.trim() === "") {
      setProblem(null);
      setReadsAs(null);
      return;
    }
    let current = true;
    const timer = window.setTimeout(() => {
      derived.check(edit.formula).then(
        (check) => current && (setProblem(null), setReadsAs(check.reads_as)),
        (error: unknown) => current && (setProblem(errorMessage(error)), setReadsAs(null)),
      );
    }, 250);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [derived, edit.formula, state.open]);

  if (!state.open) return null;

  const save = async () => {
    if (await derived.save(edit)) setEdit(BLANK);
  };
  const ready = edit.name.trim() !== "" && edit.formula.trim() !== "" && busy === null;

  return (
    <div className="fj-veil">
      <div className="fj-sheet derived-sheet" role="dialog" aria-modal="true" aria-label="Derived parameters">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Workspace</span>
            <h2>Derived parameters</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={derived.hide}>
            <CloseIcon />
          </button>
        </header>
        <div className="derived-body">
          <div className="derived-list">
            {state.rows.length === 0 ? (
              <p className="derived-none">{state.loading ? "Loading…" : "No derived parameters yet."}</p>
            ) : (
              <table className="fj-table">
                <thead>
                  <tr>
                    <th>Name</th>
                    <th>Formula</th>
                    <th className="fj-num">Samples</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {state.rows.map((row) => (
                    <tr key={row.id} className={edit.id === row.id ? "picked" : undefined}>
                      <td>{row.name}</td>
                      <td className="derived-formula">{row.formula}</td>
                      <td className="fj-num">{row.samples.toLocaleString("en-US")}</td>
                      <td className="derived-actions">
                        <button type="button" className="button quiet" onClick={() => setEdit(edited(row))}>
                          Edit
                        </button>
                        <button
                          type="button"
                          className="button quiet"
                          disabled={busy !== null}
                          aria-label={`Remove ${row.name}`}
                          onClick={() => {
                            if (edit.id === row.id) setEdit(BLANK);
                            void derived.remove(row.id);
                          }}
                        >
                          Remove
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
          <form
            className="derived-form"
            onSubmit={(event) => {
              event.preventDefault();
              if (ready) void save();
            }}
          >
            <h3>{edit.id === null ? "New derived parameter" : `Change ${edit.name || "derived parameter"}`}</h3>
            <label>
              Name
              <input
                aria-label="Name"
                value={edit.name}
                placeholder="FSC/SSC ratio"
                onChange={(event) => setEdit({ ...edit, name: event.target.value })}
              />
            </label>
            <label>
              Formula
              <textarea
                aria-label="Formula"
                rows={3}
                value={edit.formula}
                placeholder="[FSC-A] / [SSC-A]"
                spellCheck={false}
                onChange={(event) => setEdit({ ...edit, formula: event.target.value })}
              />
            </label>
            <p className="derived-hint">
              Put parameter names in square brackets. You can use {FUNCTIONS}.
            </p>
            {problem !== null ? (
              <p className="derived-problem" role="alert">
                {problem}
              </p>
            ) : (
              readsAs !== null && <p className="derived-reads">Reads as {readsAs}</p>
            )}
            <div className="derived-range">
              <label>
                Axis from
                <input
                  aria-label="Axis from"
                  type="number"
                  value={edit.min}
                  onChange={(event) => setEdit({ ...edit, min: Number(event.target.value) })}
                />
              </label>
              <label>
                to
                <input
                  aria-label="Axis to"
                  type="number"
                  value={edit.max}
                  onChange={(event) => setEdit({ ...edit, max: Number(event.target.value) })}
                />
              </label>
            </div>
            <div className="derived-buttons">
              {edit.id !== null && (
                <button type="button" className="button quiet" onClick={() => setEdit(BLANK)}>
                  Cancel
                </button>
              )}
              <button type="submit" className="button primary" disabled={!ready}>
                {edit.id === null ? "Create" : "Save"}
              </button>
            </div>
          </form>
        </div>
      </div>
    </div>
  );
}
