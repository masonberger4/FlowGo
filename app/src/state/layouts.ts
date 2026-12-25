// Layouts: pages of plots and text that are exported as pictures. The
// engine keeps them and draws them; this store holds the list, which
// layout and item are picked, and the picture of the page. A store of its
// own, made from the main store.

import { useSyncExternalStore } from "react";
import { decodeFrame } from "../engine/frame";
import { errorMessage, type ScaleRow, type TreeReply, type WorkspaceState } from "../engine/types";

import type { Store } from "./store";

export type YMode = "count" | "modal";

/** One population of one sample, drawn on a plot. */
export interface Layer {
  sample: number;
  /** Null or absent is all of the sample's events. */
  population?: number | null;
  /** `#rrggbb`. */
  color: string;
  /** The legend's text, when it is not the sample's and population's names. */
  label?: string | null;
  /** The layer keeps its own sample when the layout is repeated over a group. */
  control?: boolean;
}

/** A plot. Its box is the inner plot area, in points from the page's top left. */
export interface PlotItem {
  id: number;
  kind: "plot";
  x: number;
  y: number;
  width: number;
  height: number;
  /** The short name of the parameter along x. */
  x_param: string;
  /** Absent for a histogram. */
  y_param?: string | null;
  y_mode: YMode;
  legend: boolean;
  /** Whether the gates drawn out of the populations shown are on the plot, with their percentages. Absent means no. */
  gates?: boolean;
  layers: Layer[];
}

/**
 * A text in its box, as FlowJo draws a text box; `x` and `y` are the box's top left corner. The words start
 * `TEXT_BOX_PADDING` inside it and do not wrap: the box is drawn no smaller than they need (`textBox`).
 */
export interface TextItem {
  id: number;
  kind: "text";
  x: number;
  y: number;
  text: string;
  /** Points. */
  size: number;
  /** The box, in points. It is drawn larger where the words need more. */
  width?: number | null;
  height?: number | null;
  /** `#rrggbb`. Black when absent. */
  color?: string | null;
  /** The colour of the line around the box, `#rrggbb`. No line when absent. */
  border?: string | null;
}

export type Item = PlotItem | TextItem;

export interface Layout {
  id: number;
  name: string;
  page: { width: number; height: number };
  items: Item[];
}

interface LayoutReport {
  done: boolean;
  label: string | null;
  ids: number[];
  layouts: Layout[];
  state: WorkspaceState;
}

/** What `layouts.overlays` is asked for (crates/flowgo-app/src/overlays.rs). */
export interface OverlayArgs {
  samples: number[];
  /** The plate-map column whose values are the curves. */
  curves: string;
  /** Up to two columns whose values are the plots. */
  plots: string[];
  /** The value of `curves` drawn in grey behind the others. */
  control?: string;
  path: string[];
  x_param: string;
  y_mode: YMode;
  gates: boolean;
}

interface PictureHeader {
  kind: string;
  layout: number;
  width: number;
  height: number;
  warnings: string[];
}

/** The kinds of file a layout exports as. */
export type ExportFormat = "png" | "jpg" | "svg" | "pdf" | "pptx";

/** What each format is called in the save dialog, and whether it is drawn as shapes. */
export const EXPORT_FORMATS: Record<ExportFormat, { label: string; filter: string; vector: boolean }> = {
  png: { label: "PNG", filter: "PNG image", vector: false },
  jpg: { label: "JPEG", filter: "JPEG image", vector: false },
  svg: { label: "SVG", filter: "SVG drawing", vector: true },
  pdf: { label: "PDF", filter: "PDF document", vector: true },
  pptx: { label: "PowerPoint", filter: "PowerPoint deck", vector: false },
};

export interface ExportReport {
  path: string;
  format: ExportFormat;
  /** Pixels for a PNG, points for SVG and PDF. */
  width: number;
  height: number;
  bytes: number;
  warnings: string[];
}

export type Arrange = "pages" | "grid";

export interface BatchReport {
  format: ExportFormat;
  files: { path: string; width: number; height: number; pages: number; bytes: number }[];
  samples: number;
  warnings: string[];
}

/** A group a layout can be repeated over. */
export interface BatchGroup {
  id: number;
  name: string;
  members: number[];
}

/** The picture of a layout's page, as the engine last drew it. */
export interface Picture {
  layout: number;
  /** An object URL of the PNG. */
  url: string;
  warnings: string[];
}

export interface LayoutState {
  /** The screen is showing. */
  open: boolean;
  layouts: Layout[];
  /** The layout on the page. */
  active: number | null;
  /** The item picked on the page. */
  item: number | null;
  picture: Picture | null;
  /** The page is being drawn. */
  drawing: boolean;
  /** Dots per inch of the exported image. */
  dpi: number;
  /** The kind of file Export writes. */
  format: ExportFormat;
  /** The workspace's groups. */
  groups: BatchGroup[];
  /** The group the layout is repeated over, when a batch is being set up. */
  batchGroup: number | null;
  /** Which of the group's samples the page shows, counted from 0. */
  batchAt: number;
  arrange: Arrange;
  /** Tiles in a row of the grid. */
  columns: number;
}

export const DPI_CHOICES = [72, 150, 300, 600] as const;

/** The colours new layers take, in turn. */
export const LAYER_COLOURS = ["#1f77b4", "#d62728", "#2ca02c", "#ff7f0e", "#9467bd", "#8c564b", "#e377c2", "#17becf"];

/** The most layers a new plot takes from the selection. */
const NEW_LAYERS = 12;
/** The smallest plot the engine draws, in points. */
export const MIN_PLOT = 24;
/** The room between a text box's edge and its words, in points, as FlowJo draws it. */
export const TEXT_BOX_PADDING = 8;
/** The height of a line of text, in letter heights, as FlowJo and the engine draw it. */
export const TEXT_LINE_HEIGHT = 1.42;

let ruler: CanvasRenderingContext2D | null = null;

/** How wide a line of text is drawn, in points. The engine's font has the widths of Arial. */
function textWidth(text: string, size: number): number {
  if (typeof document !== "undefined") ruler ??= document.createElement("canvas").getContext("2d");
  if (ruler === null) return text.length * size * 0.5;
  ruler.font = `${size}px "Liberation Sans", Arial, Helvetica, sans-serif`;
  return ruler.measureText(text).width;
}

/** The least box around a text's words, as the engine draws it: its width and height in points. */
export function leastTextBox(text: Pick<TextItem, "text" | "size">): [number, number] {
  const lines = text.text.split("\n");
  // A line break at the very end starts no line, for the engine and for FlowJo's file.
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  const wide = Math.max(0, ...lines.map((line) => textWidth(line, text.size)));
  return [wide + 2 * TEXT_BOX_PADDING, lines.length * text.size * TEXT_LINE_HEIGHT + 2 * TEXT_BOX_PADDING];
}

/** The size a text's box is drawn at: the one it holds, or what its words need where that is more. */
export function textBox(text: TextItem): { width: number; height: number } {
  const [wide, tall] = leastTextBox(text);
  return { width: Math.max(text.width ?? 0, wide), height: Math.max(text.height ?? 0, tall) };
}
/** Pixels of the page's picture per point, for a sharp page on any screen. */
const PICTURE_SCALE = 2;

const START: LayoutState = {
  open: false,
  layouts: [],
  active: null,
  item: null,
  picture: null,
  drawing: false,
  dpi: 300,
  format: "png",
  groups: [],
  batchGroup: null,
  batchAt: 0,
  arrange: "pages",
  columns: 1,
};

/** An id no item of the layout has. */
export function freeItemId(layout: Layout): number {
  return layout.items.reduce((highest, item) => Math.max(highest, item.id), 0) + 1;
}

/** The first of the layer colours the layers use least. */
export function nextColour(layers: readonly Layer[]): string {
  let best = LAYER_COLOURS[0] ?? "#1f77b4";
  let fewest = Number.POSITIVE_INFINITY;
  for (const colour of LAYER_COLOURS) {
    const used = layers.filter((layer) => layer.color.toLowerCase() === colour).length;
    if (used < fewest) {
      best = colour;
      fewest = used;
    }
  }
  return best;
}

/** The layers with one more for each sample, each in the next colour. */
export function withLayers(layers: readonly Layer[], samples: readonly number[]): Layer[] {
  const next = [...layers];
  for (const sample of samples) next.push({ sample, population: null, color: nextColour(next) });
  return next;
}

/** A layout with one item changed. */
export function withItem(layout: Layout, item: Item): Layout {
  return { ...layout, items: layout.items.map((other) => (other.id === item.id ? item : other)) };
}

/** Keeps a box of `width` by `height` on the page, as far as it fits. */
export function onPage(
  page: Layout["page"],
  x: number,
  y: number,
  width: number,
  height: number,
): { x: number; y: number } {
  const round = (value: number) => Math.round(value * 2) / 2;
  return {
    x: round(Math.max(0, Math.min(x, page.width - width))),
    y: round(Math.max(0, Math.min(y, page.height - height))),
  };
}

/** A free place for a new item: below the lowest item, or back at the top when the page is full. */
function freePlace(layout: Layout, height: number): { x: number; y: number } {
  let below = 54;
  for (const item of layout.items) {
    // A plot's axis text and legend hang below its box.
    const bottom = item.kind === "plot" ? item.y + item.height + 40 + (item.legend ? 11 * item.layers.length : 0) : item.y + textBox(item).height;
    below = Math.max(below, bottom + 18);
  }
  return { x: 72, y: below + height > layout.page.height - 36 ? 54 : below };
}

export class LayoutStore {
  private state: LayoutState = START;
  private listeners = new Set<() => void>();
  /** The workspace the list was read from, as path and revision. */
  private loaded = "";
  private listAsked = 0;
  private drawAsked = 0;
  private scales = new Map<number, Promise<ScaleRow[]>>();
  private trees = new Map<number, Promise<TreeReply | null>>();

  constructor(readonly main: Store) {}

  get = (): LayoutState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<LayoutState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  // ---- the screen ----

  show = (): void => {
    this.set({ open: true });
    this.workspaceChanged();
  };

  hide = (): void => this.set({ open: false });

  /** Forgets everything, for a workspace that was closed or changed for another. */
  reset = (): void => {
    this.loaded = "";
    this.listAsked++;
    this.dropPicture();
    this.scales.clear();
    this.trees.clear();
    this.set({ ...START, dpi: this.state.dpi, format: this.state.format });
  };

  /** Reads the layouts again and draws the page again when the workspace has changed. */
  workspaceChanged = (): void => {
    const { workspace } = this.main.get();
    if (!workspace.open || !this.state.open) return;
    const key = `${workspace.path}|${workspace.revision}`;
    if (key === this.loaded) return;
    this.loaded = key;
    // Gates, scales and samples may be other ones now.
    this.scales.clear();
    this.trees.clear();
    const asked = ++this.listAsked;
    void Promise.all([this.main.host.call<Layout[]>("layouts.list"), this.main.host.call<BatchGroup[]>("groups.list")])
      .then(([layouts, groups]) => {
        if (asked !== this.listAsked) return;
        const group = groups.find((row) => row.id === this.state.batchGroup);
        this.set({
          groups,
          batchGroup: group?.id ?? null,
          batchAt: group ? Math.min(this.state.batchAt, Math.max(0, group.members.length - 1)) : 0,
        });
        this.take(layouts, this.state.active);
      })
      .catch((error: unknown) => {
        if (asked === this.listAsked) this.main.toast("error", errorMessage(error));
      });
  };

  /** Takes a list from the engine, keeps what is picked where it still exists, and draws the page. */
  private take(layouts: Layout[], want: number | null): void {
    const active = layouts.find((layout) => layout.id === want) ?? layouts[0] ?? null;
    const item = active?.items.some((entry) => entry.id === this.state.item) ? this.state.item : null;
    this.set({ layouts, active: active?.id ?? null, item });
    void this.draw();
  }

  private dropPicture(): void {
    if (this.state.picture !== null) URL.revokeObjectURL(this.state.picture.url);
  }

  /** Asks the engine for the picture of the layout on the page. */
  private async draw(): Promise<void> {
    const asked = ++this.drawAsked;
    const id = this.state.active;
    if (id === null) {
      this.dropPicture();
      this.set({ picture: null, drawing: false });
      return;
    }
    this.set({ drawing: true });
    try {
      const sample = this.batchSample();
      const bytes = await this.main.host.frame("layouts.render", { id, scale: PICTURE_SCALE, ...(sample === null ? {} : { sample }) });
      if (asked !== this.drawAsked) return;
      const { header, data } = decodeFrame<PictureHeader>(bytes);
      if (header.kind !== "png") throw new Error("The page's picture is not a PNG.");
      const url = URL.createObjectURL(new Blob([data], { type: "image/png" }));
      this.dropPicture();
      this.set({ picture: { layout: id, url, warnings: header.warnings ?? [] }, drawing: false });
    } catch (error) {
      if (asked !== this.drawAsked) return;
      this.set({ drawing: false });
      this.main.toast("error", errorMessage(error));
    }
  }

  /** Runs one layout command and follows the list it sends back. */
  private async change(command: string, args: Record<string, unknown>, want?: (report: LayoutReport) => number | null): Promise<boolean> {
    const report = await this.main.command<LayoutReport>(command, args);
    if (report === null) return false;
    const { workspace } = this.main.get();
    // The list is in the answer, so the change of revision needs no second reading.
    this.loaded = `${workspace.path}|${workspace.revision}`;
    this.listAsked++;
    this.take(report.layouts, want ? want(report) : this.state.active);
    return true;
  }

  // ---- layouts ----

  current(): Layout | null {
    return this.state.layouts.find((layout) => layout.id === this.state.active) ?? null;
  }

  pick = (id: number): void => {
    if (id === this.state.active) return;
    this.set({ active: id, item: null });
    void this.draw();
  };

  create = (): Promise<boolean> => this.change("layouts.create", {}, (report) => report.ids[0] ?? this.state.active);

  /** Makes a page of overlays by condition and shows it. What was left out is told. */
  async overlays(args: OverlayArgs): Promise<boolean> {
    let notes: string[] = [];
    // A page drawn for one sample of a group would hide the conditions.
    this.set({ batchGroup: null, batchAt: 0 });
    const done = await this.change("layouts.overlays", { ...args }, (report) => {
      notes = (report as LayoutReport & { notes?: string[] }).notes ?? [];
      return report.ids[0] ?? this.state.active;
    });
    if (done && notes.length > 0) this.main.toast("info", `Made the overlays, with ${notes.length === 1 ? "a note" : `${notes.length} notes`}.`, notes);
    return done;
  }

  remove = (id: number): Promise<boolean> => this.change("layouts.remove", { id });

  /** Stores a layout as it now is, as one step of undo called `label`. */
  private store(layout: Layout, label: string): Promise<boolean> {
    const { id, ...record } = layout;
    return this.change("layouts.update", { id, layout: record, label });
  }

  rename(id: number, name: string): Promise<boolean> {
    const layout = this.state.layouts.find((row) => row.id === id);
    const trimmed = name.trim();
    if (!layout || trimmed === "" || trimmed === layout.name) return Promise.resolve(false);
    return this.store({ ...layout, name: trimmed }, `Rename layout to ${trimmed}`);
  }

  // ---- items ----

  pickItem = (id: number | null): void => {
    if (id !== this.state.item) this.set({ item: id });
  };

  /** Puts a plot on the page: a histogram overlay of the selected samples, or of the sample in focus. */
  async addPlot(): Promise<void> {
    const layout = this.current();
    if (!layout) return;
    const { samples, selected, focus } = this.main.get();
    let from = samples.filter((row) => selected.has(row.id)).map((row) => row.id);
    if (from.length === 0 && focus !== null) from = [focus];
    if (from.length === 0) from = samples.slice(0, 1).map((row) => row.id);
    from = from.slice(0, NEW_LAYERS);
    const first = from[0];
    const parameters = first === undefined ? [] : await this.parameters(first);
    const id = freeItemId(layout);
    const size = 216;
    const plot: PlotItem = {
      id,
      kind: "plot",
      ...freePlace(layout, size + 40),
      width: size,
      height: size,
      x_param: parameters[0]?.name ?? "",
      y_param: null,
      y_mode: "count",
      legend: true,
      gates: true,
      layers: withLayers([], from),
    };
    if (plot.x_param === "") {
      this.main.toast("error", "Add a sample first: a plot needs a parameter to show.");
      return;
    }
    if (await this.store({ ...layout, items: [...layout.items, plot] }, "Add plot to layout")) this.set({ item: id });
  }

  async addText(): Promise<void> {
    const layout = this.current();
    if (!layout) return;
    const id = freeItemId(layout);
    const width = 180;
    const height = 40;
    const place = freePlace(layout, height + 10);
    // A new text box has a black line around it, as FlowJo's has.
    const text: TextItem = { id, kind: "text", x: place.x, y: place.y, text: "Text", size: 14, width, height, border: "#000000" };
    if (await this.store({ ...layout, items: [...layout.items, text] }, "Add text to layout")) this.set({ item: id });
  }

  /** Stores one changed item. */
  async changeItem(item: Item, label: string): Promise<void> {
    const layout = this.current();
    if (layout) await this.store(withItem(layout, item), label);
  }

  async removeItem(id: number): Promise<void> {
    const layout = this.current();
    const item = layout?.items.find((entry) => entry.id === id);
    if (!layout || !item) return;
    await this.store(
      { ...layout, items: layout.items.filter((entry) => entry.id !== id) },
      item.kind === "plot" ? "Remove plot from layout" : "Remove text from layout",
    );
  }

  // ---- what a plot can show ----

  /** The parameters of a sample, by short name. */
  parameters(sample: number): Promise<ScaleRow[]> {
    let rows = this.scales.get(sample);
    if (!rows) {
      rows = this.main.host.call<ScaleRow[]>("scales.list", { sample }).catch(() => []);
      this.scales.set(sample, rows);
    }
    return rows;
  }

  /** The populations of a sample. */
  populations(sample: number): Promise<TreeReply | null> {
    let tree = this.trees.get(sample);
    if (!tree) {
      tree = this.main.host.call<TreeReply>("gates.tree", { sample }).catch(() => null);
      this.trees.set(sample, tree);
    }
    return tree;
  }

  // ---- batch ----

  /** The group the layout is being repeated over. */
  batchGroup(): BatchGroup | null {
    return this.state.groups.find((group) => group.id === this.state.batchGroup) ?? null;
  }

  /** The sample whose page of the batch is shown, when a batch is being set up. */
  batchSample(): number | null {
    return this.batchGroup()?.members[this.state.batchAt] ?? null;
  }

  /** Picks the group to repeat over, or none to show the layout as it is stored. */
  setBatchGroup = (group: number | null): void => {
    this.set({ batchGroup: group, batchAt: 0 });
    void this.draw();
  };

  /** Shows the page of the next or the previous sample of the group. */
  stepBatch = (by: number): void => {
    const count = this.batchGroup()?.members.length ?? 0;
    const at = Math.min(Math.max(this.state.batchAt + by, 0), Math.max(0, count - 1));
    if (at === this.state.batchAt) return;
    this.set({ batchAt: at });
    void this.draw();
  };

  setArrange = (arrange: Arrange): void => this.set({ arrange });

  setColumns = (columns: number): void => {
    if (Number.isFinite(columns)) this.set({ columns: Math.min(24, Math.max(1, Math.round(columns))) });
  };

  /** Asks where to save, and writes the layout once for every sample of the group. */
  async exportBatch(): Promise<void> {
    const layout = this.current();
    const group = this.batchGroup();
    if (!layout || !group) return;
    const { dpi, arrange, columns, format } = this.state;
    const kind = EXPORT_FORMATS[format];
    const path = await this.main.host.pickSavePath({
      title:
        format === "pdf"
          ? "Export the batch as one PDF"
          : format === "pptx"
            ? "Export the batch as one PowerPoint deck"
          : arrange === "pages"
            ? `Export a ${kind.label} for every sample`
            : `Export the batch as a ${kind.label}`,
      defaultName: `${layout.name} ${group.name}.${format}`,
      filters: [{ name: kind.filter, extensions: format === "jpg" ? ["jpg", "jpeg"] : [format] }],
    });
    if (path === null) return;
    await this.main.perform(`Exporting ${layout.name} over ${group.name}`, async () => {
      const report = await this.main.host.call<BatchReport>("layouts.batch", { id: layout.id, group: group.id, path, dpi, arrange, columns });
      const shown = report.files.slice(0, 3).map((file) => file.path);
      if (report.files.length > shown.length) shown.push(`and ${report.files.length - shown.length} more beside them`);
      let made: string;
      if (format === "pdf") {
        const pages = report.files[0]?.pages ?? 0;
        made = `a PDF of ${pages === 1 ? "1 page" : `${pages} pages`}`;
      } else if (format === "pptx") {
        const slides = report.files[0]?.pages ?? 0;
        made = `a PowerPoint deck of ${slides === 1 ? "1 slide" : `${slides} slides`} at ${dpi} dpi`;
      } else {
        const noun = format === "png" || format === "jpg" ? "image" : `${kind.label} file`;
        const images = report.files.length === 1 ? `1 ${noun}` : `${report.files.length} ${noun}s`;
        made = kind.vector ? images : `${images} at ${dpi} dpi`;
      }
      this.main.toast("info", `Exported ${layout.name} for ${report.samples} samples of ${group.name}: ${made}.`, [...shown, ...report.warnings]);
    });
  }

  // ---- export ----

  setDpi = (dpi: number): void => this.set({ dpi });

  setFormat = (format: ExportFormat): void => {
    if (format in EXPORT_FORMATS) this.set({ format });
  };

  /** Asks where to save, and writes the layout on the page there in the chosen format. */
  async exportLayout(): Promise<void> {
    const layout = this.current();
    if (!layout) return;
    const { dpi, format } = this.state;
    const kind = EXPORT_FORMATS[format];
    const path = await this.main.host.pickSavePath({
      title: `Export the layout as ${format === "svg" ? "an SVG" : format === "pdf" ? "a PDF" : `a ${kind.label}`}`,
      defaultName: `${layout.name}.${format}`,
      filters: [{ name: kind.filter, extensions: format === "jpg" ? ["jpg", "jpeg"] : [format] }],
    });
    if (path === null) return;
    await this.main.perform(`Exporting ${layout.name}`, async () => {
      const report = await this.main.host.call<ExportReport>("layouts.export", { id: layout.id, path, dpi });
      const size = `${report.width.toLocaleString("en-US")} by ${report.height.toLocaleString("en-US")}`;
      this.main.toast(
        "info",
        kind.vector ? `Exported ${layout.name} as ${kind.label}: ${size} points.` : `Exported ${layout.name}: ${size} pixels at ${dpi} dpi.`,
        [report.path, ...report.warnings],
      );
    });
  }
}

let current: LayoutStore | null = null;

/** The layouts' store, made on first use from the main store. */
export function layoutStore(main: Store): LayoutStore {
  if (current === null || current.main !== main) current = new LayoutStore(main);
  return current;
}

export function useLayoutState(store: LayoutStore): LayoutState {
  return useSyncExternalStore(store.subscribe, store.get);
}
