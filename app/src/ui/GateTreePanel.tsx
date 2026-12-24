import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import "../styles/panels.css";
import type { PopulationRow } from "../engine/types";
import { cellCycleStore } from "../state/cellCycle";
import { kineticsStore } from "../state/kinetics";
import { proliferationStore } from "../state/proliferation";
import { embedStore } from "../state/embed";
import { cellImagesStore } from "../state/cellImages";
import { exportEvents } from "../state/exportEvents";
import { mathStore } from "../state/math";
import { useAppState, useStore } from "../state/store";
import { pathOf } from "../state/tree";
import {
  type ApplyTarget,
  applyTargets,
  descendants,
  formatCount,
  formatPercent,
  kindLabel,
  pathKey,
  plural,
  type TreeLine,
  treeLines,
} from "./gateTree";
import { WarningIcon } from "./icons";
import { Menu } from "./Menu";
import { AllEventsGlyph, EyeIcon, KindGlyph, PencilIcon, SpreadIcon, TrashIcon, TwistIcon } from "./panelIcons";
import { type PopupAction, type PopupItem, PopupMenu } from "./PopupMenu";

/** Where a right-click menu is open, and on which population. Null is all events. */
interface OpenMenu {
  id: number | null;
  x: number;
  y: number;
}

/**
 * The gating tree of the sample in focus: every population with its count
 * and its share of its parent and of the sample. A click picks a
 * population and shows its gate, a double-click plots the events in it. Populations are renamed and deleted
 * here, and the sample's gates are applied to other samples.
 */
export function GateTreePanel() {
  const store = useStore();
  const { tree, focus, samples, selected, view, picked } = useAppState();
  // Closed branches, by the names down to them, so they stay closed from sample to sample.
  const [closed, setClosed] = useState<ReadonlySet<string>>(() => new Set());
  const [renaming, setRenaming] = useState<number | null>(null);
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  const list = useRef<HTMLDivElement>(null);

  const sample = samples.find((row) => row.id === focus) ?? null;
  // Until the tree of a newly focused sample arrives, the one shown is the last sample's.
  const current = tree !== null && tree.sample === focus;
  const populations = useMemo(() => tree?.populations ?? [], [tree]);
  const lines = useMemo(() => treeLines(populations, closed), [populations, closed]);
  const targets = useMemo(() => applyTargets(samples, selected, focus), [samples, selected, focus]);
  const canApply = current && populations.length > 0 && targets.length > 0;
  // The population the rename and delete buttons act on. All events can be neither renamed nor deleted.
  const pickedRow = current ? populations.find((row) => row.id === picked) : undefined;

  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [picked, lines.length]);

  const closeMenu = useCallback(() => setMenu(null), []);

  const toggle = (line: TreeLine) => {
    setClosed((before) => {
      const next = new Set(before);
      if (line.open) next.add(line.key);
      else next.delete(line.key);
      return next;
    });
  };

  const rename = (population: PopulationRow, typed: string) => {
    setRenaming(null);
    list.current?.focus();
    const name = typed.trim();
    if (!current || name === "" || name === population.name) return;
    // Closed branches are kept by name, so they follow the new one.
    const path = pathOf(populations, population.id);
    const from = pathKey(path);
    const to = pathKey([...path.slice(0, -1), name]);
    void store.renameGate(population.id, name).then(() => {
      const renamed = store.get().tree?.populations.find((row) => row.id === population.id);
      if (renamed?.name !== name) return;
      setClosed((before) => {
        const next = new Set<string>();
        for (const key of before) {
          next.add(key === from || key.startsWith(`${from}\u0000`) ? to + key.slice(from.length) : key);
        }
        return next;
      });
    });
  };

  const remove = async (population: PopulationRow) => {
    if (!current) return;
    const below = descendants(populations, population.id);
    const inside = (id: number | null) => id !== null && (id === population.id || below.includes(id));
    const wasPicked = inside(picked);
    const wasShown = inside(view);
    await store.removeGates([population.id]);
    const after = store.get().tree;
    if (after === null || after.populations.some((row) => row.id === population.id)) return;
    // What was picked or plotted went with it: step up to where it was gated from.
    if (wasPicked) store.pickPopulation(population.parent);
    if (wasShown) store.showPopulation(population.parent);
    if (below.length > 0) {
      store.toast(
        "info",
        `Deleted ${population.name} and ${plural(below.length, "population", "populations")} gated from it. Undo brings them back.`,
      );
    }
  };

  const apply = (target: ApplyTarget) => {
    if (!canApply) return;
    void (target.key === "all" ? store.copyGates() : store.copyGatesTo(target.ids));
  };

  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target instanceof HTMLInputElement || event.ctrlKey || event.metaKey || event.altKey) return;
    if (!current) return;
    const order: (number | null)[] = [null, ...lines.map((line) => line.population.id)];
    const at = Math.max(0, order.indexOf(picked));
    const line = lines.find((row) => row.population.id === picked);
    const pick = (index: number) => store.showGate(order[Math.max(0, Math.min(index, order.length - 1))] ?? null);
    switch (event.key) {
      case "ArrowDown":
        pick(at + 1);
        break;
      case "ArrowUp":
        pick(at - 1);
        break;
      case "Home":
        pick(0);
        break;
      case "End":
        pick(order.length - 1);
        break;
      case "ArrowRight":
        if (line === undefined || line.children === 0) return;
        if (line.open) pick(at + 1);
        else toggle(line);
        break;
      case "ArrowLeft":
        if (line === undefined) return;
        if (line.open) toggle(line);
        else store.showGate(line.population.parent);
        break;
      case "Enter":
        store.showPopulation(picked);
        break;
      case "F2":
        if (line === undefined) return;
        setRenaming(line.population.id);
        break;
      case "Delete":
        if (line === undefined) return;
        void remove(line.population);
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  const menuItems = (id: number | null): PopupItem[] => {
    const population = populations.find((row) => row.id === id);
    const items: PopupItem[] = [
      { label: "Show in the plot", hint: "Enter", disabled: view === id, run: () => store.showPopulation(id) },
    ];
    if (population !== undefined) {
      items.push({ label: "Rename", hint: "F2", run: () => setRenaming(population.id) });
      if (sample !== null && current && population.count !== null) {
        const math = (stat: string) => () =>
          mathStore(store).show({ command: "math.stat", args: { sample: sample.id, population: population.id, stat } });
        items.push({
          label: "See the math",
          items: [
            { label: "Count", hint: formatCount(population.count), run: math("count") },
            { label: "Percent of parent", hint: formatPercent(population.of_parent), run: math("freq_parent") },
            { label: "Percent of total", hint: formatPercent(population.of_total), run: math("freq_total") },
          ],
        });
      }
      if (sample !== null && current && (population.auto === true || population.copied === true)) {
        const request = { command: "math.gate" as const, args: { sample: sample.id, population: population.id } };
        items.push({ label: "Why the gate is here", run: () => mathStore(store).show(request) });
      }
    }
    if (targets.length > 0) {
      items.push({
        label: "Apply gates to",
        divided: true,
        disabled: !canApply,
        items: targets.map((target) => ({
          label: target.label,
          hint: formatCount(target.ids.length),
          run: () => apply(target),
        })),
      });
    }
    if (sample !== null && current) {
      const base = {
        sample: sample.id,
        sampleName: sample.name,
        population: population?.id ?? null,
        populationName: population?.name ?? "All events",
      };
      const exports: PopupAction[] = [
        { label: "This sample as FCS…", run: () => void exportEvents(store, { ...base, format: "fcs" }) },
        { label: "This sample as CSV…", run: () => void exportEvents(store, { ...base, format: "csv" }) },
      ];
      // The sets the gates can be applied to, with this sample back in them, the whole workspace last.
      const sets: Record<ApplyTarget["key"], string> = {
        selected: "The selected samples",
        plate: "Its plate",
        panel: "The samples with this panel",
        all: "Every sample",
      };
      for (const key of ["selected", "plate", "panel", "all"] as const) {
        const target = targets.find((entry) => entry.key === key);
        if (target === undefined) continue;
        const ids = [sample.id, ...target.ids];
        exports.push(
          {
            label: `${sets[key]} as FCS files…`,
            hint: formatCount(ids.length),
            run: () => void exportEvents(store, { ...base, format: "fcs", samples: ids }),
          },
          {
            label: `${sets[key]} joined into one FCS…`,
            hint: formatCount(ids.length),
            run: () => void exportEvents(store, { ...base, format: "fcs", samples: ids, concatenate: true }),
          },
        );
      }
      items.push(
        { label: "Export", divided: targets.length === 0, items: exports },
        {
          label: "Analyze",
          items: [
            { label: "Cell images…", run: () => void cellImagesStore(store).show(base) },
            { label: "Cell cycle…", run: () => void cellCycleStore(store).show(base) },
            { label: "Proliferation…", run: () => void proliferationStore(store).show(base) },
            { label: "Kinetics…", run: () => void kineticsStore(store).show(base) },
            { label: "t-SNE…", run: () => void embedStore(store).show({ ...base, method: "tsne" }) },
            { label: "UMAP…", run: () => void embedStore(store).show({ ...base, method: "umap" }) },
            { label: "FlowSOM…", run: () => void embedStore(store).show({ ...base, method: "flowsom" }) },
            { label: "Plugins…", run: () => void embedStore(store).show({ ...base, method: "plugin" }) },
          ],
        },
      );
    }
    if (population !== undefined) {
      items.push({ label: "Delete", hint: "Del", danger: true, divided: true, run: () => void remove(population) });
    }
    return items;
  };

  return (
    <section className="inspector-panel gate-tree" aria-label="Gating tree">
      <header className="inspector-head">
        <h2>Gating tree</h2>
        <span className="inspector-sub clip" title={sample?.name}>
          {sample?.name}
        </span>
        <div className="inspector-tools">
          <button
            type="button"
            className="icon-button"
            title="Rename the picked population (F2)"
            aria-label="Rename the picked population"
            disabled={pickedRow === undefined}
            onClick={() => pickedRow !== undefined && setRenaming(pickedRow.id)}
          >
            <PencilIcon />
          </button>
          <button
            type="button"
            className="icon-button danger"
            title="Delete the picked population and what is gated from it (Del)"
            aria-label="Delete the picked population"
            disabled={pickedRow === undefined}
            onClick={() => pickedRow !== undefined && void remove(pickedRow)}
          >
            <TrashIcon />
          </button>
          {canApply ? (
            <Menu
              label="Apply to"
              icon={<SpreadIcon />}
              align="right"
              items={targets.map((target) => ({
                label: target.label,
                hint: formatCount(target.ids.length),
                run: () => apply(target),
              }))}
            />
          ) : (
            <button
              type="button"
              className="button"
              disabled
              title={
                populations.length === 0
                  ? "There are no gates to apply yet."
                  : "There is no other sample to apply these gates to."
              }
            >
              <SpreadIcon />
              <span>Apply to</span>
            </button>
          )}
        </div>
      </header>

      {focus === null || tree === null ? (
        <div className="inspector-empty">
          <p className="empty-title">{focus === null ? "No sample in focus" : "Reading the gates"}</p>
          {focus === null && <p>Click a sample to see its gates with their counts.</p>}
        </div>
      ) : (
        <>
          {tree.problem !== undefined && (
            <p className="inspector-note" role="status">
              <WarningIcon />
              <span>{tree.problem}</span>
            </p>
          )}
          <div className="tree-columns" aria-hidden="true">
            <span>Population</span>
            <span className="num">Count</span>
            <span className="num" title="Percent of the population it is gated from">
              % parent
            </span>
            <span className="num" title="Percent of all events in the sample">
              % total
            </span>
          </div>
          <div
            ref={list}
            className={`tree-scroll${current ? "" : " stale"}`}
            role="tree"
            aria-label={`Populations of ${sample?.name ?? "the sample"}`}
            aria-busy={!current}
            tabIndex={0}
            onKeyDown={onKey}
          >
            <div
              role="treeitem"
              aria-level={1}
              aria-selected={picked === null}
              className={`tree-row root${picked === null ? " picked" : ""}`}
              onClick={() => store.pickPopulation(null)}
              onDoubleClick={() => store.showPopulation(null)}
              onContextMenu={(event) => {
                event.preventDefault();
                store.pickPopulation(null);
                setMenu({ id: null, x: event.clientX, y: event.clientY });
              }}
            >
              <div className="tree-name" style={{ paddingLeft: 8 }}>
                <span className="kind">
                  <AllEventsGlyph />
                </span>
                <span className="tree-label clip">All events</span>
                {view === null && (
                  <span className="shown-mark" title="Shown in the plot">
                    <EyeIcon />
                  </span>
                )}
              </div>
              <span className="num">{formatCount(tree.events)}</span>
              <span className="num" />
              <span className="num" />
            </div>

            {lines.map((line) => {
              const { population } = line;
              const isPicked = picked === population.id;
              const isShown = view === population.id;
              const share = Math.max(0, Math.min(100, population.of_parent ?? 0));
              return (
                <div
                  key={population.id}
                  role="treeitem"
                  aria-level={line.depth + 1}
                  aria-selected={isPicked}
                  aria-expanded={line.children > 0 ? line.open : undefined}
                  className={`tree-row${isPicked ? " picked" : ""}${population.problem !== undefined ? " broken" : ""}`}
                  onClick={() => store.showGate(population.id)}
                  onDoubleClick={() => store.showPopulation(population.id)}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    store.pickPopulation(population.id);
                    setMenu({ id: population.id, x: event.clientX, y: event.clientY });
                  }}
                >
                  <div className="tree-name" style={{ paddingLeft: 8 + line.depth * 14 }}>
                    {line.children > 0 ? (
                      <button
                        type="button"
                        className={`twist${line.open ? " open" : ""}`}
                        tabIndex={-1}
                        aria-label={line.open ? `Close ${population.name}` : `Open ${population.name}`}
                        onClick={(event) => {
                          event.stopPropagation();
                          toggle(line);
                        }}
                        onDoubleClick={(event) => event.stopPropagation()}
                      >
                        <TwistIcon />
                      </button>
                    ) : (
                      <span className="twist-space" />
                    )}
                    <span className="kind" title={kindLabel(population.kind, population.inverted)}>
                      <KindGlyph kind={population.kind} />
                    </span>
                    {renaming === population.id ? (
                      <input
                        className="tree-rename"
                        aria-label={`New name of ${population.name}`}
                        defaultValue={population.name}
                        autoFocus
                        spellCheck={false}
                        onFocus={(event) => event.currentTarget.select()}
                        onClick={(event) => event.stopPropagation()}
                        onDoubleClick={(event) => event.stopPropagation()}
                        onBlur={(event) => rename(population, event.currentTarget.value)}
                        onKeyDown={(event) => {
                          if (event.key === "Enter") {
                            event.preventDefault();
                            event.currentTarget.blur();
                          } else if (event.key === "Escape") {
                            event.preventDefault();
                            // Back to the old name, so that leaving the field changes nothing.
                            event.currentTarget.value = population.name;
                            event.currentTarget.blur();
                          }
                        }}
                      />
                    ) : (
                      <span className="tree-label clip" title={population.name}>
                        {population.name}
                      </span>
                    )}
                    {isShown && (
                      <span className="shown-mark" title="Shown in the plot">
                        <EyeIcon />
                      </span>
                    )}
                  </div>
                  {population.problem !== undefined ? (
                    <span className="tree-problem" title={population.problem}>
                      <WarningIcon />
                      <span className="clip">{population.problem}</span>
                    </span>
                  ) : (
                    <>
                      <span className="num">{formatCount(population.count)}</span>
                      <span className="num share-cell">
                        {formatPercent(population.of_parent)}
                        <span className="share-track">
                          <span className="share" style={{ width: `${share}%` }} />
                        </span>
                      </span>
                      <span className="num">{formatPercent(population.of_total)}</span>
                    </>
                  )}
                </div>
              );
            })}

            {populations.length === 0 && (
              <p className="tree-hint">No gates yet. Draw one on the plot and it is listed here with its count.</p>
            )}
          </div>
          {populations.length > 0 && (
            <footer className="inspector-foot">Click a population to see its gate, double-click to look inside. Right-click for more.</footer>
          )}
        </>
      )}

      {menu !== null && (
        <PopupMenu x={menu.x} y={menu.y} label="Population" items={menuItems(menu.id)} onClose={closeMenu} />
      )}
    </section>
  );
}
