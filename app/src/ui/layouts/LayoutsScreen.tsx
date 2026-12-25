import { useEffect, useState } from "react";
import { DPI_CHOICES, EXPORT_FORMATS, type ExportFormat, layoutStore, useLayoutState } from "../../state/layouts";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon, PlusIcon, WarningIcon } from "../icons";
import { BackIcon, ExportIcon, PencilIcon } from "./icons";
import { PlotInspector, TextInspector } from "./Inspector";
import { Overlays } from "./Overlays";
import { PageView } from "./PageView";
import { useEscape } from "../keys";
import "../../styles/layouts.css";

const ZOOMS = [0.5, 0.75, 1, 1.5, 2];

/**
 * The layouts screen: the list of layouts, the page of the one picked, and what the picked plot shows. The
 * engine draws the page, and the same drawing is what Export writes, as PNG,
 * SVG or PDF.
 */
export function LayoutsScreen() {
  const layouts = layoutStore(useStore());
  const state = useLayoutState(layouts);
  const { workspace, samples } = useAppState();
  const [zoom, setZoom] = useState(1);
  const [overlays, setOverlays] = useState(false);
  const [renaming, setRenaming] = useState<number | null>(null);

  useEscape(true, layouts.hide);

  // An undo, a redo or a change made anywhere else: follow the workspace.
  useEffect(() => {
    layouts.workspaceChanged();
  }, [layouts, workspace.revision]);

  const layout = layouts.current();
  const item = layout?.items.find((entry) => entry.id === state.item) ?? null;
  const group = layouts.batchGroup();
  const batchSample = layouts.batchSample();
  const batchName = samples.find((row) => row.id === batchSample)?.name ?? "";
  const warnings = state.picture && state.picture.layout === layout?.id ? state.picture.warnings : [];

  return (
    <main className="layouts-screen">
      <header className="layouts-head">
        <button type="button" className="button quiet" title="Back to the samples (Esc)" onClick={layouts.hide}>
          <BackIcon />
          <span>Samples</span>
        </button>
        <h1>Layouts</h1>
        <div className="layouts-tools">
          <button type="button" className="button" disabled={!layout} onClick={() => void layouts.addPlot()}>
            <PlusIcon />
            <span>Add plot</span>
          </button>
          <button type="button" className="button" disabled={!layout} onClick={() => void layouts.addText()}>
            <PlusIcon />
            <span>Add text</span>
          </button>
          <button
            type="button"
            className="button"
            title="A page of overlays for a plate, by what its wells hold"
            disabled={samples.length === 0}
            onClick={() => setOverlays(true)}
          >
            <PlusIcon />
            <span>Overlays by condition…</span>
          </button>
          <label className="layouts-pick">
            <span>Zoom</span>
            <select aria-label="Zoom" value={zoom} onChange={(event) => setZoom(Number(event.target.value))}>
              {ZOOMS.map((value) => (
                <option key={value} value={value}>
                  {Math.round(value * 100)}%
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="layouts-space" />
        <label className="layouts-pick">
          <span>Format</span>
          <select aria-label="Export format" value={state.format} onChange={(event) => layouts.setFormat(event.target.value as ExportFormat)}>
            {(Object.keys(EXPORT_FORMATS) as ExportFormat[]).map((format) => (
              <option key={format} value={format}>
                {EXPORT_FORMATS[format].label}
              </option>
            ))}
          </select>
        </label>
        <label className="layouts-pick" title={EXPORT_FORMATS[state.format].vector ? "SVG and PDF are drawn as shapes, sharp at any size" : undefined}>
          <span>Resolution</span>
          <select aria-label="Export resolution" disabled={EXPORT_FORMATS[state.format].vector} value={state.dpi} onChange={(event) => layouts.setDpi(Number(event.target.value))}>
            {DPI_CHOICES.map((dpi) => (
              <option key={dpi} value={dpi}>
                {dpi} dpi
              </option>
            ))}
          </select>
        </label>
        <button type="button" className="button primary" disabled={!layout} onClick={() => void layouts.exportLayout()}>
          <ExportIcon />
          <span>Export {EXPORT_FORMATS[state.format].label}</span>
        </button>
      </header>
      <div className="layouts-batch" role="group" aria-label="Batch">
        <label className="layouts-pick">
          <span>Repeat over</span>
          <select
            aria-label="Group to repeat over"
            value={state.batchGroup ?? ""}
            disabled={!layout}
            onChange={(event) => layouts.setBatchGroup(event.target.value === "" ? null : Number(event.target.value))}
          >
            <option value="">No group</option>
            {state.groups.map((row) => (
              <option key={row.id} value={row.id}>
                {row.name} ({row.members.length})
              </option>
            ))}
          </select>
        </label>
        {group === null ? (
          <span className="layouts-batch-hint">
            {state.groups.length === 0
              ? "Make a group in the sample list to repeat a layout over its samples."
              : "Pick a group to draw this layout once for each of its samples."}
          </span>
        ) : (
          <>
            <div className="layouts-step">
              <button type="button" className="button quiet" aria-label="Previous sample" disabled={state.batchAt === 0} onClick={() => layouts.stepBatch(-1)}>
                ‹
              </button>
              <span className="layouts-step-name clip" aria-live="polite" title={batchName}>
                {group.members.length === 0 ? "No samples" : `${state.batchAt + 1} of ${group.members.length}: ${batchName}`}
              </span>
              <button
                type="button"
                className="button quiet"
                aria-label="Next sample"
                disabled={state.batchAt >= group.members.length - 1}
                onClick={() => layouts.stepBatch(1)}
              >
                ›
              </button>
            </div>
            <label className="layouts-pick">
              <span>As</span>
              <select aria-label="Batch arrangement" value={state.arrange} onChange={(event) => layouts.setArrange(event.target.value === "grid" ? "grid" : "pages")}>
                <option value="pages">A page per sample</option>
                <option value="grid">A grid of tiles</option>
              </select>
            </label>
            {state.arrange === "grid" && (
              <label className="layouts-pick">
                <span>Across</span>
                <input
                  type="number"
                  aria-label="Tiles in a row"
                  min={1}
                  max={24}
                  value={state.columns}
                  onChange={(event) => layouts.setColumns(Number(event.target.value))}
                />
              </label>
            )}
            <div className="layouts-space" />
            <button type="button" className="button" disabled={!layout || group.members.length === 0} onClick={() => void layouts.exportBatch()}>
              <ExportIcon />
              <span>Export batch</span>
            </button>
          </>
        )}
      </div>
      <div className="layouts-body">
        <aside className="layouts-list">
          <div className="panel-head">
            <h2>Layouts</h2>
            <span className="layout-count">{state.layouts.length}</span>
            <div className="layouts-space" />
            <button type="button" className="icon-button" title="New layout" aria-label="New layout" onClick={() => void layouts.create()}>
              <PlusIcon />
            </button>
          </div>
          <ul role="listbox" aria-label="Layouts">
            {state.layouts.map((row) => {
              const active = row.id === state.active;
              return (
                <li
                  key={row.id}
                  role="option"
                  aria-selected={active}
                  className={active ? "layout-row active" : "layout-row"}
                  onClick={() => layouts.pick(row.id)}
                  onDoubleClick={() => setRenaming(row.id)}
                >
                  {renaming === row.id ? (
                    <RenameField
                      name={row.name}
                      onDone={(name) => {
                        setRenaming(null);
                        if (name !== null) void layouts.rename(row.id, name);
                      }}
                    />
                  ) : (
                    <>
                      <span className="layout-name clip">{row.name}</span>
                      <button
                        type="button"
                        className="icon-button"
                        title="Rename"
                        aria-label={`Rename ${row.name}`}
                        onClick={(event) => {
                          event.stopPropagation();
                          setRenaming(row.id);
                        }}
                      >
                        <PencilIcon />
                      </button>
                      <button
                        type="button"
                        className="icon-button"
                        title="Remove the layout"
                        aria-label={`Remove ${row.name}`}
                        onClick={(event) => {
                          event.stopPropagation();
                          void layouts.remove(row.id);
                        }}
                      >
                        <CloseIcon />
                      </button>
                    </>
                  )}
                </li>
              );
            })}
          </ul>
        </aside>
        <section className="layouts-page">
          {layout ? (
            <>
              <PageView layouts={layouts} state={state} layout={layout} zoom={zoom} />
              {warnings.length > 0 && (
                <ul className="layout-warnings" aria-label="Warnings">
                  {warnings.map((warning) => (
                    <li key={warning}>
                      <WarningIcon />
                      <span>{warning}</span>
                    </li>
                  ))}
                </ul>
              )}
            </>
          ) : (
            <div className="layouts-empty">
              <p className="empty-title">No layouts yet</p>
              <p>A layout is a page of plots and text that you export as a picture.</p>
              <button type="button" className="button primary" onClick={() => void layouts.create()}>
                <PlusIcon />
                <span>New layout</span>
              </button>
            </div>
          )}
        </section>
        <aside className="layouts-side">
          {item?.kind === "plot" ? (
            <PlotInspector layouts={layouts} plot={item} />
          ) : item?.kind === "text" ? (
            <TextInspector layouts={layouts} text={item} />
          ) : (
            <p className="layout-hint">
              {layout
                ? layout.items.length === 0
                  ? "Add a plot to this page. It starts as an overlay of the samples selected in the sample list."
                  : "Pick a plot or a text on the page to change it. Drag it to move it, and pull a corner to resize it."
                : "Make a layout to start."}
            </p>
          )}
        </aside>
      </div>
      {overlays && <Overlays layouts={layouts} onClose={() => setOverlays(false)} />}
    </main>
  );
}

/** The name of a layout, being typed over. */
function RenameField({ name, onDone }: { name: string; onDone: (name: string | null) => void }) {
  const [draft, setDraft] = useState(name);
  return (
    <input
      autoFocus
      aria-label="Layout name"
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onClick={(event) => event.stopPropagation()}
      onFocus={(event) => event.target.select()}
      onBlur={() => onDone(draft)}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
        else if (event.key === "Escape") onDone(null);
      }}
    />
  );
}
