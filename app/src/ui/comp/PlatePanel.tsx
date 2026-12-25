import { useMemo, useState } from "react";
import {
  type CompState,
  type CompStore,
  fromCells,
  mapEntries,
  mapSource,
  PLATE_MAP,
  type TakenFromMap,
} from "../../state/comp";
import type { AskedStain } from "../../engine/types";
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

/** What the plate map gave for one use, in a line. */
function Taken({ row }: { row: TakenFromMap }) {
  const texts = row.says.slice(0, 4).map(([text, wells]) => (row.says.length === 1 ? text : `${text} (${wells})`));
  const more = row.says.length - texts.length;
  return (
    <li>
      <strong>{row.stain ?? "Unstained"}</strong>: {count(row.wells, "well", "wells")}
      {row.elsewhere > 0 && (row.elsewhere === row.wells ? ", all on other plates" : `, ${row.elsewhere} on other plates`)}
      {texts.join() !== (row.stain ?? "Unstained") && (
        <small>
          {texts.join(", ")}
          {more > 0 && ` and ${count(more, "other", "others")}`}
        </small>
      )}
    </li>
  );
}

const STAIN = "stain";

/** Asks what a text of the plate map means. */
function AskStain({ asked, busy, answer }: { asked: AskedStain; busy: boolean; answer: (meaning: string) => void }) {
  const [stain, setStain] = useState<string | null>(null);
  const left = asked.samples - asked.wells.length;
  return (
    <form
      className="comp-ask"
      onSubmit={(event) => {
        event.preventDefault();
        if (stain !== null && stain.trim() !== "") answer(stain.trim());
      }}
    >
      <span>
        <strong>{asked.text}</strong>
        <small>
          {asked.wells.join(", ")}
          {left > 0 && ` and ${left} more`}
        </small>
      </span>
      <select
        aria-label={`Meaning of ${asked.text}`}
        value={stain === null ? "" : STAIN}
        disabled={busy}
        onChange={(event) => {
          if (event.target.value === STAIN) setStain("");
          else answer(event.target.value);
        }}
      >
        <option value="" disabled>
          What is it?
        </option>
        <option value="unstained">Unstained</option>
        <option value="Live/Dead">Live/dead dye only</option>
        <option value={STAIN}>One stain…</option>
        <option value="not a control">Not a control</option>
      </select>
      {stain !== null && (
        <span className="comp-ask-name">
          <input
            autoFocus
            aria-label={`Stain of ${asked.text}`}
            list="comp-stain-names"
            placeholder="Stain name, such as PE"
            value={stain}
            onChange={(event) => setStain(event.target.value)}
          />
          <button type="submit" className="button" disabled={busy || stain.trim() === ""}>
            Set
          </button>
        </span>
      )}
    </form>
  );
}

/** What the plate map gave: a line per stain, the texts to ask about, and the answers given. */
function FromPlateMap({ comp, state, busy }: { comp: CompStore; state: CompState; busy: boolean }) {
  const { taken, unread, answers } = state;
  const given = Object.entries(answers);
  return (
    <div className="comp-from-map">
      {taken.length > 0 && (
        <>
          <p>The plate map gives these controls. Check them, then build.</p>
          <ul>
            {taken.map((row) => (
              <Taken key={row.stain ?? ""} row={row} />
            ))}
          </ul>
        </>
      )}
      {unread.length > 0 && (
        <>
          <p>FlowGo cannot tell what these mean. Until you say, their wells are not used as controls.</p>
          {unread.map((asked) => (
            <AskStain
              key={asked.text}
              asked={asked}
              busy={busy}
              answer={(meaning) => void comp.answerStain(asked.text, meaning)}
            />
          ))}
        </>
      )}
      {given.map(([text, meaning]) => (
        <p className="comp-answer" key={text}>
          <span>
            {text}: {meaning === "Live/Dead" ? "live/dead dye only" : meaning}
          </span>
          <button type="button" className="link" disabled={busy} onClick={() => void comp.answerStain(text, null)}>
            Change
          </button>
        </p>
      ))}
    </div>
  );
}

/** The top of the controls panel: the plate being unmixed, and where its controls come from. */
export function PlatePanel({ comp, state }: { comp: CompStore; state: CompState }) {
  const { scope, source, maps, notes, working } = state;
  const [deleting, setDeleting] = useState<string | null>(null);
  // Nothing is stored by a proposal, so a second choice need not wait for the first.
  const busy = working !== null && working !== "propose";
  const { samples } = useAppState();
  const labelled = samples.some((sample) => Object.keys(sample.labels ?? {}).length > 0);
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
          {(labelled || source === PLATE_MAP) && <option value={PLATE_MAP}>The plate map</option>}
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
      {source === PLATE_MAP && <FromPlateMap comp={comp} state={state} busy={busy} />}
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
