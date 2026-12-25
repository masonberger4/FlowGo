import "../styles/platemap.css";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { groupStore, useGroupState } from "../state/groups";
import { keywordsStore } from "../state/keywords";
import { plateMapStore } from "../state/platemap";
import { doubtfulStore, effectLine, effectText, movesText, notesOn, useDoubtful } from "../state/doubtful";
import { mathStore } from "../state/math";
import { farText, useShares } from "../state/shares";
import { useAppState, useStore } from "../state/store";
import { applyTargets, formatCount, formatPercent } from "./gateTree";
import { type GroupsForm, GroupsPanel } from "./groups/GroupsPanel";
import { SearchIcon, WarningIcon } from "./icons";
import { type PopupItem, PopupMenu } from "./PopupMenu";
import { filterSamples, labelLine, labelLines, type Sort, type SortKey, sortByRank, sortSamples, visibleRange } from "./samples";
import { plainKey } from "./keys";

const PLAIN_ROW = 30;
/** With a second line for what the samples hold. */
const LABELLED_ROW = 44;

interface Column {
  key: SortKey;
  label: string;
  className: string;
  title?: string;
}

const COLUMNS: Column[] = [
  { key: "name", label: "Name", className: "col-name" },
  { key: "well", label: "Well", className: "col-well" },
  { key: "events", label: "Events", className: "col-events" },
];

/** In the list of samples worth a look. Its order is that of the list, so it sorts by `added`. */
const CHANGE: Column = {
  key: "added",
  label: "Change",
  className: "col-events",
  title:
    "How far the median of a stain moves when the marked gate is left out and the others stay, in percent of the length of the stain's axis. The stain that moves most counts.",
};

/**
 * The sample list. Only the rows on screen exist, so a workspace of
 * thousands of samples scrolls like one of ten.
 */
export function SampleList() {
  const store = useStore();
  const { samples, selected, focus, workspace, tree, busy } = useAppState();
  const [filter, setFilter] = useState("");
  const [sort, setSort] = useState<Sort>({ key: "added", descending: false });
  const [groupForm, setGroupForm] = useState<GroupsForm | null>(null);
  /** Where the right-click menu is open. It acts on the sample in focus and the selection. */
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const scroller = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(400);

  // The group picked in the groups panel narrows the list to its samples.
  // With a population picked in the gating tree, its percent and count take the place of the events.
  const { path, shares, odd } = useShares(store);
  const picked = path?.[path.length - 1] ?? null;
  // The samples with a gate worth a look, on their own: those whose gate changes the results most first.
  const doubtful = useDoubtful(store);
  const doubted = doubtful.open;
  const columns = useMemo<Column[]>(() => {
    if (doubted) return [...COLUMNS.slice(0, 2), CHANGE];
    if (path === null || picked === null) return COLUMNS;
    const where = path.join(" / ");
    const back = "Click All events in the gating tree to see the samples' events again.";
    return [
      ...COLUMNS.slice(0, 2),
      { key: "percent", label: `${picked} %`, className: "col-percent", title: `${where}: percent of its parent. ${back}` },
      { key: "count", label: "Count", className: "col-count", title: `${where}: events in it. ${back}` },
    ];
  }, [path, picked, doubted]);
  // A column that is not shown does not sort.
  const sorted = useMemo<Sort>(
    () => (sort.key === "added" || columns.some((column) => column.key === sort.key) ? sort : { key: "added", descending: false }),
    [columns, sort],
  );
  const { groups, active } = useGroupState(groupStore(store));
  const members = useMemo(() => {
    const group = groups.find((row) => row.id === active);
    return group === undefined ? null : new Set(group.members);
  }, [groups, active]);
  const { gates: marked, order: rank } = doubtful;
  const listed = useMemo(
    () => (members === null ? samples : samples.filter((sample) => members.has(sample.id))),
    [samples, members],
  );
  const markedHere = useMemo(() => listed.filter((sample) => marked.has(sample.id)), [listed, marked]);
  const notes = useMemo(() => notesOn(doubtful.notes, new Set(listed.map((sample) => sample.id))), [doubtful.notes, listed]);
  const rows = useMemo(() => {
    const found = filterSamples(doubted ? markedHere : listed, filter);
    return doubted && sorted.key === "added"
      ? sortByRank(found, rank, sorted.descending)
      : sortSamples(found, sorted, shares);
  }, [listed, markedHere, doubted, rank, filter, sorted, shares]);
  // Every row has the second line once a sample here holds something, so that rows stay equally high.
  const labelled = useMemo(() => doubted || rows.some((row) => row.labels !== undefined), [doubted, rows]);
  const ROW_HEIGHT = labelled ? LABELLED_ROW : PLAIN_ROW;
  const order = useMemo(() => rows.map((row) => row.id), [rows]);

  useLayoutEffect(() => {
    const element = scroller.current;
    if (element === null) return;
    const observer = new ResizeObserver(() => setViewport(element.clientHeight));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // A filter or a sort can leave the scroll position past the end.
  useEffect(() => {
    const element = scroller.current;
    if (element !== null && element.scrollTop > rows.length * ROW_HEIGHT) element.scrollTop = 0;
  }, [rows.length, ROW_HEIGHT]);

  const { first, last } = visibleRange(scrollTop, viewport, ROW_HEIGHT, rows.length);

  /** Selects one sample. In the list of samples worth a look its gate is shown with it. */
  const open = (id: number) => {
    const gate = doubted ? marked.get(id)?.[0] : undefined;
    if (gate === undefined) store.select(id, "one", order);
    else store.openGate(id, gate.population, order);
  };

  const header = (key: SortKey) => {
    // A third click on a column goes back to the order the samples were added in.
    setSort((current) =>
      current.key !== key
        ? { key, descending: false }
        : current.descending
          ? { key: "added", descending: false }
          : { key, descending: true },
    );
  };

  /** Goes to the next or the previous sample of the list, and scrolls to it. */
  const step = (by: 1 | -1) => {
    const at = focus === null ? -1 : order.indexOf(focus);
    const next = order[Math.min(order.length - 1, Math.max(0, at + by))];
    if (next === undefined) return;
    open(next);
    const index = order.indexOf(next);
    const element = scroller.current;
    if (element === null) return;
    if (index * ROW_HEIGHT < element.scrollTop) element.scrollTop = index * ROW_HEIGHT;
    else if ((index + 1) * ROW_HEIGHT > element.scrollTop + element.clientHeight) {
      element.scrollTop = (index + 1) * ROW_HEIGHT - element.clientHeight;
    }
  };

  // N and Shift+N change the sample from anywhere, such as the plot.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (plainKey(event) !== "n") return;
      event.preventDefault();
      step(event.shiftKey ? -1 : 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const keyDown = (event: React.KeyboardEvent) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      step(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Delete" && selected.size > 0) {
      event.preventDefault();
      void store.removeSelected();
    } else if (event.key.toLowerCase() === "a" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      store.selectAll(order);
    }
  };

  /** Whether the sorted column goes down. The order to look in starts with the largest change. */
  const falling = doubted && sorted.key === "added" ? !sorted.descending : sorted.descending;
  /** Whether the picked population's percent and count are shown. */
  const sharing = picked !== null && !doubted;

  /** Each marked gate of a sample with its reason. */
  const doubtTitle = (id: number): string =>
    (marked.get(id) ?? []).map((gate) => `${gate.gate}: ${gate.reason}`).join("\n");
  const changeOf = (id: number): string => {
    const effect = marked.get(id)?.[0]?.effect;
    return effect == null ? (doubtful.working ? "…" : "–") : movesText(effect.moves);
  };
  const gateLine = (id: number): string => {
    const [first, ...others] = marked.get(id) ?? [];
    if (first === undefined) return "";
    return others.length === 0 ? effectLine(first) : `${effectLine(first)} · ${others.map((gate) => gate.gate).join(", ")} too`;
  };
  const shownGates = doubted && focus !== null ? (marked.get(focus) ?? []) : [];

  const farTitle = (id: number): string | undefined => {
    const far = odd.get(id);
    return far === undefined ? undefined : `${picked} is ${farText(far)}. Right-click to see why it is marked.`;
  };

  const menuItems = (): PopupItem[] => {
    const sample = samples.find((row) => row.id === focus);
    if (sample === undefined) return [];
    const targets = applyTargets(samples, selected, sample.id);
    const gated = tree !== null && tree.sample === sample.id && tree.populations.length > 0;
    const many = selected.size > 1 ? `${selected.size.toLocaleString("en-US")} samples` : null;
    const share = shares.get(sample.id);
    const far = odd.has(sample.id);
    const math = (stat: string) => () =>
      mathStore(store).show({ command: "math.heatmap", args: { sample: sample.id, path, stat } });
    return [
      {
        label: "Apply its gates to",
        hint: tree?.sample === sample.id && !gated ? "No gates yet" : undefined,
        disabled: !gated || targets.length === 0,
        items: targets.map((target) => ({
          label: target.key === "plate" ? "The rest of its plate" : target.label,
          hint: formatCount(target.ids.length),
          run: () => void (target.key === "all" ? store.copyGates() : store.copyGatesTo(target.ids)),
        })),
      },
      {
        label: many === null ? "Add to group" : `Add ${many} to group`,
        items: [
          ...groups.map((group) => ({ label: group.name, run: () => void groupStore(store).addSelected(group) })),
          { label: "New group…", run: () => setGroupForm({ mode: "create", withSelected: true }) },
        ],
      },
      { label: "Keywords…", disabled: busy !== null, run: () => keywordsStore(store).show() },
      { label: many === null ? "Plate map…" : `Plate map for ${many}…`, disabled: busy !== null, run: () => plateMapStore(store).show() },
      ...(picked === null || share == null || share.count === null
        ? []
        : [
            {
              label: `See the math of ${picked}`,
              items: [
                { label: "Percent of parent", hint: formatPercent(share.percent), run: math("freq_parent") },
                { label: "Count", hint: formatCount(share.count), run: math("count") },
              ],
            },
          ]),
      ...(far
        ? [
            {
              label: `Why ${picked} is marked`,
              run: () => mathStore(store).show({ command: "math.far", args: { sample: sample.id, path } }),
            },
          ]
        : []),
      {
        label: "Show in folder",
        hint: sample.missing ? "File not found" : undefined,
        disabled: sample.missing,
        run: () => void store.showInFolder(sample),
      },
      {
        label: many === null ? "Remove from workspace" : `Remove ${many} from workspace`,
        hint: "Del",
        danger: true,
        divided: true,
        run: () => void store.removeSelected(),
      },
    ];
  };

  return (
    <section className="samples" aria-label="Samples">
      <div className="panel-head">
        <h2>Samples</h2>
        <span className="count">
          {rows.length === samples.length
            ? samples.length.toLocaleString("en-US")
            : `${rows.length.toLocaleString("en-US")} of ${samples.length.toLocaleString("en-US")}`}
        </span>
      </div>
      {samples.length > 0 && <GroupsPanel form={groupForm} setForm={setGroupForm} />}
      <label className="filter">
        <SearchIcon />
        <input
          type="search"
          placeholder={labelled ? "Filter by name, well, plate or contents" : "Filter by name, well or plate"}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
        />
      </label>
      {(doubted || markedHere.length > 0) && (
        <button
          type="button"
          className="doubt-bar"
          aria-pressed={doubted}
          title={
            doubted
              ? "Show all samples again"
              : "Show only the samples with an automatic gate that FlowGo marked, those whose gate changes the results most first"
          }
          onClick={() => {
            setSort({ key: "added", descending: false });
            doubtfulStore(store).show(!doubted);
          }}
        >
          <WarningIcon />
          <span>{markedHere.length.toLocaleString("en-US")} worth a look</span>
          {doubted && <span className="doubt-back">Show all</span>}
        </button>
      )}
      {notes.length > 0 && (
        <details className="live-notes">
          <summary>
            Live gate: {notes.length.toLocaleString("en-US")} {notes.length === 1 ? "note" : "notes"}
          </summary>
          {notes.map(({ note, samples: about }) => (
            <p key={note}>
              {note}{" "}
              <button type="button" className="link" onClick={() => store.selectAll(about)}>
                Select {about.length === 1 ? "the sample" : `the ${about.length.toLocaleString("en-US")} samples`}
              </button>
            </p>
          ))}
        </details>
      )}
      <div className={`sample-columns${sharing ? " shares" : ""}`} role="row">
        {columns.map((column) => (
          <button
            key={column.key}
            type="button"
            className={`column ${column.className}`}
            title={column.title}
            aria-sort={sorted.key !== column.key ? "none" : falling ? "descending" : "ascending"}
            onClick={() => header(column.key)}
          >
            <span className="clip">{column.label}</span>
            {sorted.key === column.key && <span className="sort-arrow">{falling ? "↓" : "↑"}</span>}
          </button>
        ))}
      </div>
      <div
        className="sample-scroll"
        ref={scroller}
        tabIndex={0}
        role="listbox"
        aria-multiselectable="true"
        aria-label="Sample list"
        onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
        onKeyDown={keyDown}
      >
        {samples.length === 0 ? (
          <div className="samples-empty">
            <p className="empty-title">No samples yet</p>
            <p>Add FCS files or a folder with the button above, or drop them anywhere on this window.</p>
            <div className="empty-actions">
              <button type="button" className="button" onClick={() => void store.addFiles()}>
                Add FCS files
              </button>
              <button type="button" className="button" onClick={() => void store.addFolder()}>
                Add a folder
              </button>
            </div>
          </div>
        ) : rows.length === 0 ? (
          <div className="samples-empty">
            <p>{doubted && filter === "" ? "No automatic gate here is marked any more." : members !== null && filter === "" ? "This group has no samples." : `No sample in ${workspace.name} matches this filter.`}</p>
          </div>
        ) : (
          <div className="sample-rows" style={{ height: rows.length * ROW_HEIGHT }}>
            {rows.slice(first, last).map((row, offset) => (
              <div
                key={row.id}
                role="option"
                aria-selected={selected.has(row.id)}
                className={`sample-row${labelled ? " labelled" : ""}${sharing ? " shares" : ""}${selected.has(row.id) ? " selected" : ""}${focus === row.id ? " focus" : ""}`}
                style={{ top: (first + offset) * ROW_HEIGHT, height: ROW_HEIGHT }}
                title={[row.missing ? `The file is no longer at ${row.path}` : row.path, ...labelLines(row)].join("\n")}
                onClick={(event) => {
                  if (event.shiftKey) store.select(row.id, "range", order);
                  else if (event.ctrlKey || event.metaKey) store.select(row.id, "toggle", order);
                  else open(row.id);
                }}
                onContextMenu={(event) => {
                  event.preventDefault();
                  store.focusSample(row.id);
                  setMenu({ x: event.clientX, y: event.clientY });
                }}
              >
                <span className="col-name">
                  {row.missing && (
                    <span className="missing" aria-label="File not found">
                      <WarningIcon />
                    </span>
                  )}
                  <span className="clip">{row.name}</span>
                  {!doubted && marked.has(row.id) && (
                    <span className="doubt-dot" role="img" aria-label="Worth a look" title={doubtTitle(row.id)} />
                  )}
                </span>
                <span className="col-well">{row.well ?? ""}</span>
                {doubted ? (
                  <span className="col-events tabular">{changeOf(row.id)}</span>
                ) : picked === null ? (
                  <span className="col-events tabular">{row.events.toLocaleString("en-US")}</span>
                ) : (
                  <>
                    <span
                      className={`col-percent tabular${odd.has(row.id) ? " odd" : ""}`}
                      title={farTitle(row.id)}
                    >
                      {odd.has(row.id) && <WarningIcon />}
                      {formatPercent(shares.get(row.id)?.percent)}
                    </span>
                    <span className="col-count tabular">{formatCount(shares.get(row.id)?.count)}</span>
                  </>
                )}
                {labelled && <span className="sample-labels">{doubted ? gateLine(row.id) : labelLine(row)}</span>}
              </div>
            ))}
          </div>
        )}
      </div>
      {shownGates.length > 0 && (
        <div className="doubt-why" role="status">
          {shownGates.map((gate) => (
            <p key={gate.population}>
              <strong>{gate.gate}.</strong> {gate.reason} {gate.effect !== null && effectText(gate.effect)}{" "}
              <button
                type="button"
                className="link"
                onClick={() =>
                  mathStore(store).show({ command: "math.gate", args: { sample: gate.sample, population: gate.population } })
                }
              >
                Why the gate is here
              </button>
            </p>
          ))}
        </div>
      )}
      {selected.size > 0 && (
        <div className="selection-bar">
          <span>{selected.size === 1 ? "1 sample selected" : `${selected.size.toLocaleString("en-US")} samples selected`}</span>
          <button type="button" className="link" onClick={() => void store.removeSelected()}>
            Remove from workspace
          </button>
        </div>
      )}
      {menu !== null && focus !== null && (
        <PopupMenu x={menu.x} y={menu.y} label="Sample" items={menuItems()} onClose={closeMenu} />
      )}
    </section>
  );
}
