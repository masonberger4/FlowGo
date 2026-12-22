// The plot surface: a canvas the engine's frames are painted on, with a
// second canvas above it for what is drawn over a plot: the gates, a gate
// being drawn, and the crosshair. Gates are drawn, picked, moved and
// reshaped here with the pointer and the keyboard; what they mean is the
// panel's business, which hears about it through the callbacks. The surface
// follows its container's size and the screen's pixel density, and it uses
// the 2D canvas only, so it does not depend on a graphics card.

import { type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { PlotFrame } from "../engine/frame";
import { buildRamp, RAMP_STOPS, type ThemeName } from "./colormap";
import { type GateMark, type GateTheme, type OverlayView, paintGates, paintPolygonDraft } from "./gatePaint";
import {
  type HistogramY,
  paintPlot,
  type PlotKind,
  type PlotTheme,
  plotAxes,
  plotRect,
  type Probe,
  probe,
} from "./paint";
import {
  bounds,
  dragHandle,
  ellipseFrom,
  hitTest,
  moveShape,
  type PlotGate,
  type Point,
  percentText,
  halfAt,
  quarterAt,
  RANGE_BAR,
  rangeFrom,
  rectangleFrom,
  type Shape,
  settled,
} from "./shapes";

export type { OverlayView } from "./gatePaint";

/** What the pointer does on the plot: pick and change gates, or draw one. */
export type Tool = "select" | "polygon" | "rectangle" | "ellipse" | "quadrant" | "bisector" | "range" | "auto";

export interface PlotSurfaceProps {
  frame: PlotFrame | null;
  /** Another sample's counts on the same axes, to show in grey behind the plot. */
  behind?: PlotFrame | null;
  kind: PlotKind;
  histogramY: HistogramY;
  /** The gates to show, from `plotGates`. */
  gates: readonly PlotGate[];
  /** The population that is picked, whether or not its gate is on this plot. */
  picked: number | null;
  tool: Tool;
  /** A shape that has been drawn and waits for its name. Nothing else can be done meanwhile. */
  pending?: Shape | null;
  /** With the auto gate tool: the outline a click would keep, around what is under the pointer. */
  candidate?: Shape | null;
  /** Called with what is under the pointer, or null when it leaves. */
  onProbe?: (probe: Probe | null) => void;
  onPick?: (id: number | null) => void;
  /** A gate was double-clicked: show what is inside it. */
  onOpen?: (id: number) => void;
  /** A gate was drawn. `anchor` is where on the surface its name can be asked for. */
  onDrawn?: (shape: Shape, anchor: { left: number; top: number }) => void;
  /** A gate was moved or reshaped. `nudge` is true for steps with the arrow keys. */
  onEdit?: (gate: PlotGate, shape: Shape, nudge: boolean) => Promise<void> | void;
  onRemove?: (id: number) => void;
  /**
   * An axis title was clicked: 0 for x, 1 for y. With this the titles are
   * buttons over the plot and not part of its picture.
   */
  onAxisTitle?: (axis: 0 | 1) => void;
  /** What the titles say while there is no picture, so that the axes can still be changed. */
  axisNames?: readonly [string, string] | null;
  /** What an axis title has opened, shown next to that title. */
  axisPopup?: { axis: 0 | 1; content: ReactNode } | null;
  /** A name for screen readers. */
  label: string;
  /** Laid over the surface, such as the box that asks for a gate's name. */
  children?: ReactNode;
}

export function useThemeName(): ThemeName {
  const query = useMemo(() => window.matchMedia("(prefers-color-scheme: dark)"), []);
  const [dark, setDark] = useState(query.matches);
  useEffect(() => {
    const onChange = () => setDark(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, [query]);
  return dark ? "dark" : "light";
}

export function readTheme(element: Element, name: ThemeName): PlotTheme {
  const style = getComputedStyle(element);
  const token = (property: string) => style.getPropertyValue(property).trim();
  return {
    surface: token("--plot-surface"),
    ink: token("--plot-ink"),
    inkStrong: token("--text"),
    grid: token("--plot-grid"),
    behind: token("--plot-behind"),
    ramp: buildRamp(RAMP_STOPS[name]),
    font: style.fontFamily,
  };
}

export function readGateTheme(element: Element): GateTheme {
  const style = getComputedStyle(element);
  const token = (property: string) => style.getPropertyValue(property).trim();
  return {
    line: token("--gate"),
    wash: token("--gate-wash"),
    plate: token("--gate-plate"),
    surface: token("--plot-surface"),
    font: style.fontFamily,
  };
}

/** Sizes a canvas for the screen's pixel density and returns its context. */
export function prepare(canvas: HTMLCanvasElement, width: number, height: number): CanvasRenderingContext2D | null {
  const ratio = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(width * ratio));
  const h = Math.max(1, Math.round(height * ratio));
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  const context = canvas.getContext("2d");
  context?.setTransform(ratio, 0, 0, ratio, 0, 0);
  return context;
}

/** What the pointer is in the middle of, between going down and coming up. */
type Action =
  | { type: "move"; gate: PlotGate; from: Point; start: Point; shape: Shape; moved: boolean }
  | { type: "handle"; gate: PlotGate; key: string; shape: Shape; moved: boolean }
  | { type: "draw"; tool: "rectangle" | "ellipse" | "range"; from: Point; to: Point; start: Point };

const sameGate = (a: PlotGate, b: PlotGate): boolean => a.parts[0]?.id === b.parts[0]?.id;

/** A quadrant or bisector, whose inside is the whole plot. */
const splitsPlot = (gate: PlotGate): boolean => gate.shape.type === "quadrant" || gate.shape.type === "bisector";

/** A gate's name on the plot. A quadrant's long names are cut to "Q1" and the like. */
export function gateLabels(gate: PlotGate): string[] {
  return gate.parts.map((part) => {
    const name = gate.parts.length === 4 ? (/^(Q\d+):/.exec(part.name)?.[1] ?? part.name) : part.name;
    return [name, percentText(part.percent)].filter(Boolean).join("  ");
  });
}

function drawnShape(action: Extract<Action, { type: "draw" }>): Shape {
  if (action.tool === "rectangle") return rectangleFrom(action.from, action.to);
  if (action.tool === "ellipse") return ellipseFrom(action.from, action.to);
  return rangeFrom(action.from, action.to);
}

export function PlotSurface({
  frame,
  behind = null,
  kind,
  histogramY,
  gates,
  picked,
  tool,
  pending = null,
  candidate = null,
  onProbe,
  onPick,
  onOpen,
  onDrawn,
  onEdit,
  onRemove,
  onAxisTitle,
  axisNames = null,
  axisPopup,
  label,
  children,
}: PlotSurfaceProps) {
  const box = useRef<HTMLDivElement>(null);
  const base = useRef<HTMLCanvasElement>(null);
  const top = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [pointer, setPointer] = useState<Probe | null>(null);
  // The auto gate outline that was showing when the button went down.
  const keeping = useRef<Shape | null>(null);
  const [action, setAction] = useState<Action | null>(null);
  // The corners of a polygon placed so far, and where the pointer is.
  const [corners, setCorners] = useState<Point[]>([]);
  const [hover, setHover] = useState<Point | null>(null);
  // A gate as it was dropped, shown until the engine's answer redraws it.
  const [held, setHeld] = useState<{ gate: PlotGate; shape: Shape } | null>(null);
  const themeName = useThemeName();

  useLayoutEffect(() => {
    const element = box.current;
    if (element === null) return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry === undefined) return;
      const { width, height } = entry.contentRect;
      setSize({ width: Math.floor(width), height: Math.floor(height) });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const view = useMemo<OverlayView>(() => {
    const rect = plotRect(size.width, size.height);
    return {
      rect,
      toPixel: (fx, fy) => [rect.left + fx * rect.width, rect.top + (1 - fy) * rect.height],
      toPosition: (px, py) => [(px - rect.left) / rect.width, 1 - (py - rect.top) / rect.height],
    };
  }, [size]);

  const shown = useMemo(
    () => gates.map((gate) => (held !== null && sameGate(held.gate, gate) ? { ...gate, shape: held.shape } : gate)),
    [gates, held],
  );
  const pickedGate = picked === null ? null : (shown.find((gate) => gate.parts.some((part) => part.id === picked)) ?? null);

  // A half-drawn polygon belongs to the tool and the plot it was started on.
  const header = frame?.header ?? null;
  const drawingOn = header === null ? "" : `${header.x.index}|${header.kind === "grid" ? header.y.index : ""}`;
  useEffect(() => {
    setCorners([]);
    setAction(null);
  }, [tool, drawingOn, pending]);

  // Once a new gate has its name (or has been dropped), the keys go to the plot again.
  const wasPending = useRef(false);
  useEffect(() => {
    if (wasPending.current && pending === null) top.current?.focus();
    wasPending.current = pending !== null;
  }, [pending]);

  // The axis titles are buttons when a click on one does something.
  const titled = onAxisTitle !== undefined;
  const titles = useMemo(() => {
    if (!titled) return null;
    if (frame === null) return axisNames;
    const { x, y } = plotAxes(frame, histogramY);
    return [x.title, y.title] as const;
  }, [frame, histogramY, titled, axisNames]);

  // The plot itself.
  useLayoutEffect(() => {
    const canvas = base.current;
    if (canvas === null || size.width === 0 || size.height === 0) return;
    const context = prepare(canvas, size.width, size.height);
    if (context === null) return;
    const theme = readTheme(canvas, themeName);
    const started = performance.now();
    if (frame === null) {
      context.fillStyle = theme.surface;
      context.fillRect(0, 0, size.width, size.height);
      canvas.dataset.painted = "empty";
      delete canvas.dataset.kind;
      delete canvas.dataset.revision;
      delete canvas.dataset.behind;
    } else {
      paintPlot(context, size.width, size.height, frame, theme, { kind, histogramY, titles: !titled, behind });
      const { header } = frame;
      canvas.dataset.painted = `${header.x.name}|${header.kind === "grid" ? header.y.name : ""}`;
      canvas.dataset.kind = header.kind === "grid" ? (kind === "histogram" ? "density" : kind) : "histogram";
      canvas.dataset.revision = String(header.revision);
      if (behind === null) delete canvas.dataset.behind;
      else canvas.dataset.behind = String(behind.header.control);
    }
    canvas.dataset.paintMs = (performance.now() - started).toFixed(1);
  }, [frame, behind, kind, histogramY, size, themeName, titled]);

  // What is drawn over it.
  useLayoutEffect(() => {
    const canvas = top.current;
    if (canvas === null || size.width === 0 || size.height === 0) return;
    const context = prepare(canvas, size.width, size.height);
    if (context === null) return;
    context.clearRect(0, 0, size.width, size.height);
    if (frame === null) return;
    const theme = readGateTheme(canvas);
    const marks: GateMark[] = shown.map((gate) => {
      const changing = action !== null && action.type !== "draw" && sameGate(action.gate, gate);
      return {
        shape: changing ? action.shape : gate.shape,
        labels: gateLabels(gate),
        picked: gate === pickedGate,
        pickedPart: gate.parts.findIndex((part) => part.id === picked),
        dashed: gate.inverted,
      };
    });
    if (pending !== null) marks.push({ shape: pending, labels: [], picked: false });
    if (tool === "auto" && candidate !== null && pending === null) {
      marks.push({ shape: candidate, labels: [], picked: false, dashed: true });
    }
    if (action?.type === "draw") marks.push({ shape: drawnShape(action), labels: [], picked: false });
    paintGates(context, view, theme, marks);
    if (tool === "polygon") paintPolygonDraft(context, view, theme, corners, hover);
    if (pointer !== null && action === null && pending === null) {
      const { rect } = view;
      const [px, py] = view.toPixel(pointer.fx, pointer.fy);
      context.strokeStyle = getComputedStyle(canvas).getPropertyValue("--plot-crosshair").trim();
      context.lineWidth = 1;
      context.beginPath();
      context.moveTo(Math.round(px) + 0.5, rect.top);
      context.lineTo(Math.round(px) + 0.5, rect.top + rect.height);
      if (frame.header.kind === "grid") {
        context.moveTo(rect.left, Math.round(py) + 0.5);
        context.lineTo(rect.left + rect.width, Math.round(py) + 0.5);
      }
      context.stroke();
    }
  }, [frame, size, view, pointer, shown, pickedGate, picked, pending, candidate, action, tool, corners, hover, themeName]);

  const local = (event: React.MouseEvent<HTMLCanvasElement>): Point => {
    const bounds = event.currentTarget.getBoundingClientRect();
    return [event.clientX - bounds.left, event.clientY - bounds.top];
  };
  const onPlot = (position: Point): boolean =>
    position[0] >= 0 && position[0] <= 1 && position[1] >= 0 && position[1] <= 1;
  const hitAt = (at: Point) => hitTest(shown, pickedGate, at, view.toPixel, view.toPosition);

  /** Where on the surface a shape's name is asked for: above its top. */
  const anchorOf = (shape: Shape): { left: number; top: number } => {
    const within = (value: number) => Math.min(1, Math.max(0, value));
    const around = bounds(shape);
    const split: Point | null =
      shape.type === "quadrant"
        ? shape.split
        : shape.type === "bisector"
          ? shape.axis === "x"
            ? [shape.at, 0.5]
            : [0.5, shape.at]
          : null;
    const [left, upper] = split
      ? view.toPixel(split[0], split[1])
      : view.toPixel((within(around.x[0]) + within(around.x[1])) / 2, shape.type === "range" ? RANGE_BAR : within(around.y[1]));
    return { left, top: upper };
  };

  const finishPolygon = (points: Point[]) => {
    setCorners([]);
    if (points.length >= 3) onDrawn?.({ type: "polygon", points }, anchorOf({ type: "polygon", points }));
  };

  /** The population of a gate that a press at `position` means. */
  const partAt = (gate: PlotGate, position: Point, inside: boolean): number | undefined => {
    if (gate.shape.type === "bisector") {
      if (inside) return gate.parts[halfAt(gate.shape, position)]?.id;
    } else if (gate.shape.type !== "quadrant") {
      return gate.parts[0]?.id;
    } else if (inside) {
      return gate.parts[quarterAt(gate.shape.split, position)]?.id;
    }
    return gate.parts.find((part) => part.id === picked)?.id ?? gate.parts[0]?.id;
  };

  const down = (event: React.PointerEvent<HTMLCanvasElement>) => {
    if (frame === null || pending !== null || event.button !== 0) return;
    event.currentTarget.focus();
    const at = local(event);
    const position = view.toPosition(at[0], at[1]);
    const capture = () => {
      try {
        event.currentTarget.setPointerCapture(event.pointerId);
      } catch {
        // A pointer that is already gone cannot be captured, and need not be.
      }
    };
    if (tool === "select") {
      const hit = hitAt(at);
      if (hit === null) {
        // A press on nothing lets go of a gate of this plot. A population
        // picked elsewhere, whose gate is not here, stays picked.
        if (pickedGate !== null) onPick?.(null);
        return;
      }
      if (hit.on === "handle") {
        setAction({ type: "handle", gate: hit.gate, key: hit.key, shape: hit.gate.shape, moved: false });
        capture();
        return;
      }
      const wasPicked = hit.gate === pickedGate;
      const id = partAt(hit.gate, position, hit.on === "inside");
      if (id !== undefined && id !== picked) onPick?.(id);
      // A line moves its gate at once; the inside does once the gate is
      // picked, and the inside of a quadrant or bisector, which is the
      // whole plot, never.
      const movable = hit.on === "edge" || (wasPicked && !splitsPlot(hit.gate));
      if (movable) {
        setAction({ type: "move", gate: hit.gate, from: position, start: at, shape: hit.gate.shape, moved: false });
        capture();
      }
      return;
    }
    if (!onPlot(position)) return;
    if (tool === "auto") {
      // A click keeps the outline that is showing. It is handed over when
      // the button comes up, so that the press cannot take the keyboard
      // away from the box that asks for the gate's name.
      keeping.current = candidate;
    } else if (tool === "quadrant") {
      const shape: Shape = { type: "quadrant", split: position };
      onDrawn?.(shape, anchorOf(shape));
    } else if (tool === "bisector") {
      // A vertical line, or with Shift a horizontal one on a two-parameter plot.
      const across = event.shiftKey && kind !== "histogram";
      const shape: Shape = { type: "bisector", at: across ? position[1] : position[0], axis: across ? "y" : "x" };
      onDrawn?.(shape, anchorOf(shape));
    } else if (tool === "polygon") {
      const first = corners[0];
      const last = corners[corners.length - 1];
      const near = (point: Point | undefined, reach: number) => {
        if (point === undefined) return false;
        const [px, py] = view.toPixel(point[0], point[1]);
        return Math.hypot(px - at[0], py - at[1]) <= reach;
      };
      if (corners.length >= 3 && near(first, 9)) finishPolygon(corners);
      else if (!near(last, 3)) setCorners([...corners, position]); // the second press of a double-click adds nothing
    } else {
      setAction({ type: "draw", tool, from: position, to: position, start: at });
      capture();
    }
  };

  const move = (event: React.PointerEvent<HTMLCanvasElement>) => {
    if (frame === null) return;
    const at = local(event);
    const position = view.toPosition(at[0], at[1]);
    if (action !== null) {
      if (action.type === "draw") {
        setAction({ ...action, to: position });
      } else if (action.type === "handle") {
        setAction({ ...action, shape: dragHandle(action.shape, action.key, position), moved: true });
      } else if (action.moved || Math.hypot(at[0] - action.start[0], at[1] - action.start[1]) >= 3) {
        const shape = moveShape(action.gate.shape, position[0] - action.from[0], position[1] - action.from[1]);
        setAction({ ...action, shape, moved: true });
      }
      return;
    }
    const found = probe(frame, view.rect, at[0], at[1]);
    setPointer(found);
    onProbe?.(found);
    if (tool === "polygon") setHover([Math.min(1, Math.max(0, position[0])), Math.min(1, Math.max(0, position[1]))]);
    if (tool === "select" && pending === null) {
      const hit = hitAt(at);
      event.currentTarget.style.cursor =
        hit === null
          ? "default"
          : hit.on === "handle"
            ? "grab"
            : hit.on === "edge" || (hit.gate === pickedGate && !splitsPlot(hit.gate))
              ? "move"
              : "pointer";
    } else {
      event.currentTarget.style.cursor = pending === null ? "crosshair" : "default";
    }
  };

  const drop = (gate: PlotGate, shape: Shape, nudge: boolean) => {
    const kept = settled(shape);
    setHeld({ gate, shape: kept });
    void Promise.resolve(onEdit?.(gate, kept, nudge))
      .catch(() => undefined)
      .finally(() => setHeld((current) => (current !== null && current.shape === kept ? null : current)));
  };

  const up = (event: React.PointerEvent<HTMLCanvasElement>) => {
    const kept = keeping.current;
    keeping.current = null;
    if (kept !== null && tool === "auto" && pending === null) {
      onDrawn?.(kept, anchorOf(kept));
      return;
    }
    if (action === null) return;
    setAction(null);
    if (action.type === "draw") {
      const at = local(event);
      const wide = Math.abs(at[0] - action.start[0]);
      const tall = Math.abs(at[1] - action.start[1]);
      // A press without a drag draws nothing.
      if (action.tool === "range" ? wide < 4 : wide < 4 || tall < 4) return;
      const shape = drawnShape(action);
      onDrawn?.(shape, anchorOf(shape));
    } else if (action.moved) {
      drop(action.gate, action.shape, false);
    }
  };

  const leave = () => {
    setPointer(null);
    setHover(null);
    onProbe?.(null);
  };

  const open = (event: React.MouseEvent<HTMLCanvasElement>) => {
    if (frame === null || pending !== null) return;
    if (tool === "polygon") {
      finishPolygon(corners);
      return;
    }
    if (tool !== "select") return;
    const at = local(event);
    const hit = hitAt(at);
    if (hit === null || hit.on === "handle") return;
    const id = partAt(hit.gate, view.toPosition(at[0], at[1]), hit.on === "inside");
    if (id !== undefined) onOpen?.(id);
  };

  const key = (event: React.KeyboardEvent<HTMLCanvasElement>) => {
    if (frame === null || pending !== null) return;
    if (event.key === "Escape") {
      if (corners.length > 0 || action !== null) event.preventDefault();
      setCorners([]);
      setAction(null);
      return;
    }
    if (tool === "polygon" && corners.length > 0) {
      if (event.key === "Enter") finishPolygon(corners);
      else if (event.key === "Backspace") setCorners(corners.slice(0, -1));
      else return;
      event.preventDefault();
      return;
    }
    if (pickedGate === null || picked === null || action !== null) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      onRemove?.(picked);
      return;
    }
    const step = event.shiftKey ? 10 : 1;
    const by: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, step],
      ArrowDown: [0, -step],
    };
    const delta = by[event.key];
    if (delta === undefined) return;
    event.preventDefault();
    drop(pickedGate, moveShape(pickedGate.shape, delta[0] / view.rect.width, delta[1] / view.rect.height), true);
  };

  const { rect } = view;
  return (
    <div className="plot-surface" ref={box}>
      <canvas ref={base} className="plot-canvas" role="img" aria-label={label} />
      <canvas
        ref={top}
        className="plot-canvas plot-overlay"
        tabIndex={0}
        aria-label="Gates on the plot. Draw with the gate tools; Delete removes the picked gate, the arrow keys move it."
        data-gates={shown.length}
        data-drawing={corners.length > 0 || action?.type === "draw" ? "yes" : "no"}
        data-rect={[rect.left, rect.top, rect.width, rect.height].join(",")}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={() => setAction(null)}
        onPointerLeave={leave}
        onDoubleClick={open}
        onKeyDown={key}
      />
      {titles !== null &&
        (["x", "y"] as const).map((side, index) => {
          const axis = index as 0 | 1;
          const open = axisPopup?.axis === axis;
          const name = side.toUpperCase();
          return (
            <div
              key={side}
              className={`axis-title ${side}`}
              style={
                axis === 0
                  ? { left: rect.left, width: rect.width, ["--room" as string]: `${rect.height}px` }
                  : { top: rect.top, height: rect.height }
              }
            >
              <button
                type="button"
                aria-label={`${name} axis title: ${titles[axis]}`}
                aria-haspopup="dialog"
                aria-expanded={open}
                title={`Change the parameter or the scale of the ${name} axis`}
                onClick={() => onAxisTitle?.(axis)}
              >
                <span className="clip">{titles[axis]}</span>
                <span className="caret" aria-hidden="true">
                  ▾
                </span>
              </button>
              {open && axisPopup.content}
            </div>
          );
        })}
      {children}
    </div>
  );
}
