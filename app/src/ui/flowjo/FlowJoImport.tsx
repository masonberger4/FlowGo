// The screen that opens a FlowJo workspace: what the file holds, where its
// FCS files are, and after the import, FlowGo's counts beside FlowJo's.

import { useEffect, useMemo } from "react";
import type { WspPopulationRow, WspPreview, WspSampleRow } from "../../engine/types";
import { baseName, type FlowJoState, useFlowJo, useFlowJoState } from "../../state/flowjo";
import { useAppState } from "../../state/store";
import { CheckIcon, CloseIcon, FolderIcon, WarningIcon } from "../icons";

function number(value: number | null | undefined): string {
  return value === null || value === undefined ? "–" : value.toLocaleString("en-US");
}

function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

function percent(count: number | null, of: number | null): string {
  if (count === null || of === null || of === 0) return "–";
  const value = (100 * count) / of;
  return `${value >= 99.95 || value === 0 ? value.toFixed(0) : value.toFixed(1)}%`;
}

/** A small drawing of what selects a population. */
function KindGlyph({ kind }: { kind: WspPopulationRow["kind"] }) {
  if (kind === "not" || kind === "and" || kind === "or") {
    return <span className="fj-bool">{kind}</span>;
  }
  return (
    <svg className="fj-glyph" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      {kind === "polygon" && <path d="M3 6.2 8 2.6l5.4 3-1.5 7-7.4.6z" />}
      {kind === "rectangle" && <rect x="2.5" y="4" width="11" height="8" rx="1" />}
      {kind === "ellipse" && <ellipse cx="8" cy="8" rx="5.6" ry="3.8" />}
      {kind === "range" && <path d="M3 4.5v7M13 4.5v7M3 8h10" />}
      {kind === "other" && <rect x="3" y="3" width="10" height="10" rx="1" strokeDasharray="2 2" />}
    </svg>
  );
}

/** The count of the population each row is gated from; the sample's events at the top. */
function parentCounts(rows: WspPopulationRow[], events: number | null): (number | null)[] {
  const above: (number | null)[] = [];
  return rows.map((row) => {
    const parent = row.depth === 0 ? events : (above[row.depth - 1] ?? null);
    above[row.depth] = row.count;
    above.length = row.depth + 1;
    return parent;
  });
}

function SampleStatus({ sample, imported }: { sample: WspSampleRow; imported: boolean | null }) {
  if (imported === true || (imported === null && (sample.link === "found" || sample.link === "recorded"))) {
    return (
      <span className="fj-status good" title={imported ? "Imported" : "Its FCS file was found"}>
        <CheckIcon />
      </span>
    );
  }
  const why =
    imported === false
      ? "Left out"
      : sample.link === "ambiguous"
        ? "Several different FCS files fit it equally well"
        : "Its FCS file was not found";
  return (
    <span className="fj-status warn" title={why}>
      <WarningIcon />
    </span>
  );
}

function Samples({ state, preview }: { state: FlowJoState; preview: WspPreview }) {
  const flowjo = useFlowJo();
  const imported = useMemo(
    () => (state.report === null ? null : new Set(state.report.links.map((link) => link.wsp))),
    [state.report],
  );
  const lacking = (sample: WspSampleRow) =>
    imported === null ? sample.link === "missing" || sample.link === "ambiguous" : !imported.has(sample.id);
  const shown = state.filter === "all" ? preview.samples : preview.samples.filter(lacking);
  const lackingCount = preview.samples.filter(lacking).length;

  return (
    <section className="fj-samples" aria-label="Samples">
      <div className="fj-pane-head">
        <h2>Samples</h2>
        <div className="fj-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={state.filter === "all"}
            onClick={() => flowjo.setFilter("all")}
          >
            All {number(preview.samples.length)}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={state.filter === "missing"}
            disabled={lackingCount === 0}
            onClick={() => flowjo.setFilter("missing")}
          >
            {imported === null ? "Missing" : "Left out"} {number(lackingCount)}
          </button>
        </div>
      </div>
      <div className="fj-columns" aria-hidden="true">
        <span />
        <span>Name</span>
        <span>Well</span>
        <span className="fj-num">Events</span>
        <span className="fj-num">Gates</span>
      </div>
      <div className="fj-rows" role="listbox" aria-label="Samples of the FlowJo workspace">
        {shown.map((sample) => (
          <button
            key={sample.id}
            type="button"
            role="option"
            aria-selected={sample.id === state.picked}
            className={sample.id === state.picked ? "fj-row picked" : "fj-row"}
            onClick={() => flowjo.pick(sample.id)}
          >
            <SampleStatus sample={sample} imported={imported === null ? null : imported.has(sample.id)} />
            <span className="fj-name" title={sample.name}>
              {sample.name}
            </span>
            <span className="fj-well">{sample.well ?? ""}</span>
            <span className="fj-num">{number(sample.events)}</span>
            <span className="fj-num">{number(sample.populations.length)}</span>
          </button>
        ))}
      </div>
    </section>
  );
}

function Tree({ state, sample }: { state: FlowJoState; sample: WspSampleRow }) {
  const done = state.stage === "done";
  const wasImported = state.report?.links.some((link) => link.wsp === sample.id) ?? false;
  const mine = state.counts.get(sample.id);
  const parents = parentCounts(sample.populations, sample.events);
  // FlowGo's counts are in the order of the populations that were imported.
  let at = 0;
  const where =
    sample.link === "missing"
      ? `Not found. FlowJo last saw it at ${sample.recorded}`
      : sample.link === "ambiguous"
        ? "Several different FCS files fit this sample equally well."
        : (sample.file ?? "");

  return (
    <section className="fj-tree" aria-label="Gating tree">
      <div className="fj-pane-head">
        <h2 title={sample.name}>{sample.name}</h2>
        <span className="fj-events">{number(sample.events)} events</span>
      </div>
      <p className={sample.link === "missing" || sample.link === "ambiguous" ? "fj-where warn" : "fj-where"} title={where}>
        {/* A long path is cut at its start, so the file's name stays in view. */}
        <bdo dir="ltr">{where}</bdo>
      </p>
      {sample.populations.length === 0 ? (
        <p className="fj-none">This sample has no gates.</p>
      ) : (
        <table className="fj-table">
          <thead>
            <tr>
              <th scope="col">Population</th>
              <th scope="col" className="fj-num">
                FlowJo
              </th>
              <th scope="col" className="fj-num">
                Of parent
              </th>
              {done && wasImported && (
                <th scope="col" className="fj-num">
                  FlowGo
                </th>
              )}
            </tr>
          </thead>
          <tbody>
            {sample.populations.map((row, index) => {
              const left = row.problem !== undefined;
              const count = left || mine === undefined ? undefined : (mine[at++] ?? null);
              const same = count !== undefined && count !== null && row.count !== null && count === row.count;
              return (
                // A sample's populations keep their order, so the index is a stable key.
                <tr key={index} className={left ? "left-out" : ""}>
                  <td>
                    <span className="fj-pop" style={{ paddingLeft: `${row.depth * 16}px` }} title={row.problem}>
                      <KindGlyph kind={row.kind} />
                      <span className="fj-pop-name">{row.name}</span>
                      {left && <span className="fj-chip">left out</span>}
                    </span>
                  </td>
                  <td className="fj-num">{number(row.count)}</td>
                  <td className="fj-num soft">{percent(row.count, parents[index] ?? null)}</td>
                  {done && wasImported && (
                    <td className={same ? "fj-num same" : "fj-num"}>
                      {left ? "" : count === undefined ? <span className="fj-dots">…</span> : number(count)}
                      {same && <CheckIcon />}
                    </td>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </section>
  );
}

function Files({ state, preview }: { state: FlowJoState; preview: WspPreview }) {
  const flowjo = useFlowJo();
  const total = preview.samples.length;
  const lacking = total - preview.found;
  return (
    <section className={lacking === 0 ? "fj-banner good" : "fj-banner warn"} aria-live="polite">
      <span className="fj-banner-icon">{lacking === 0 ? <CheckIcon /> : <WarningIcon />}</span>
      <div className="fj-banner-text">
        {lacking === 0 ? (
          <strong>
            {total === 1 ? "The FCS file was found." : `All ${number(total)} FCS files were found.`}
          </strong>
        ) : (
          <>
            <strong>
              {number(preview.found)} of {number(total)} FCS files were found.
            </strong>{" "}
            {plural(lacking, "sample", "samples")} would be left out. FlowGo knows a file by what is in it, so a
            renamed or moved file is still found once its folder is searched.
          </>
        )}
        {preview.left_out > 0 && (
          <div>
            {plural(preview.left_out, "population uses", "populations use")} a gate FlowGo cannot evaluate yet and
            would be left out.
          </div>
        )}
        <div className="fj-searched" title={preview.searched.join("\n")}>
          Searched {preview.searched.map(baseName).join(", ")}
        </div>
      </div>
      {lacking > 0 && (
        <button type="button" className="button" disabled={state.searching} onClick={() => void flowjo.addFolder()}>
          <FolderIcon />
          <span>{state.searching ? "Searching…" : "Look in another folder…"}</span>
        </button>
      )}
    </section>
  );
}

/** The groups and layouts that came in with the samples, as a sentence, or nothing. */
function alsoImported(report: { groups: number; layouts: number }): string {
  const parts = [
    report.groups > 0 ? plural(report.groups, "group", "groups") : "",
    report.layouts > 0 ? plural(report.layouts, "layout", "layouts") : "",
  ].filter((part) => part !== "");
  return parts.length === 0 ? "" : `Also ${parts.join(" and ")}. `;
}

function Result({ state }: { state: FlowJoState }) {
  const { report, tally } = state;
  if (report === null) return null;
  const checking = tally !== null && tally.checked < tally.samples;
  const differ = tally === null ? 0 : tally.compared - tally.equal;
  const tone = report.added.length === 0 || differ > 0 ? "warn" : "good";
  return (
    <section className={`fj-banner ${tone}`} aria-live="polite">
      <span className="fj-banner-icon">{tone === "good" ? <CheckIcon /> : <WarningIcon />}</span>
      <div className="fj-banner-text">
        <strong>
          {report.added.length === 0
            ? "Nothing was imported."
            : `Imported ${plural(report.added.length, "sample", "samples")} with ${plural(report.populations, "population", "populations")}.`}
        </strong>{" "}
        {report.added.length > 0 && alsoImported(report)}
        {report.added.length > 0 && "One undo takes the whole import back."}
        {tally !== null && tally.samples > 0 && (
          <div className="fj-tally">
            {checking ? (
              <>
                <span className="spinner" /> Checking counts against FlowJo: {number(tally.checked)} of{" "}
                {number(tally.samples)} samples
              </>
            ) : differ === 0 ? (
              `${number(tally.equal)} of ${number(tally.compared)} population counts equal the counts FlowJo stored.`
            ) : (
              `${number(tally.equal)} of ${number(tally.compared)} population counts equal the counts FlowJo stored. ${plural(differ, "differs", "differ")}.`
            )}
          </div>
        )}
        {report.skipped.length > 0 && (
          <details className="fj-details">
            <summary>{plural(report.skipped.length, "sample was", "samples were")} left out</summary>
            <ul>
              {report.skipped.slice(0, 200).map((entry) => (
                <li key={entry.path}>
                  {entry.path}: {entry.reason}
                </li>
              ))}
            </ul>
          </details>
        )}
        {report.left_out_total > 0 && (
          <details className="fj-details">
            <summary>{plural(report.left_out_total, "note", "notes")} on what was left out</summary>
            <ul>
              {report.left_out.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </details>
        )}
      </div>
    </section>
  );
}

function Foot({ state, preview }: { state: FlowJoState; preview: WspPreview }) {
  const flowjo = useFlowJo();
  const { workspace } = useAppState();
  if (state.stage === "done") {
    return (
      <footer className="fj-foot">
        <p className="fj-keep">
          Tables stay in the FlowJo file. Save for FlowJo writes them back, with your changes to gates, groups and
          layouts.
        </p>
        <div className="fj-space" />
        <button type="button" className="button primary large" autoFocus onClick={flowjo.close}>
          Done
        </button>
      </footer>
    );
  }
  const importing = state.stage === "importing";
  return (
    <footer className="fj-foot">
      <div className="fj-into">
        <span className="fj-into-label">Import into</span>
        <div className="fj-choice" role="radiogroup" aria-label="Import into">
          <button
            type="button"
            role="radio"
            aria-checked={state.into === "new"}
            disabled={importing}
            onClick={() => flowjo.setInto("new")}
          >
            A new workspace
          </button>
          {workspace.open && (
            <button
              type="button"
              role="radio"
              aria-checked={state.into === "open"}
              disabled={importing}
              onClick={() => flowjo.setInto("open")}
            >
              {workspace.name ?? "The open workspace"}
            </button>
          )}
        </div>
        {state.into === "new" && (
          <>
            <span className="fj-target" title={state.target}>
              {baseName(state.target)}
            </span>
            <button type="button" className="link" disabled={importing} onClick={() => void flowjo.chooseTarget()}>
              Change…
            </button>
          </>
        )}
      </div>
      {state.error !== null && (
        <p className="fj-error" role="alert">
          {state.error}
        </p>
      )}
      <div className="fj-space" />
      <button type="button" className="button large" disabled={importing} onClick={flowjo.close}>
        Cancel
      </button>
      <button
        type="button"
        className="button primary large"
        disabled={importing || state.searching || preview.found === 0}
        onClick={() => void flowjo.import()}
      >
        {importing ? "Importing…" : `Import ${plural(preview.found, "sample", "samples")}`}
      </button>
    </footer>
  );
}

/** Shown over the app while a FlowJo workspace is being opened. */
export function FlowJoImport() {
  const flowjo = useFlowJo();
  const state = useFlowJoState();
  const { stage, preview, path } = state;

  useEffect(() => {
    if (stage === "closed") return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") flowjo.close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [stage, flowjo]);

  if (stage === "closed") return null;
  const picked = preview?.samples.find((sample) => sample.id === state.picked) ?? preview?.samples[0];

  return (
    <div className="fj-veil">
      <div className="fj-sheet" role="dialog" aria-modal="true" aria-label="Open FlowJo workspace">
        {preview === null ? (
          <div className="fj-reading">
            <span className="spinner" />
            <span>Reading {path === null ? "the workspace" : baseName(path)}…</span>
          </div>
        ) : (
          <>
            <header className="fj-head">
              <div className="fj-title">
                <span className="fj-kicker">FlowJo workspace</span>
                <h1 title={preview.path}>{preview.name}</h1>
              </div>
              <dl className="fj-facts">
                <div>
                  <dt>Samples</dt>
                  <dd>{number(preview.samples.length)}</dd>
                </div>
                <div>
                  <dt>Populations</dt>
                  <dd>{number(preview.populations)}</dd>
                </div>
                <div>
                  <dt>Groups</dt>
                  <dd>{number(preview.groups.length)}</dd>
                </div>
                <div>
                  <dt>Matrices</dt>
                  <dd>{number(preview.matrices)}</dd>
                </div>
                <div>
                  <dt>Tables</dt>
                  <dd>{number(preview.tables)}</dd>
                </div>
                <div>
                  <dt>Layouts</dt>
                  <dd>{number(preview.layouts)}</dd>
                </div>
                {preview.version !== null && (
                  <div>
                    <dt>Written by</dt>
                    <dd>FlowJo {preview.version}</dd>
                  </div>
                )}
              </dl>
              <button
                type="button"
                className="icon-button"
                aria-label="Close"
                disabled={stage === "importing"}
                onClick={flowjo.close}
              >
                <CloseIcon />
              </button>
            </header>
            {stage === "done" ? <Result state={state} /> : <Files state={state} preview={preview} />}
            <div className="fj-body">
              <Samples state={state} preview={preview} />
              {picked !== undefined ? <Tree state={state} sample={picked} /> : <section className="fj-tree" />}
            </div>
            <Foot state={state} preview={preview} />
          </>
        )}
      </div>
    </div>
  );
}
