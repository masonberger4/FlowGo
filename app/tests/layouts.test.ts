import { describe, expect, it } from "vitest";
import { freeItemId, LAYER_COLOURS, nextColour, onPage, withItem, withLayers, type Layout, type PlotItem } from "../src/state/layouts";

const plot = (id: number): PlotItem => ({
  id,
  kind: "plot",
  x: 72,
  y: 72,
  width: 200,
  height: 200,
  x_param: "FSC-A",
  y_mode: "count",
  legend: true,
  layers: [],
});

const layout: Layout = { id: 9, name: "Layout 1", page: { width: 612, height: 792 }, items: [plot(1), plot(4)] };

describe("layouts", () => {
  it("gives a new item an id no other item has", () => {
    expect(freeItemId(layout)).toBe(5);
    expect(freeItemId({ ...layout, items: [] })).toBe(1);
  });

  it("gives each new layer the colour used least", () => {
    const layers = withLayers([], [3, 5, 8]);
    expect(layers.map((layer) => layer.sample)).toEqual([3, 5, 8]);
    expect(layers.map((layer) => layer.color)).toEqual(LAYER_COLOURS.slice(0, 3));
    // A colour taken out by hand is the next one given.
    expect(nextColour(layers.slice(1))).toBe(LAYER_COLOURS[0]);
    // When all are used, they start over.
    expect(nextColour(withLayers([], LAYER_COLOURS.map((_, index) => index)))).toBe(LAYER_COLOURS[0]);
  });

  it("changes one item and leaves the others", () => {
    const moved = withItem(layout, { ...plot(4), x: 300 });
    expect(moved.items.map((item) => item.x)).toEqual([72, 300]);
    expect(layout.items.map((item) => item.x)).toEqual([72, 72]);
  });

  it("keeps a dragged box on the page, on half points", () => {
    expect(onPage(layout.page, -40, 100.26, 200, 200)).toEqual({ x: 0, y: 100.5 });
    expect(onPage(layout.page, 600, 700, 200, 200)).toEqual({ x: 412, y: 592 });
  });
});
