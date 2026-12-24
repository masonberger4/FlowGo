import { useMemo, useState } from "react";
import { type CompState, type CompStore, fromCells, mapEntries, mapSource } from "../../state/comp";
import { groupStore, useGroupState } from "../../state/groups";
import { useAppState } from "../../state/store";
import { plateSources } from "../heatmap/plate";
import { WarningIcon } from "../icons";

const count = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** The choices of samples a matrix can be for: all, those selected in the list, each plate and each group. */
export function TargetOptions({ comp }: { comp: CompStore }) {
  const { samples, selected } = useAppState();
  const { groups } = useGroupState(groupStore(comp.main));
  const sources = useMemo(() => plateSources(samples, groups), [samples, groups]);
  const chosen = samples.filter((sample) => selected.has(sample.id)).length;
  return (
    <>
      <option value="all">All {count(samples.length, "sample", "samples")} of the workspace</option>
      <option value="selected" disabled={chosen === 0}>
        {chosen === 0 ? "The samples selected in the list (none)" : `The ${count(chosen, "sample", "samples")} selected in the list`}
      </option>
      {sources
        .filter((source) => source.key !== "all")
        .map((source) => (
          <option key={source.key} value={source.key} disabled={source.samples.length === 0}>
            {source.label} ({count(source.samples.length, "sample", "samples")})
          </option>
        ))}
    </>
  );
}

/** The top of the controls panel: the plate being unmixed, and where its controls come from. */
export function PlatePanel({ comp, state }: { comp: CompStore; state: CompState }) {
  const { scope, source, maps, notes, working } = state;
  const [deleting, setDeleting] = useState<string | null>(null);
  // Nothing is stored by a proposal, so a second choice need not wait for the first.
  const busy = working !== null && working !== "propose";
  const map = maps.find((row) => mapSource(row.name) === source);
  return (
    <div className="comp-plate">
      <label className="comp-plate-field">
        <span>Samples to unmix</span>
        <select value={scope} disabled={busy} onChange={(event) => void comp.setScope(event.target.value)}>
          <TargetOptions comp={comp} />
        </select>
      </label>
      <label className="comp-plate-field">
        <span>Take controls from</span>
        <select
          value={source}
          disabled={busy}
          onChange={(event) => {
            setDeleting(null);
            void comp.takeControls(event.target.value);
          }}
        >
          <option value="">The list below, picked by hand</option>
          <option value="names">The samples' names</option>
          <option value="cells">What the cells show</option>
          {scope !== "all" && <option value="cells-all">What the cells show, among all samples</option>}
          {maps.length > 0 && (
            <optgroup label="Control maps">
              {maps.map((row) => (
                <option key={row.name} value={mapSource(row.name)}>
                  {row.name} ({count(row.entries.length, "well", "wells")})
                </option>
              ))}
            </optgroup>
          )}
        </select>
      </label>
      {map !== undefined && (
        <p className="comp-plate-map">
          {deleting === map.name ? (
            <>
              <span>Delete the control map {map.name}? Undo does not bring it back.</span>
              <button
                type="button"
                className="link"
                onClick={() => {
                  setDeleting(null);
                  void comp.removeMap(map.name);
                }}
              >
                Delete it
              </button>
              <button type="button" className="link" onClick={() => setDeleting(null)}>
                Keep it
              </button>
            </>
          ) : (
            <button type="button" className="link" disabled={busy} onClick={() => setDeleting(map.name)}>
              Delete this control map…
            </button>
          )}
        </p>
      )}
      {working === "propose" && fromCells(source) && (
        <p className="comp-found-line" role="status">
          Looking at the cells. This takes some seconds.
        </p>
      )}
      {notes.map((note) => (
        <p className="comp-found-line note" key={note}>
          <WarningIcon />
          <span>{note}</span>
        </p>
      ))}
    </div>
  );
}

/** Keeps the controls of the list as a control map, for the next plate with the same layout. */
export function MapSaver({ comp, state }: { comp: CompStore; state: CompState }) {
  const { samples } = useAppState();
  const [name, setName] = useState<string | null>(null);
  const { controls, maps, source, working } = state;
  const busy = working !== null;
  if (name === null) {
    return (
      <button
        type="button"
        className="button"
        title="Keep which wells are controls, to use them again on the next plate"
        disabled={busy}
        // A map that was changed is most often kept under its own name.
        onClick={() => setName(maps.find((row) => mapSource(row.name) === source)?.name ?? "")}
      >
        Keep as control map…
      </button>
    );
  }
  const { entries, left } = mapEntries(controls, samples, new Set(comp.scoped()));
  const title = name.trim();
  const replaces = maps.some((row) => row.name.toLowerCase() === title.toLowerCase());
  const blocked = busy || title === "" || entries.length === 0;
  const save = async () => {
    if (!blocked && (await comp.saveMap(title))) setName(null);
  };
  return (
    <form
      className="comp-map-form"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <input
        autoFocus
        aria-label="Name of the control map"
        placeholder="Name of the control map"
        value={name}
        onChange={(event) => setName(event.target.value)}
      />
      <button type="submit" className="button" disabled={blocked}>
        {replaces ? "Replace" : "Keep"}
      </button>
      <button type="button" className="button quiet" onClick={() => setName(null)}>
        Cancel
      </button>
      <small>
        {entries.length === 0
          ? "None of these controls is a well of the samples to unmix, so there is nothing to keep."
          : `${count(entries.length, "well", "wells")} with ${entries.length === 1 ? "its use and stain" : "their uses and stains"}, kept on this computer.`}
        {entries.length > 0 &&
          left > 0 &&
          ` ${count(left, "control has no well or is", "controls have no well or are")} not among the samples to unmix, so not in the map.`}
      </small>
    </form>
  );
}
