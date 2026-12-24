import "../styles/platemap.css";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { groupStore, useGroupState } from "../state/groups";
import { keywordsStore } from "../state/keywords";
import { plateMapStore } from "../state/platemap";
import { mathStore } from "../state/math";
import { farText, useShares } from "../state/shares";
import { useAppState, useStore } from "../state/store";
import { applyTargets, formatCount, formatPercent } from "./gateTree";
import { type GroupsForm, GroupsPanel } from "./groups/GroupsPanel";
import { SearchIcon, WarningIcon } from "./icons";
import { type PopupItem, PopupMenu } from "./PopupMenu";
import { filterSamples, labelLine, labelLines, type Sort, type SortKey, sortSamples, visibleRange } from "./samples";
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
  const columns = useMemo<Column[]>(() => {
    if (path === null || picked === null) return COLUMNS;
    const where = path.join(" / ");
    const back = "Click All events in the gating tree to see the samples' events again.";
    return [
      ...COLUMNS.slice(0, 2),
      { key: "percent", label: `${picked} %`, className: "col-percent", title: `${where}: percent of its parent. ${back}` },
      { key: "count", label: "Count", className: "col-count", title: `${where}: events in it. ${back}` },
    ];
  }, [path, picked]);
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
  const rows = useMemo(() => {
    const listed = members === null ? samples : samples.filter((sample) => members.has(sample.id));
    return sortSamples(filterSamples(listed, filter), sorted, shares);
  }, [samples, members, filter, sorted, shares]);
  // Every row has the second line once a sample here holds something, so that rows stay equally high.
  const labelled = useMemo(() => rows.some((row) => row.labels !== undefined), [rows]);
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
    store.select(next, "one", order);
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
      <div className={`sample-columns${picked === null ? "" : " shares"}`} role="row">
        {columns.map((column) => (
          <button
            key={column.key}
            type="button"
            className={`column ${column.className}`}
            title={column.title}
            aria-sort={sorted.key !== column.key ? "none" : sorted.descending ? "descending" : "ascending"}
            onClick={() => header(column.key)}
          >
            <span className="clip">{column.label}</span>
            {sorted.key === column.key && <span className="sort-arrow">{sorted.descending ? "↓" : "↑"}</span>}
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
            <p>{members !== null && filter === "" ? "This group has no samples." : `No sample in ${workspace.name} matches this filter.`}</p>
          </div>
        ) : (
          <div className="sample-rows" style={{ height: rows.length * ROW_HEIGHT }}>
            {rows.slice(first, last).map((row, offset) => (
              <div
                key={row.id}
                role="option"
                aria-selected={selected.has(row.id)}
                className={`sample-row${labelled ? " labelled" : ""}${picked === null ? "" : " shares"}${selected.has(row.id) ? " selected" : ""}${focus === row.id ? " focus" : ""}`}
                style={{ top: (first + offset) * ROW_HEIGHT, height: ROW_HEIGHT }}
                title={[row.missing ? `The file is no longer at ${row.path}` : row.path, ...labelLines(row)].join("\n")}
                onClick={(event) =>
                  store.select(row.id, event.shiftKey ? "range" : event.ctrlKey || event.metaKey ? "toggle" : "one", order)
                }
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
                </span>
                <span className="col-well">{row.well ?? ""}</span>
                {picked === null ? (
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
                {labelled && <span className="sample-labels">{labelLine(row)}</span>}
              </div>
            ))}
          </div>
        )}
      </div>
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
