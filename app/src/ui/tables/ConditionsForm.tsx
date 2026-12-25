import { useState } from "react";
import {
  controlFor,
  startConditions,
  toggleBy,
  toggleWithin,
  withinOf,
  type Compare,
  type Conditions,
  type HeldColumn,
} from "../../state/conditions";

const USUAL = "usual";
const NONE = "none";

/**
 * Whether a table has one row per sample or per condition, which plate-map
 * columns make a condition, and the control each is compared with.
 */
export function ConditionsForm({
  conditions,
  columns,
  onlyCounts,
  idle,
  onChange,
  onPlateMap,
  onPositive,
}: {
  conditions: Conditions | undefined;
  /** The plate-map columns of the samples the table covers. */
  columns: readonly HeldColumn[];
  /** The table has nothing but counts and percentages. */
  onlyCounts: boolean;
  idle: boolean;
  onChange: (conditions: Conditions | undefined, label: string) => void;
  onPlateMap: () => void;
  /** Adds the percentage of cells above this percentile of the control, or of its main group. */
  onPositive: (percentile: number, leaveOutTail: boolean) => void;
}) {
  // The column picked to compare by, until its control is picked too.
  const [column, setColumn] = useState<string | null>(null);
  const [percentile, setPercentile] = useState("99");
  const [leaveOutTail, setLeaveOutTail] = useState(false);
  const cut = Number(percentile);
  const empty = columns.length === 0;
  const compare = conditions?.compare;
  const by = conditions?.by ?? [];
  // A column in use stays listed when no sample shown has a value for it.
  const names = [...by.filter((name) => !columns.some((held) => held.name === name)), ...columns.map((held) => held.name)];
  const comparedBy = compare?.column ?? (column !== null && by.includes(column) ? column : null);
  const held = columns.find((other) => other.name === comparedBy)?.values ?? [];
  const values = compare === undefined || held.includes(compare.control) ? held : [compare.control, ...held];
  const change = (patch: Partial<Compare>) => {
    if (conditions !== undefined && compare !== undefined) onChange({ ...conditions, compare: { ...compare, ...patch } }, "Change control");
  };

  return (
    <div className="tables-conditions" role="group" aria-label="Rows of the table">
      <div className="tables-condition-line">
        <label>
          One row per
          <select
            aria-label="One row per"
            value={conditions === undefined ? "sample" : "condition"}
            disabled={!idle || (empty && conditions === undefined)}
            onChange={(event) => {
              setColumn(null);
              if (event.target.value === "sample") onChange(undefined, "One row per sample");
              else onChange(startConditions(columns), "One row per condition");
            }}
          >
            <option value="sample">Sample</option>
            <option value="condition">Condition</option>
          </select>
        </label>
        {empty && (
          <span className="derived-none">
            For one row per condition, first say what the wells hold.{" "}
            <button type="button" className="button quiet" onClick={onPlateMap}>
              Plate map…
            </button>
          </span>
        )}
        {conditions !== undefined && (
          <span className="tables-ticks" role="group" aria-label="Condition">
            {names.map((name) => (
              <label key={name}>
                <input
                  type="checkbox"
                  checked={by.includes(name)}
                  // One is always left: without any there is no condition.
                  disabled={!idle || (by.length === 1 && by[0] === name)}
                  onChange={() => onChange(toggleBy(conditions, name), "Change conditions")}
                />
                {name}
              </label>
            ))}
          </span>
        )}
      </div>
      {conditions !== undefined && (
        <div className="tables-condition-line">
          <label>
            Compare by
            <select
              aria-label="Compare by"
              value={comparedBy ?? ""}
              disabled={!idle}
              onChange={(event) => {
                setColumn(event.target.value === "" ? null : event.target.value);
                if (compare !== undefined) onChange({ by }, "Remove control");
              }}
            >
              <option value="">No control</option>
              {by.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
          </label>
          {comparedBy !== null && (
            <label>
              Control
              <select
                aria-label="Control"
                value={compare?.control ?? ""}
                disabled={!idle}
                onChange={(event) => {
                  const control = event.target.value;
                  if (compare !== undefined) change({ control });
                  else onChange({ by, compare: { column: comparedBy, control, ...(onlyCounts && { counts: true }) } }, "Compare with a control");
                }}
              >
                {compare === undefined && <option value="">Choose…</option>}
                {values.map((value) => (
                  <option key={value} value={value}>
                    {value}
                  </option>
                ))}
              </select>
            </label>
          )}
          {compare !== undefined && (
            <>
              <label>
                Shown as
                <select
                  aria-label="Shown as"
                  value={compare.as ?? "ratio"}
                  disabled={!idle}
                  onChange={(event) => change({ as: event.target.value as Compare["as"] })}
                >
                  <option value="ratio">Ratio</option>
                  <option value="difference">Difference</option>
                </select>
              </label>
              <span className="tables-ticks">
                <label title="How many cells there are, and their percentages, are set against the control's as well">
                  <input
                    type="checkbox"
                    checked={compare.counts === true}
                    disabled={!idle}
                    onChange={(event) => change({ counts: event.target.checked })}
                  />
                  Counts and percentages too
                </label>
              </span>
              {by.length > 1 && (
                <span className="tables-ticks" role="group" aria-label="Control with the same">
                  Control with the same
                  {by
                    .filter((name) => name !== compare.column)
                    .map((name) => (
                      <label key={name}>
                        <input
                          type="checkbox"
                          checked={withinOf(conditions).includes(name)}
                          disabled={!idle}
                          onChange={() => onChange(toggleWithin(conditions, name), "Change control")}
                        />
                        {name}
                      </label>
                    ))}
                </span>
              )}
            </>
          )}
        </div>
      )}
      {conditions !== undefined && compare !== undefined && (
        <div className="tables-condition-line">
          <label>
            Positive above the control&apos;s percentile
            <input
              aria-label="Percentile of the control"
              type="number"
              min={50}
              max={99.99}
              step="any"
              value={percentile}
              onChange={(event) => setPercentile(event.target.value)}
            />
          </label>
          <label title="Some controls have a few very bright cells, and then hardly any cell is positive. With this, the gate begins at the percentile of the control's main group, and those bright cells count as positive in the control too.">
            <input type="checkbox" checked={leaveOutTail} onChange={(event) => setLeaveOutTail(event.target.checked)} />
            Leave out a bright tail of the control
          </label>
          <button
            type="button"
            className="button"
            title="Places a gate on each stain of the table, sample by sample, that begins at this percentile of its control's cells, and shows the percentage in it beside the median. Again after a change: the gates move."
            disabled={!idle || percentile.trim() === "" || !(cut >= 50 && cut < 100)}
            onClick={() => onPositive(cut, leaveOutTail)}
          >
            Add percent positive
          </button>
        </div>
      )}
      {conditions !== undefined && compare !== undefined && (
        <details className="tables-own">
          <summary>Another control for some{Object.keys(compare.controls ?? {}).length > 0 && ` (${Object.keys(compare.controls ?? {}).length})`}</summary>
          <div className="tables-own-list">
            {values
              .filter((value) => value !== compare.control)
              .map((value) => {
                const own = compare.controls?.[value];
                return (
                  <label key={value}>
                    <span>{value}</span>
                    <select
                      aria-label={`Control of ${value}`}
                      value={own === undefined ? USUAL : own === null ? NONE : `= ${own}`}
                      disabled={!idle}
                      onChange={(event) => {
                        const picked = event.target.value;
                        const control = picked === USUAL ? undefined : picked === NONE ? null : picked.slice(2);
                        onChange(controlFor(conditions, value, control), "Change control");
                      }}
                    >
                      <option value={USUAL}>As above</option>
                      <option value={NONE}>None</option>
                      {values
                        .filter((other) => other !== value)
                        .map((other) => (
                          <option key={other} value={`= ${other}`}>
                            {other}
                          </option>
                        ))}
                    </select>
                  </label>
                );
              })}
          </div>
        </details>
      )}
    </div>
  );
}
