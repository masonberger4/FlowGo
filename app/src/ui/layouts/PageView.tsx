import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { MIN_PLOT, onPage, type Item, type Layout, type LayoutState, type LayoutStore } from "../../state/layouts";

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

type Corner = "nw" | "ne" | "sw" | "se";

interface Drag {
  item: number;
  /** Moving the item, or pulling one corner of a plot. */
  mode: "move" | Corner;
  /** Where the pointer went down, in client pixels. */
  startX: number;
  startY: number;
  from: Box;
  now: Box;
  moved: boolean;
}

const CORNERS: Corner[] = ["nw", "ne", "sw", "se"];

let ruler: CanvasRenderingContext2D | null = null;

/** How wide a line of text is drawn, in points. The engine's font has the widths of Arial. */
function textWidth(text: string, size: number): number {
  ruler ??= document.createElement("canvas").getContext("2d");
  if (ruler === null) return text.length * size * 0.5;
  ruler.font = `${size}px "Liberation Sans", Arial, Helvetica, sans-serif`;
  return ruler.measureText(text).width;
}

/** The box an item is picked up by: a plot's inner box, a text's line. */
function boxOf(item: Item): Box {
  if (item.kind === "plot") return { x: item.x, y: item.y, width: item.width, height: item.height };
  return { x: item.x, y: item.y - item.size, width: Math.max(12, textWidth(item.text, item.size)), height: item.size * 1.25 };
}

/** The item with its box moved to `box`. */
function placed(item: Item, box: Box): Item {
  if (item.kind === "plot") return { ...item, ...box };
  return { ...item, x: box.x, y: box.y + item.size };
}

function describe(item: Item, index: number): string {
  if (item.kind === "text") return `Text: ${item.text}`;
  return `Plot ${index + 1}: ${item.y_param ? `${item.x_param} by ${item.y_param}` : item.x_param}`;
}

/** The box after the pointer has gone `dx`, `dy` points from where it went down. */
function dragged(layout: Layout, drag: Drag, dx: number, dy: number): Box {
  const { from, mode } = drag;
  if (mode === "move") return { ...from, ...onPage(layout.page, from.x + dx, from.y + dy, from.width, from.height) };
  const round = (value: number) => Math.round(value);
  let left = from.x;
  let top = from.y;
  let right = from.x + from.width;
  let bottom = from.y + from.height;
  if (mode === "nw" || mode === "sw") left = Math.max(0, Math.min(round(left + dx), right - MIN_PLOT));
  else right = Math.min(layout.page.width, Math.max(round(right + dx), left + MIN_PLOT));
  if (mode === "nw" || mode === "ne") top = Math.max(0, Math.min(round(top + dy), bottom - MIN_PLOT));
  else bottom = Math.min(layout.page.height, Math.max(round(bottom + dy), top + MIN_PLOT));
  return { x: left, y: top, width: right - left, height: bottom - top };
}

/**
 * The page: the engine's picture of the layout, with a box over each item to pick it, drag it and pull its
 * corners. The change is stored when the pointer lets go, and the page is drawn again.
 */
export function PageView({
  layouts,
  state,
  layout,
  zoom,
}: {
  layouts: LayoutStore;
  state: LayoutState;
  layout: Layout;
  /** Screen pixels per point. */
  zoom: number;
}) {
  const [drag, setDrag] = useState<Drag | null>(null);
  const live = useRef<Drag | null>(null);
  live.current = drag;

  // A drag belongs to the layout it began on.
  useEffect(() => setDrag(null), [layout.id]);

  const begin = (event: ReactPointerEvent<HTMLElement>, item: Item, mode: Drag["mode"]) => {
    event.stopPropagation();
    if (event.button !== 0) return;
    layouts.pickItem(item.id);
    event.currentTarget.setPointerCapture(event.pointerId);
    const from = boxOf(item);
    setDrag({ item: item.id, mode, startX: event.clientX, startY: event.clientY, from, now: from, moved: false });
  };

  const move = (event: ReactPointerEvent<HTMLElement>) => {
    const current = live.current;
    if (current === null || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    const dx = (event.clientX - current.startX) / zoom;
    const dy = (event.clientY - current.startY) / zoom;
    // A click that wobbles is not a drag.
    if (!current.moved && Math.hypot(dx, dy) * zoom < 3) return;
    setDrag({ ...current, now: dragged(layout, current, dx, dy), moved: true });
  };

  const end = (event: ReactPointerEvent<HTMLElement>) => {
    const current = live.current;
    // A corner's events also reach the box under it; only the element that took the pointer ends the drag.
    if (current === null || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    event.stopPropagation();
    event.currentTarget.releasePointerCapture(event.pointerId);
    live.current = null;
    const item = layout.items.find((entry) => entry.id === current.item);
    const { from, now } = current;
    const changed = now.x !== from.x || now.y !== from.y || now.width !== from.width || now.height !== from.height;
    if (!current.moved || !changed || !item) {
      setDrag(null);
      return;
    }
    const what = item.kind === "plot" ? "plot" : "text";
    // The box stays where it was let go until the engine has answered.
    void layouts
      .changeItem(placed(item, now), current.mode === "move" ? `Move ${what} on layout` : "Resize plot on layout")
      .finally(() => setDrag(null));
  };

  const picture = state.picture?.layout === layout.id ? state.picture : null;
  let plots = 0;

  return (
    <div className="layout-scroll" onPointerDown={() => layouts.pickItem(null)}>
      <div
        className={state.drawing ? "layout-page drawing" : "layout-page"}
        role="group"
        aria-label={`Page of ${layout.name}`}
        aria-busy={state.drawing}
        style={{ width: layout.page.width * zoom, height: layout.page.height * zoom }}
      >
        {picture && <img className="layout-picture" src={picture.url} alt="" draggable={false} />}
        {layout.items.map((item) => {
          const index = item.kind === "plot" ? plots++ : 0;
          const box = drag?.item === item.id ? drag.now : boxOf(item);
          const picked = state.item === item.id;
          const classes = ["layout-item", item.kind, picked ? "picked" : "", drag?.item === item.id && drag.moved ? "dragging" : ""];
          return (
            <div
              key={item.id}
              className={classes.filter(Boolean).join(" ")}
              role="button"
              tabIndex={0}
              aria-label={describe(item, index)}
              aria-pressed={picked}
              data-item={item.id}
              style={{ left: box.x * zoom, top: box.y * zoom, width: box.width * zoom, height: box.height * zoom }}
              onPointerDown={(event) => begin(event, item, "move")}
              onPointerMove={move}
              onPointerUp={end}
              onPointerCancel={() => setDrag(null)}
              onFocus={() => layouts.pickItem(item.id)}
              onKeyDown={(event) => {
                if (event.target !== event.currentTarget) return;
                if (event.key === "Delete" || event.key === "Backspace") {
                  event.preventDefault();
                  void layouts.removeItem(item.id);
                }
              }}
            >
              {picked &&
                item.kind === "plot" &&
                CORNERS.map((corner) => (
                  <span
                    key={corner}
                    className={`layout-handle ${corner}`}
                    data-corner={corner}
                    onPointerDown={(event) => begin(event, item, corner)}
                    onPointerMove={move}
                    onPointerUp={end}
                    onPointerCancel={() => setDrag(null)}
                  />
                ))}
            </div>
          );
        })}
      </div>
    </div>
  );
}
