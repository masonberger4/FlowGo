import { type CSSProperties, useEffect, useMemo, useRef, useState } from "react";
import "../styles/panels.css";
import { errorMessage, type ScaleRow, type StatName } from "../engine/types";
import type { MathRequest } from "../state/math";
import { useAppState, useStore } from "../state/store";
import { formatCount, formatPercent, pathLabel } from "./gateTree";
import { ChevronIcon, CloseIcon, SearchIcon, WarningIcon } from "./icons";
import { CopyIcon } from "./panelIcons";
import {
  chosenParameters,
  formatStat,
  PARAMETER_STATS,
  parameterDetail,
  parameterTitle,
  readStatistics,
  type Statistics,
  statisticsText,
  statRequests,
  toggleParameter,
} from "./statistics";
import { useEscape } from "./keys";
import { MathNumber } from "./math/MathNumber";

const STORED = "flowgo.statistics.parameters";

/** The parameters chosen the last time, by name. They are a preference of this computer, not part of a workspace. */
function recall(): string[] {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(STORED) ?? "[]");
    return Array.isArray(stored) ? stored.filter((name): name is string => typeof name === "string") : [];
  } catch {
    return [];
  }
}

function remember(chosen: readonly string[]): void {
  try {
    window.localStorage.setItem(STORED, JSON.stringify(chosen));
  } catch {
    // Without storage the choice lasts as long as the window.
  }
}

/**
 * The statistics of the picked population of the sample in focus: its
 * count and frequencies, and the median, mean and spread of each chosen
 * parameter. The engine computes them; nothing is stored in the workspace.
 */
export function StatsPanel() {
  const store = useStore();
  const { focus, tree, picked, samples } = useAppState();
  const [parameters, setParameters] = useState<{ sample: number; rows: ScaleRow[] } | null>(null);
  const [chosen, setChosen] = useState<readonly string[]>(recall);
  const [answer, setAnswer] = useState<{ key: string; statistics: Statistics } | null>(null);
  const [failure, setFailure] = useState<{ key: string; message: string } | null>(null);

  const sample = samples.find((row) => row.id === focus) ?? null;
  const current = focus !== null && tree !== null && tree.sample === focus;
  const populations = current ? tree.populations : [];
  const population = picked === null ? null : (populations.find((row) => row.id === picked) ?? null);
  // A population the sample cannot evaluate has no statistics, and says why.
  const problem = population?.problem ?? (current ? tree.problem : undefined);
  const rows = parameters !== null && parameters.sample === focus ? parameters.rows : null;
  const shown = useMemo(() => chosenParameters(rows ?? [], chosen), [rows, chosen]);
  const indexes = shown.map((parameter) => parameter.index).join(",");
  const ready = current && rows !== null && (picked === null || population !== null) && problem === undefined;
  const revision = tree?.revision ?? 0;
  const key = ready ? `${focus}:${revision}:${picked ?? "all"}:${indexes}` : null;

  // The parameters of the sample in focus.
  useEffect(() => {
    if (focus === null) return;
    let stale = false;
    store.host
      .call<ScaleRow[]>("scales.list", { sample: focus })
      .then((list) => {
        if (!stale) setParameters({ sample: focus, rows: list });
      })
      .catch(() => {
        if (!stale) setParameters({ sample: focus, rows: [] });
      });
    return () => {
      stale = true;
    };
  }, [store, focus]);

  // The statistics, asked again whenever the sample, the gates, the population or the choice changes.
  useEffect(() => {
    if (key === null || focus === null) return;
    let stale = false;
    const wanted = indexes === "" ? [] : indexes.split(",").map(Number);
    // A short wait, so that stepping quickly through samples asks once.
    const timer = window.setTimeout(() => {
      store.host
        .call<{ values: (number | null)[] }>("stats.compute", { sample: focus, requests: statRequests(picked, wanted) })
        .then((reply) => {
          if (stale) return;
          setAnswer({ key, statistics: readStatistics(wanted, reply.values) });
          setFailure(null);
        })
        .catch((error: unknown) => {
          if (!stale) setFailure({ key, message: errorMessage(error) });
        });
    }, 40);
    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [store, key, focus, picked, indexes]);

  const choose = (next: readonly string[]) => {
    setChosen(next);
    remember(next);
  };

  const statistics = answer?.statistics ?? null;
  const fresh = answer !== null && answer.key === key;
  const failed = failure !== null && failure.key === key ? failure.message : null;
  const path = pathLabel(populations, population?.id ?? null);
  const parent = population === null ? null : (populations.find((row) => row.id === population.parent) ?? null);
  const grandparent = parent === null ? null : (populations.find((row) => row.id === parent.parent) ?? null);

  /** Opens the math of one number shown, once the numbers are those of the population picked. */
  const math = (stat: StatName, parameter?: number): MathRequest | null =>
    fresh ? { command: "math.stat", args: { sample: focus, population: picked, stat, parameter } } : null;

  /** Opens the detectors, the matrix and the solve behind the event in the middle of the population. */
  const oneEvent = (parameter: number): MathRequest | null =>
    fresh ? { command: "math.event", args: { sample: focus, population: picked, parameter } } : null;

  const copy = () => {
    if (statistics === null || !fresh || sample === null) return;
    const text = statisticsText(sample.name, path, statistics, rows ?? []);
    navigator.clipboard.writeText(text).then(
      () => store.toast("info", "Copied the statistics. Paste them into a spreadsheet."),
      (error: unknown) => store.toast("error", `The statistics could not be copied. ${errorMessage(error)}`),
    );
  };

  return (
    <section className="inspector-panel statistics" aria-label="Statistics">
      <header className="inspector-head">
        <h2>Statistics</h2>
        <span className="inspector-sub clip" title={focus === null ? undefined : path}>
          {focus === null ? "" : path}
        </span>
        <div className="inspector-tools">
          <button
            type="button"
            className="icon-button"
            title="Copy these statistics"
            aria-label="Copy these statistics"
            disabled={statistics === null || !fresh}
            onClick={copy}
          >
            <CopyIcon />
          </button>
        </div>
      </header>

      {focus === null ? (
        <div className="inspector-empty">
          <p className="empty-title">No sample in focus</p>
          <p>Click a sample, then a population in the gating tree.</p>
        </div>
      ) : problem !== undefined ? (
        <div className="inspector-empty">
          <p className="empty-title">No statistics for this population</p>
          <p>{problem}</p>
        </div>
      ) : (
        <div className={`stats-scroll${fresh ? "" : " stale"}`} aria-busy={!fresh}>
          {failed !== null && (
            <p className="inspector-note" role="alert">
              <WarningIcon />
              <span>{failed}</span>
            </p>
          )}
          <div className="stat-summary">
            <div className="stat-count">
              <span className="stat-count-value" data-stat="count">
                <MathNumber request={math("count")}>{formatCount(statistics?.count)}</MathNumber>
              </span>
              <span className="stat-of">events</span>
            </div>
            <dl className="stat-shares">
              <Share
                stat="freq_parent"
                label="Of parent"
                of={population === null ? "" : (parent?.name ?? "All events")}
                percent={statistics?.ofParent ?? null}
                math={math("freq_parent")}
              />
              <Share
                stat="freq_grandparent"
                label="Of grandparent"
                of={parent === null ? "" : (grandparent?.name ?? "All events")}
                percent={statistics?.ofGrandparent ?? null}
                math={math("freq_grandparent")}
              />
              <Share
                stat="freq_total"
                label="Of total"
                of=""
                percent={statistics?.ofTotal ?? null}
                math={math("freq_total")}
              />
            </dl>
          </div>
          <p className="stats-math-hint">Click a number to see its math.</p>

          <div className="stats-bar">
            <h3>Parameters</h3>
            <ParameterPicker rows={rows ?? []} chosen={chosen} onChoose={choose} />
          </div>

          {shown.length === 0 ? (
            <p className="stats-hint">
              {rows !== null && rows.length === 0
                ? "This sample has no parameters."
                : "Choose parameters to see their median, mean, geometric mean, SD and CV in this population."}
            </p>
          ) : (
            <ul className="stat-cards">
              {shown.map((parameter) => {
                const values = statistics?.parameters.find((row) => row.parameter === parameter.index)?.values;
                const detail = parameterDetail(parameter);
                return (
                  <li key={parameter.name} className="stat-card" data-parameter={parameter.name}>
                    <div className="stat-card-head">
                      <span className="stat-card-title clip">{parameterTitle(parameter)}</span>
                      {detail !== "" && <span className="stat-card-detail clip">{detail}</span>}
                      <button
                        type="button"
                        className="icon-button"
                        title="Take this parameter out"
                        aria-label={`Take ${parameterTitle(parameter)} out`}
                        onClick={() => choose(toggleParameter(chosen, parameter.name))}
                      >
                        <CloseIcon />
                      </button>
                    </div>
                    <dl className="stat-grid">
                      {PARAMETER_STATS.map((stat, column) => {
                        const value = values?.[column] ?? null;
                        return (
                          <div key={stat.stat} className="stat-cell">
                            <dt title={stat.name}>{stat.label}</dt>
                            <dd data-stat={stat.stat} title={value === null ? undefined : String(value)}>
                              <MathNumber request={math(stat.stat, parameter.index)}>
                                {stat.percent ? formatPercent(value) : formatStat(value)}
                                {stat.percent && value !== null && <span className="unit">%</span>}
                              </MathNumber>
                            </dd>
                          </div>
                        );
                      })}
                    </dl>
                    {parameter.from_matrix && (statistics?.count ?? 0) > 0 && (
                      <p className="stat-card-event">
                        <MathNumber request={oneEvent(parameter.index)}>See the math of one event</MathNumber>
                      </p>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}

/** One frequency of the population: what it is a share of, the percentage, and a bar. */
function Share({
  stat,
  label,
  of,
  percent,
  math,
}: {
  stat: string;
  label: string;
  of: string;
  percent: number | null;
  math: MathRequest | null;
}) {
  return (
    <div className="stat-share">
      <dt>
        <span>{label}</span>
        {of !== "" && (
          <span className="stat-of clip" title={of}>
            {of}
          </span>
        )}
      </dt>
      <dd data-stat={stat} title={percent === null ? undefined : String(percent)}>
        <MathNumber request={math}>
          {formatPercent(percent)}
          {percent !== null && <span className="unit">%</span>}
        </MathNumber>
      </dd>
      <span className="share-track">
        <span className="share" style={{ width: `${Math.max(0, Math.min(100, percent ?? 0))}%` }} />
      </span>
    </div>
  );
}

/** The button that opens the list of a sample's parameters, each with a tick. */
function ParameterPicker({
  rows,
  chosen,
  onChoose,
}: {
  rows: readonly ScaleRow[];
  chosen: readonly string[];
  onChoose: (next: readonly string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  // The list is placed on the window, not in the panel, which would cut it off.
  const [place, setPlace] = useState<CSSProperties>({});
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (event: Event) => {
      if (event.type === "resize" || !root.current?.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener("pointerdown", close);
    window.addEventListener("wheel", close);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("wheel", close);
      window.removeEventListener("resize", close);
    };
  }, [open]);
  useEscape(open, () => setOpen(false), true);

  const toggle = () => {
    const box = root.current?.getBoundingClientRect();
    if (!open && box !== undefined) {
      const below = window.innerHeight - box.bottom;
      const right = Math.max(4, window.innerWidth - box.right);
      // Under the button when there is room, over it otherwise.
      setPlace(
        below >= 280 || below >= box.top
          ? { left: "auto", right, top: box.bottom + 4, maxHeight: below - 12 }
          : { left: "auto", right, top: "auto", bottom: below + box.height + 4, maxHeight: box.top - 12 },
      );
    }
    setFilter("");
    setOpen(!open);
  };

  const here = chosenParameters(rows, chosen);
  const needle = filter.trim().toLowerCase();
  const listed = rows.filter(
    (row) => needle === "" || row.name.toLowerCase().includes(needle) || (row.label ?? "").toLowerCase().includes(needle),
  );
  const elsewhere = chosen.filter((name) => !rows.some((row) => row.name === name));

  return (
    <div className="menu parameter-picker" ref={root}>
      <button
        type="button"
        className="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={rows.length === 0}
        onClick={toggle}
      >
        <span>{here.length === 0 ? "Choose" : `${here.length} of ${rows.length}`}</span>
        <ChevronIcon />
      </button>
      {open && (
        <div className="menu-list picker-list" role="dialog" aria-label="Parameters to show statistics for" style={place}>
          {rows.length > 8 && (
            <label className="filter picker-filter">
              <SearchIcon />
              <input
                type="search"
                placeholder="Find a parameter"
                aria-label="Find a parameter"
                value={filter}
                autoFocus
                onChange={(event) => setFilter(event.currentTarget.value)}
              />
            </label>
          )}
          <div className="picker-all">
            <button
              type="button"
              className="link"
              onClick={() => onChoose([...elsewhere, ...rows.map((row) => row.name)])}
            >
              All
            </button>
            <button type="button" className="link" onClick={() => onChoose([])}>
              None
            </button>
          </div>
          <ul className="picker-rows">
            {listed.map((row) => (
              <li key={row.index}>
                <label className="picker-row">
                  <input
                    type="checkbox"
                    checked={chosen.includes(row.name)}
                    onChange={() => onChoose(toggleParameter(chosen, row.name))}
                  />
                  <span className="clip">{parameterTitle(row)}</span>
                  <span className="picker-detail clip">{parameterDetail(row)}</span>
                </label>
              </li>
            ))}
            {listed.length === 0 && <li className="picker-none">No parameter matches.</li>}
          </ul>
        </div>
      )}
    </div>
  );
}
