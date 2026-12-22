// The edge of a side panel, to drag for more room on the plot or beside it.
// The widths are a preference of this computer, not part of a workspace.

import { type KeyboardEvent, type PointerEvent, useLayoutEffect, useRef, useState } from "react";

type Side = "samples" | "inspector";

const STORED = "flowgo.panel.widths";
/** The narrowest a panel and the plot get by dragging, in CSS pixels. */
const NARROWEST: Record<Side, number> = { samples: 200, inspector: 280 };
const PLOT = 380;
/** As much of the window as the style sheet allows a panel. */
const WIDEST = 0.38;

function recall(): Partial<Record<Side, number>> {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(STORED) ?? "{}");
    return typeof stored === "object" && stored !== null ? stored : {};
  } catch {
    return {};
  }
}

function remember(side: Side, width: number | null): void {
  try {
    const { [side]: _, ...others } = recall();
    window.localStorage.setItem(STORED, JSON.stringify(width === null ? others : { ...others, [side]: width }));
  } catch {
    // Without storage the width lasts as long as the window.
  }
}

export function PanelEdge({ side, label }: { side: Side; label: string }) {
  const edge = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState<number | null>(() => {
    const stored = recall()[side];
    return typeof stored === "number" && Number.isFinite(stored) ? Math.max(NARROWEST[side], stored) : null;
  });
  const [drag, setDrag] = useState<{ from: number; width: number } | null>(null);

  useLayoutEffect(() => {
    const bench = edge.current?.parentElement;
    if (width === null) bench?.style.removeProperty(`--${side}-width`);
    else bench?.style.setProperty(`--${side}-width`, `${width}px`);
  }, [side, width]);

  const measure = (of: string) => edge.current?.parentElement?.querySelector(`:scope > ${of}`)?.getBoundingClientRect().width ?? 0;
  const within = (wanted: number): number => {
    const room = measure(`.${side}`) + measure(".plot-panel") - PLOT;
    return Math.round(Math.max(NARROWEST[side], Math.min(wanted, room, window.innerWidth * WIDEST)));
  };
  // To the right widens the samples and narrows the gating tree.
  const sign = side === "samples" ? 1 : -1;

  const down = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ from: event.clientX, width: measure(`.${side}`) });
  };
  const move = (event: PointerEvent) => {
    if (drag !== null) setWidth(within(drag.width + sign * (event.clientX - drag.from)));
  };
  const done = () => {
    if (drag === null) return;
    setDrag(null);
    if (width !== null) remember(side, width);
  };
  const key = (event: KeyboardEvent) => {
    const step = event.key === "ArrowRight" ? 16 : event.key === "ArrowLeft" ? -16 : 0;
    if (step === 0) return;
    event.preventDefault();
    const next = within(measure(`.${side}`) + sign * step);
    setWidth(next);
    remember(side, next);
  };

  return (
    <div
      ref={edge}
      className={`panel-edge ${side}-edge${drag === null ? "" : " dragged"}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width ?? undefined}
      aria-valuemin={NARROWEST[side]}
      tabIndex={0}
      title="Drag to resize. Double-click for the usual width."
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={done}
      onPointerCancel={done}
      onDoubleClick={() => {
        setWidth(null);
        remember(side, null);
      }}
      onKeyDown={key}
    />
  );
}
