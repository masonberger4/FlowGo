import type { Tool } from "../plot/PlotSurface";

/** The gate tools, in the order of the toolbar, each with the key that picks it. */
export const TOOLS: { tool: Tool; key: string; name: string; hint: string }[] = [
  { tool: "select", key: "S", name: "Select", hint: "Click a gate to pick it, drag to move or reshape it, double-click to look inside." },
  { tool: "polygon", key: "P", name: "Polygon gate", hint: "Click each corner. Double-click, or click the first corner, to finish." },
  { tool: "rectangle", key: "R", name: "Rectangle gate", hint: "Drag from one corner to the opposite one." },
  { tool: "ellipse", key: "E", name: "Ellipse gate", hint: "Drag across the events to enclose." },
  { tool: "quadrant", key: "Q", name: "Quadrant gate", hint: "Click where the four quadrants meet." },
  {
    tool: "bisector",
    key: "B",
    name: "Bisector gate",
    hint: "Click where to split the plot into two halves. On a dot plot, Shift-click splits top from bottom.",
  },
  { tool: "range", key: "H", name: "Range gate", hint: "Drag across the part of the histogram to enclose." },
  { tool: "auto", key: "A", name: "Auto gate", hint: "Point at a population to see its outline, nearer its middle for a tighter one. Click to keep it." },
];
