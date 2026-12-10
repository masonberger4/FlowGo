// The plot surface: a canvas the engine's frames are painted on, with a
// second canvas above it for whatever is drawn over a plot (the crosshair
// now; gates when they arrive). It follows its container's size and the
// screen's pixel density, and it uses the 2D canvas only, so it does not
// depend on a graphics card.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { DensityFrame } from "../engine/frame";
import { buildRamp, RAMP_STOPS, type ThemeName } from "./colormap";
import { paintDensity, type PlotRect, type PlotTheme, plotRect, type Probe, probe } from "./paint";

export interface OverlayView {
  /** The rectangle that holds the data, in CSS pixels. */
  rect: PlotRect;
  /** From a position in the plot (0 to 1, y upward) to canvas pixels. */
  toPixel(fx: number, fy: number): [number, number];
}

export interface PlotSurfaceProps {
  frame: DensityFrame | null;
  /** Called with what is under the pointer, or null when it leaves. */
  onProbe?: (probe: Probe | null) => void;
  /** Draws over the plot. Called after every paint, with the canvas cleared. */
  overlay?: (context: CanvasRenderingContext2D, view: OverlayView) => void;
  /** A name for screen readers. */
  label: string;
}

function useThemeName(): ThemeName {
  const query = useMemo(() => window.matchMedia("(prefers-color-scheme: dark)"), []);
  const [dark, setDark] = useState(query.matches);
  useEffect(() => {
    const onChange = () => setDark(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, [query]);
  return dark ? "dark" : "light";
}

function readTheme(element: Element, name: ThemeName): PlotTheme {
  const style = getComputedStyle(element);
  const token = (property: string) => style.getPropertyValue(property).trim();
  return {
    surface: token("--plot-surface"),
    ink: token("--plot-ink"),
    inkStrong: token("--text"),
    grid: token("--plot-grid"),
    ramp: buildRamp(RAMP_STOPS[name]),
    font: style.fontFamily,
  };
}

/** Sizes a canvas for the screen's pixel density and returns its context. */
function prepare(canvas: HTMLCanvasElement, width: number, height: number): CanvasRenderingContext2D | null {
  const ratio = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(width * ratio));
  const h = Math.max(1, Math.round(height * ratio));
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  const context = canvas.getContext("2d");
  context?.setTransform(ratio, 0, 0, ratio, 0, 0);
  return context;
}

export function PlotSurface({ frame, onProbe, overlay, label }: PlotSurfaceProps) {
  const box = useRef<HTMLDivElement>(null);
  const base = useRef<HTMLCanvasElement>(null);
  const top = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [pointer, setPointer] = useState<Probe | null>(null);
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

  // The plot itself.
  useLayoutEffect(() => {
    const canvas = base.current;
    if (canvas === null || size.width === 0 || size.height === 0) return;
    const context = prepare(canvas, size.width, size.height);
    if (context === null) return;
    const theme = readTheme(canvas, themeName);
    if (frame === null) {
      context.fillStyle = theme.surface;
      context.fillRect(0, 0, size.width, size.height);
    } else {
      paintDensity(context, size.width, size.height, frame, theme);
    }
    canvas.dataset.painted = frame === null ? "empty" : `${frame.header.x.name}|${frame.header.y.name}`;
  }, [frame, size, themeName]);

  // What is drawn over it.
  useLayoutEffect(() => {
    const canvas = top.current;
    if (canvas === null || size.width === 0 || size.height === 0) return;
    const context = prepare(canvas, size.width, size.height);
    if (context === null) return;
    context.clearRect(0, 0, size.width, size.height);
    if (frame === null) return;
    const rect = plotRect(size.width, size.height);
    const view: OverlayView = {
      rect,
      toPixel: (fx, fy) => [rect.left + fx * rect.width, rect.top + (1 - fy) * rect.height],
    };
    overlay?.(context, view);
    if (pointer !== null) {
      const [px, py] = view.toPixel(pointer.fx, pointer.fy);
      context.strokeStyle = getComputedStyle(canvas).getPropertyValue("--plot-crosshair").trim();
      context.lineWidth = 1;
      context.beginPath();
      context.moveTo(Math.round(px) + 0.5, rect.top);
      context.lineTo(Math.round(px) + 0.5, rect.top + rect.height);
      context.moveTo(rect.left, Math.round(py) + 0.5);
      context.lineTo(rect.left + rect.width, Math.round(py) + 0.5);
      context.stroke();
    }
  }, [frame, size, pointer, overlay, themeName]);

  const move = useCallback(
    (event: React.PointerEvent<HTMLCanvasElement>) => {
      if (frame === null) return;
      const bounds = event.currentTarget.getBoundingClientRect();
      const found = probe(
        frame,
        plotRect(size.width, size.height),
        event.clientX - bounds.left,
        event.clientY - bounds.top,
      );
      setPointer(found);
      onProbe?.(found);
    },
    [frame, size, onProbe],
  );

  const leave = useCallback(() => {
    setPointer(null);
    onProbe?.(null);
  }, [onProbe]);

  return (
    <div className="plot-surface" ref={box}>
      <canvas ref={base} className="plot-canvas" role="img" aria-label={label} />
      <canvas ref={top} className="plot-canvas plot-overlay" onPointerMove={move} onPointerLeave={leave} />
    </div>
  );
}
