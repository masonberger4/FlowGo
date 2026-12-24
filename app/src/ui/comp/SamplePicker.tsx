import { useEffect, useMemo, useRef, useState } from "react";
import type { SampleRow } from "../../engine/types";
import { CloseIcon, SearchIcon } from "../icons";
import { filterSamples, labelLine, labelLines } from "../samples";
import { useEscape } from "../keys";

/** The most rows the list draws. A longer workspace is narrowed by typing. */
const SHOWN = 400;

/** A dialog that lists the samples that are not controls yet, to pick some of them. */
export function SamplePicker({
  samples,
  taken,
  onAdd,
  onClose,
}: {
  samples: readonly SampleRow[];
  taken: ReadonlySet<number>;
  onAdd: (ids: number[]) => void;
  onClose: () => void;
}) {
  const [filter, setFilter] = useState("");
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const input = useRef<HTMLInputElement>(null);

  const free = useMemo(() => samples.filter((sample) => !taken.has(sample.id)), [samples, taken]);
  const rows = useMemo(() => filterSamples(free, filter), [free, filter]);

  useEffect(() => {
    input.current?.focus();
  }, []);
  useEscape(true, onClose);

  const toggle = (id: number) => {
    const next = new Set(picked);
    if (!next.delete(id)) next.add(id);
    setPicked(next);
  };

  const add = () => {
    // In the order of the list, whatever order they were ticked in.
    onAdd(free.filter((sample) => picked.has(sample.id)).map((sample) => sample.id));
    onClose();
  };

  return (
    <div className="comp-veil" onPointerDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className="comp-dialog" role="dialog" aria-modal="true" aria-label="Add control samples">
        <div className="comp-dialog-head">
          <h2>Add control samples</h2>
          <button type="button" className="icon-button" aria-label="Close" onClick={onClose}>
            <CloseIcon />
          </button>
        </div>
        <label className="filter">
          <SearchIcon />
          <input
            ref={input}
            value={filter}
            placeholder="Filter by name, well or plate"
            aria-label="Filter the samples"
            onChange={(event) => setFilter(event.target.value)}
          />
        </label>
        <div className="comp-pick-list" role="group" aria-label="Samples">
          {rows.length === 0 ? (
            <p className="comp-pick-empty">
              {free.length === 0 ? "Every sample of the workspace is a control already." : "No sample matches."}
            </p>
          ) : (
            rows.slice(0, SHOWN).map((sample) => (
              <label key={sample.id} className={`comp-pick-row${sample.labels === undefined ? "" : " labelled"}`}>
                <input type="checkbox" checked={picked.has(sample.id)} onChange={() => toggle(sample.id)} />
                <span className="clip" title={[sample.path, ...labelLines(sample)].join("\n")}>
                  {sample.name}
                  {sample.labels !== undefined && <span className="sample-labels">{labelLine(sample)}</span>}
                </span>
                <span className="comp-pick-well">{sample.well ?? ""}</span>
                <span className="comp-pick-events tabular">{sample.events.toLocaleString("en-US")}</span>
              </label>
            ))
          )}
          {rows.length > SHOWN && (
            <p className="comp-pick-empty">
              Showing the first {SHOWN} of {rows.length.toLocaleString("en-US")}. Type in the filter to narrow the list.
            </p>
          )}
        </div>
        <div className="comp-dialog-foot">
          <span>{picked.size === 0 ? "Tick the samples that are controls." : `${picked.size} ticked`}</span>
          <button type="button" className="button" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="button primary" disabled={picked.size === 0} onClick={add}>
            {picked.size <= 1 ? "Add control" : `Add ${picked.size} controls`}
          </button>
        </div>
      </div>
    </div>
  );
}
