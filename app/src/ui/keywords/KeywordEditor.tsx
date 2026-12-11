import { useEffect, useMemo, useState } from "react";
import { keywordsStore, useKeywordsState, type KeywordEntry } from "../../state/keywords";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";

interface Draft {
  name: string;
  value: string;
}

const BLANK: Draft = { name: "", value: "" };

/**
 * The keywords of the sample in focus, from its FCS file, with the ones the
 * workspace set. As in FlowJo, an edit changes the workspace only: the FCS
 * file is never written. Keywords that say how the data is stored are
 * locked.
 */
export function KeywordEditor() {
  const store = useStore();
  const keywords = keywordsStore(store);
  const state = useKeywordsState(keywords);
  const { workspace, busy, focus, selected, samples } = useAppState();
  const [filter, setFilter] = useState("");
  const [draft, setDraft] = useState<Draft>(BLANK);
  const [toSelected, setToSelected] = useState(false);

  // An undo, a redo or a new sample in focus changes the list.
  useEffect(() => {
    if (state.open) void keywords.load();
  }, [keywords, state.open, workspace.revision, focus]);

  useEffect(() => {
    if (!state.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") keywords.hide();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [keywords, state.open]);

  const shown = useMemo(() => {
    const text = filter.trim().toLowerCase();
    if (text === "") return state.rows;
    return state.rows.filter(
      (row) => row.name.toLowerCase().includes(text) || row.value.toLowerCase().includes(text),
    );
  }, [filter, state.rows]);

  if (!state.open) return null;

  const sampleName = samples.find((sample) => sample.id === state.sample)?.name ?? "No sample in focus";
  const targets = toSelected && selected.size > 0 ? [...selected] : state.sample === null ? [] : [state.sample];
  const ready = draft.name.trim() !== "" && draft.value.trim() !== "" && targets.length > 0 && busy === null;
  const pick = (row: KeywordEntry) => {
    if (!row.locked && !row.clipped) setDraft({ name: row.name, value: row.value });
  };

  return (
    <div className="fj-veil">
      <div className="fj-sheet keywords-sheet" role="dialog" aria-modal="true" aria-label="Keywords">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Keywords</span>
            <h2>{sampleName}</h2>
          </div>
          <div className="fj-space" />
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={keywords.hide}>
            <CloseIcon />
          </button>
        </header>
        <div className="derived-body">
          <div className="keywords-list">
            <input
              className="keywords-filter"
              aria-label="Filter keywords"
              placeholder="Filter by name or value"
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
            />
            {!state.fileRead && (
              <p className="derived-hint">The FCS file could not be read, so only the keywords the workspace keeps are listed.</p>
            )}
            {shown.length === 0 ? (
              <p className="derived-none">{state.loading ? "Loading…" : "No keywords."}</p>
            ) : (
              <table className="fj-table">
                <thead>
                  <tr>
                    <th>Keyword</th>
                    <th>Value</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {shown.map((row) => (
                    <tr
                      key={row.name}
                      className={row.name === draft.name ? "picked" : row.locked ? "keywords-locked" : undefined}
                      onClick={() => pick(row)}
                      title={row.locked ? "Says how the data is stored, so it cannot be edited" : undefined}
                    >
                      <td className="keywords-name">{row.name}</td>
                      <td className="keywords-value">
                        {row.value}
                        {row.clipped && "…"}
                        {row.edited && (
                          <span className="keywords-was">
                            {row.file_value === null ? " (added)" : ` (file: ${row.file_value})`}
                          </span>
                        )}
                      </td>
                      <td className="derived-actions">
                        {row.edited && state.sample !== null && (
                          <button
                            type="button"
                            className="button quiet"
                            disabled={busy !== null}
                            aria-label={`Revert ${row.name}`}
                            onClick={(event) => {
                              event.stopPropagation();
                              void keywords.revert([state.sample ?? 0], row.name);
                            }}
                          >
                            Revert
                          </button>
                        )}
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
              if (ready) void keywords.setKeyword(targets, draft.name, draft.value).then((saved) => saved && setDraft(BLANK));
            }}
          >
            <h3>Set a keyword</h3>
            <label>
              Keyword
              <input
                aria-label="Keyword"
                value={draft.name}
                placeholder="TREATMENT"
                onChange={(event) => setDraft({ ...draft, name: event.target.value })}
              />
            </label>
            <label>
              Value
              <input
                aria-label="Value"
                value={draft.value}
                onChange={(event) => setDraft({ ...draft, value: event.target.value })}
              />
            </label>
            <label className="keywords-scope">
              <input
                type="checkbox"
                aria-label="Set on every selected sample"
                checked={toSelected}
                disabled={selected.size < 2}
                onChange={(event) => setToSelected(event.target.checked)}
              />
              Set on all {selected.size.toLocaleString("en-US")} selected samples
            </label>
            <p className="derived-hint">
              The workspace keeps the value; the FCS file is not changed. Groups, the sample list and Save for FlowJo use it.
            </p>
            <div className="derived-buttons">
              <button type="submit" className="button primary" disabled={!ready}>
                Set
              </button>
            </div>
          </form>
        </div>
      </div>
    </div>
  );
}
