// One small plot among many. It asks the engine for its events only once it
// is scrolled near, keeps its counts, and has a canvas only while it is
// near, so a plate of a thousand samples holds the pictures of one screen.

import { type CSSProperties, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { PlotFrame } from "../engine/frame";
import { errorMessage } from "../engine/types";
import { type OverlayView, paintGates } from "./gatePaint";
import { type HistogramY, paintPlot, type PlotKind, plotRect } from "./paint";
import { gateLabels, prepare, readGateTheme, readTheme, useThemeName } from "./PlotSurface";
import { type PlotGate, percentText } from "./shapes";

export interface TileContent {
  frame: PlotFrame;
  gates: PlotGate[];
}

// A plate asks for hundreds of answers. A few at a time leaves the engine
// free for what the person does meanwhile.
const AT_ONCE = 4;
let running = 0;
const waiting: (() => void)[] = [];

async function inTurn<T>(work: () => Promise<T>): Promise<T> {
  if (running >= AT_ONCE) await new Promise<void>((resolve) => waiting.push(resolve));
  else running++;
  try {
    return await work();
  } finally {
    // The place goes straight to the next in line.
    const next = waiting.shift();
    if (next === undefined) running--;
    else next();
  }
}

export interface PlotTileProps {
  /** Names everything the content depends on: another one is asked for when it changes. */
  request: string;
  /** Null for a tile that has nothing to plot, which `note` explains. */
  load: (() => Promise<TileContent>) | null;
  note?: string;
  kind: PlotKind;
  histogramY: HistogramY;
  /** Of the plot, in CSS pixels. */
  width: number;
  height: number;
  compact?: boolean;
  /** Too small for a heading, a percent or a sentence: the plot alone. */
  tiny?: boolean;
  /** Far from the others. */
  odd?: boolean;
  caption: string;
  detail?: (content: TileContent | null) => string;
  /** The whole of what a short caption stands for. */
  title: string;
  /** It is the sample or step the single plot shows. */
  current?: boolean;
  style?: CSSProperties;
  onOpen: () => void;
  /** An answer came, and no other is on its way. */
  onQuiet?: () => void;
}

type Loaded = { request: string; content: TileContent | null; problem: string | null };

export function PlotTile(props: PlotTileProps) {
  const { request, load, note, kind, histogramY, width, height, compact = false, tiny = false, odd = false, current = false, onQuiet } = props;
  const box = useRef<HTMLButtonElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [near, setNear] = useState(false);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const themeName = useThemeName();

  useEffect(() => {
    const element = box.current;
    if (element === null) return;
    const observer = new IntersectionObserver((entries) => setNear(entries[entries.length - 1]?.isIntersecting ?? false), {
      root: element.closest(".plot-tiles"),
      rootMargin: "200px",
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // Coming back to the tiles finds the one that was opened.
  useEffect(() => {
    if (current) box.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [current]);

  // Kept outside the effect, which runs again only for another request.
  const latest = useRef({ load, onQuiet });
  latest.current = { load, onQuiet };
  const settled = loaded?.request === request;
  const plots = load !== null;
  useEffect(() => {
    if (!near || settled || !plots) return;
    let stale = false;
    void inTurn(async () => {
      if (stale) return;
      try {
        const content = (await latest.current.load?.()) ?? null;
        if (!stale) setLoaded({ request, content, problem: null });
      } catch (error) {
        if (!stale) setLoaded({ request, content: null, problem: errorMessage(error) });
      }
    }).then(() => {
      if (running === 0) latest.current.onQuiet?.();
    });
    return () => {
      stale = true;
    };
  }, [near, settled, plots, request]);

  // Until the next answer comes the last picture stays.
  const content = plots ? (loaded?.content ?? null) : null;
  const problem = plots ? (settled ? (loaded?.problem ?? null) : null) : (note ?? null);
  const drawn = near && content !== null;

  useLayoutEffect(() => {
    const element = canvas.current;
    if (element === null || content === null || !drawn) return;
    const context = prepare(element, width, height);
    if (context === null) return;
    const { frame, gates } = content;
    paintPlot(context, width, height, frame, readTheme(element, themeName), { kind, histogramY, compact });
    const rect = plotRect(width, height, compact);
    const view: OverlayView = {
      rect,
      toPixel: (fx, fy) => [rect.left + fx * rect.width, rect.top + (1 - fy) * rect.height],
      toPosition: (px, py) => [(px - rect.left) / rect.width, 1 - (py - rect.top) / rect.height],
    };
    paintGates(
      context,
      view,
      readGateTheme(element),
      gates.map((gate) => ({
        shape: gate.shape,
        // A small plot has room for the percent alone.
        labels: tiny ? [] : compact ? gate.parts.map((part) => percentText(part.percent)) : gateLabels(gate),
        picked: false,
        dashed: gate.inverted,
      })),
    );
  }, [content, drawn, kind, histogramY, width, height, compact, tiny, themeName]);

  const header = content?.frame.header ?? null;
  return (
    <button
      ref={box}
      type="button"
      className={odd ? "plot-tile odd" : "plot-tile"}
      style={{ ...props.style, width: width + 2 }}
      aria-current={current ? "true" : undefined}
      title={problem === null ? props.title : `${props.title} · ${problem}`}
      aria-label={tiny ? props.title : undefined}
      data-state={problem !== null ? "problem" : settled ? "ready" : "loading"}
      data-shows={header === null ? undefined : `${header.x.name}|${header.kind === "grid" ? header.y.name : ""}`}
      data-gates={content?.gates.length ?? 0}
      onClick={props.onOpen}
    >
      {!tiny && (
        <span className="tile-head">
          <span className="clip">{props.caption}</span>
          <span className="tile-detail">{props.detail?.(problem === null ? content : null)}</span>
        </span>
      )}
      <span className="tile-plot" style={{ height }}>
        {drawn && problem === null && <canvas ref={canvas} style={{ width, height }} />}
        {problem !== null && <span className="tile-note">{tiny ? "–" : problem}</span>}
      </span>
    </button>
  );
}
