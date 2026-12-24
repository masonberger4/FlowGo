import { useEffect, useRef, useState } from "react";
import { errorMessage } from "../../engine/types";
import { cellImagesStore, useCellImagesState, type ImageList } from "../../state/cellImages";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";
import { cellMeasureStore, useCellMeasureState } from "../../state/cellMeasure";
import { CellMeasure } from "./CellMeasure";
import { decodeCell, decodeOutline, ownRange, paintOutline, sharedRanges, toRgba, type CellImage, type Range } from "./cellPixels";
import { useEscape } from "../keys";

const number = (value: number) => value.toLocaleString("en-US");

/** One channel of one cell, drawn pixel for pixel and scaled by CSS. */
function ChannelCanvas({
  image,
  at,
  range,
  gain,
  zoom,
  outline,
}: {
  image: CellImage;
  at: number;
  range: Range | null;
  gain: number;
  zoom: number;
  outline: Uint8Array | undefined;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const context = canvas.current?.getContext("2d");
    const values = image.pixels[at];
    if (!context || values === undefined) return;
    const rgba = toRgba(values, range, gain);
    if (outline?.length === values.length) paintOutline(rgba, outline, image.width);
    context.putImageData(new ImageData(rgba, image.width, image.height), 0, 0);
  }, [image, at, range, gain, outline]);
  return (
    <canvas
      ref={canvas}
      className="cell-channel"
      width={image.width}
      height={image.height}
      style={{ width: image.width * zoom, height: image.height * zoom }}
      title={image.channels[at]?.name}
    />
  );
}

function ownChannelRange(image: CellImage, at: number): Range | null {
  const channel = image.channels[at];
  return channel ? ownRange(channel) : null;
}

type Loaded = { file: string; image: CellImage } | { file: string; problem: string };

/** The images of the page, read one at a time so the first rows show early. */
function usePageImages(folder: string | null, list: ImageList | null): Map<string, Loaded> {
  const store = useStore();
  const [loaded, setLoaded] = useState(new Map<string, Loaded>());
  useEffect(() => {
    setLoaded(new Map());
    if (folder === null || list === null) return;
    let stopped = false;
    void (async () => {
      for (const event of list.events) {
        if (stopped) return;
        let entry: Loaded;
        try {
          entry = { file: event.file, image: decodeCell(await store.host.frame("images.read", { folder, file: event.file })) };
        } catch (error) {
          entry = { file: event.file, problem: errorMessage(error) };
        }
        if (stopped) return;
        setLoaded((before) => new Map(before).set(event.file, entry));
      }
    })();
    return () => {
      stopped = true;
    };
  }, [store, folder, list]);
  return loaded;
}

/** The outlines of the page's cells as they would be measured, by file. */
function usePageOutlines(folder: string | null, list: ImageList | null, channel: string | null, threshold: number | null): Map<string, Uint8Array> {
  const store = useStore();
  const [outlines, setOutlines] = useState(new Map<string, Uint8Array>());
  useEffect(() => {
    setOutlines(new Map());
    if (folder === null || list === null || channel === null || threshold === null) return;
    let stopped = false;
    void (async () => {
      for (const { file } of list.events) {
        if (stopped) return;
        try {
          const inside = decodeOutline(await store.host.frame("images.outline", { folder, file, outline: channel, threshold }));
          if (!stopped) setOutlines((before) => new Map(before).set(file, inside));
        } catch {
          // An image that cannot be read says so in its own place.
        }
      }
    })();
    return () => {
      stopped = true;
    };
  }, [store, folder, list, channel, threshold]);
  return outlines;
}

/** The gallery of a population's cell images, over the workbench. */
export function CellImages() {
  const store = useStore();
  const cells = cellImagesStore(store);
  const state = useCellImagesState(cells);
  const { workspace } = useAppState();
  const [contrast, setContrast] = useState<"page" | "cell">("page");
  const [gain, setGain] = useState(1);
  const [zoom, setZoom] = useState(1);
  const [hidden, setHidden] = useState<Set<number>>(new Set());
  const loaded = usePageImages(state.folder, state.list);
  const panel = cellMeasureStore(store);
  const measuring = useCellMeasureState(panel);
  const check = state.open && measuring.open ? measuring.check : null;
  const outlines = usePageOutlines(state.folder, state.list, check?.outline ?? null, check === null ? null : (measuring.threshold ?? check.threshold));

  // Another workspace has other samples: the gallery starts over.
  useEffect(() => {
    cells.reset();
  }, [cells, workspace.path]);

  useEffect(() => {
    if (!state.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "PageDown") void cells.page(1);
      else if (event.key === "PageUp") void cells.page(-1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [cells, state.open]);
  useEscape(state.open, cells.hide);

  if (!state.open) return null;
  const { list } = state;
  const images = [...loaded.values()].flatMap((entry) => ("image" in entry ? [entry.image] : []));
  const shared = sharedRanges(images);
  const channels = list?.channels ?? [];
  const shown = channels.map((_, at) => at).filter((at) => !hidden.has(at));
  const total = list?.with_images ?? 0;
  const from = total === 0 ? 0 : state.offset + 1;
  const to = Math.min(state.offset + state.pageSize, total);

  return (
    <div className="fj-veil">
      <div className="fj-sheet cells-sheet" role="dialog" aria-modal="true" aria-label="Cell images">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">Cell images</span>
            <h2 title={`${state.sampleName} / ${state.populationName}`}>
              {state.populationName} <span className="cells-of">of {state.sampleName}</span>
            </h2>
          </div>
          {list && (
            <dl className="fj-facts">
              <div>
                <dt>Events</dt>
                <dd>{number(list.population_events)}</dd>
              </div>
              <div>
                <dt>With images</dt>
                <dd>{number(list.with_images)}</dd>
              </div>
            </dl>
          )}
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={cells.hide}>
            <CloseIcon />
          </button>
        </header>

        {state.folder !== null && (
          <div className="cells-bar">
            <span className="cells-folder" title={state.folder ?? ""}>
              {state.folder}
            </span>
            <button type="button" className="button quiet" onClick={() => void cells.choose("folder")}>
              Change folder…
            </button>
            <button type="button" className="button quiet" onClick={() => void cells.choose("zip")}>
              Change zip file…
            </button>
            <button type="button" className="button quiet" aria-expanded={measuring.open} disabled={list === null} onClick={panel.toggle}>
              Measure…
            </button>
            <label>
              Image numbers start at
              <select
                value={state.first === null ? "auto" : String(state.first)}
                onChange={(event) => {
                  const value = event.target.value;
                  void cells.setFirst(value === "auto" ? null : value === "0" ? 0 : 1);
                }}
              >
                <option value="auto">{list && state.first === null ? `${list.first} (${list.numbering === "found" ? "from the images" : "assumed"})` : "Read from the images"}</option>
                <option value="0">0</option>
                <option value="1">1</option>
              </select>
            </label>
            <label>
              Contrast
              <select value={contrast} onChange={(event) => setContrast(event.target.value === "cell" ? "cell" : "page")}>
                <option value="page">Same for the page</option>
                <option value="cell">Each cell its own</option>
              </select>
            </label>
            <label>
              Brightness
              <input type="range" min={1} max={8} step={0.25} value={gain} onChange={(event) => setGain(Number(event.target.value))} />
            </label>
            <label>
              Size
              <select value={zoom} onChange={(event) => setZoom(Number(event.target.value))}>
                <option value={1}>1×</option>
                <option value={2}>2×</option>
                <option value={3}>3×</option>
              </select>
            </label>
          </div>
        )}

        {channels.length > 0 && (
          <div className="cells-channels" role="group" aria-label="Channels shown">
            {channels.map((name, at) => (
              <label key={name + at} className="cells-channel-toggle">
                <input
                  type="checkbox"
                  checked={!hidden.has(at)}
                  onChange={() =>
                    setHidden((before) => {
                      const next = new Set(before);
                      if (next.has(at)) next.delete(at);
                      else next.add(at);
                      return next;
                    })
                  }
                />
                {name}
              </label>
            ))}
          </div>
        )}

        {list && list.numbering === "assumed" && state.first === null && (
          <p className="fj-banner warn cells-note">
            The images do not show whether image numbers start at 0 or 1, so 1 is assumed. Check one cell against its plot, and change it above if it is off by one.
          </p>
        )}
        {list && list.past_end > 0 && (
          <p className="fj-banner warn cells-note">
            {number(list.past_end)} images are numbered past this sample's events: the images or the numbering may be wrong.
          </p>
        )}

        {measuring.open && list !== null && <CellMeasure />}

        <div className="cells-grid" aria-busy={state.loading}>
          {state.folder === null ? (
            <div className="cells-choose">
              <p>Where are the cell images of {state.sampleName}? A zip file is read as it is, without unpacking it.</p>
              <button type="button" className="button" onClick={() => void cells.choose("folder")}>
                Choose a folder…
              </button>
              <button type="button" className="button" onClick={() => void cells.choose("zip")}>
                Choose a zip file…
              </button>
            </div>
          ) : state.problem !== null ? (
            <p className="cells-empty">{state.problem}</p>
          ) : state.loading && list === null ? (
            <p className="cells-empty">
              <span className="spinner" /> Finding the images…
            </p>
          ) : list && list.events.length === 0 ? (
            <p className="cells-empty">No event of {state.populationName} has an image here.</p>
          ) : (
            list?.events.map((event) => {
              const entry = loaded.get(event.file);
              return (
                <figure key={event.file} className="cell-card">
                  <figcaption title={event.file}>Event {number(event.row + 1)}</figcaption>
                  <div className="cell-strip">
                    {entry === undefined ? (
                      <span className="spinner" />
                    ) : "problem" in entry ? (
                      <span className="cells-problem" title={entry.problem}>
                        Could not be read
                      </span>
                    ) : (
                      shown.map((at) => (
                        <ChannelCanvas
                          key={at}
                          image={entry.image}
                          at={at}
                          zoom={zoom}
                          gain={gain}
                          outline={outlines.get(event.file)}
                          range={contrast === "page" ? (shared[at] ?? null) : ownChannelRange(entry.image, at)}
                        />
                      ))
                    )}
                  </div>
                </figure>
              );
            })
          )}
        </div>

        <footer className="fj-foot">
          <span className="cells-count">{total === 0 ? "No cells" : `Cells ${number(from)} to ${number(to)} of ${number(total)}`}</span>
          <label>
            Per page
            <select value={state.pageSize} onChange={(event) => void cells.setPageSize(Number(event.target.value))}>
              {[12, 24, 48, 96].map((size) => (
                <option key={size} value={size}>
                  {size}
                </option>
              ))}
            </select>
          </label>
          <span className="cells-spacer" />
          <button type="button" className="button" disabled={state.offset === 0 || state.loading} onClick={() => void cells.page(-1)}>
            Previous
          </button>
          <button type="button" className="button" disabled={to >= total || state.loading} onClick={() => void cells.page(1)}>
            Next
          </button>
        </footer>
      </div>
    </div>
  );
}
