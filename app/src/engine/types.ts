// What the engine sends back, as crates/flowgo-app declares it. The
// interface holds only these small values, never events.

export interface WorkspaceState {
  open: boolean;
  path: string | null;
  name: string | null;
  /** Goes up with every change to the workspace. */
  revision: number;
  samples: number;
  events: number;
  /** The label of the step undo would take back. */
  undo: string | null;
  /** The label of the step redo would bring back. */
  redo: string | null;
}

export interface SampleRow {
  id: number;
  name: string;
  path: string;
  events: number;
  bytes: number;
  well: string | null;
  plate: string | null;
  cytometer: string | null;
  date: string | null;
  panel: string;
  parameters: number;
  /** The FCS file is no longer where the workspace recorded it. */
  missing: boolean;
  /** What the sample holds, by name, from a plate map or a set keyword. Left out when there is nothing. */
  labels?: Record<string, string>;
}

export interface Skipped {
  path: string;
  reason: string;
}

export interface AddReport {
  added: number[];
  skipped: Skipped[];
  state: WorkspaceState;
}

export interface StepReport {
  done: boolean;
  label: string | null;
  state: WorkspaceState;
}

export interface Recent {
  path: string;
  name: string;
  opened_unix_ms: number;
  exists: boolean;
}

export interface MemoryReport {
  limit: number;
  used: number;
  peak: number;
}

export interface AppInfo {
  version: string;
  workspace_extension: string;
  template_extension: string;
  cache_dir: string;
  memory: MemoryReport;
  recent: Recent[];
  state: WorkspaceState;
}

export interface PanelParameter {
  name: string;
  label?: string;
  range: number;
}

export interface Panel {
  v: number;
  parameters: PanelParameter[];
}

/** An error from the engine: a code to branch on and a sentence to show. */
export interface EngineError {
  code: string;
  message: string;
}

export function isEngineError(value: unknown): value is EngineError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as EngineError).code === "string" &&
    typeof (value as EngineError).message === "string"
  );
}

/** A sentence for any failure, whatever threw it. */
export function errorMessage(error: unknown): string {
  if (isEngineError(error)) return error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}

export interface Tick {
  /** Position along the axis, 0 at its start and 1 at its end. */
  at: number;
  /** Text beside the tick. Minor ticks have none. */
  label?: string;
}

/** The kinds of scale the engine fits to events (`scales.fit`). */
export type FitType = "linear" | "log" | "biex";

/** An axis scale and its settings (crates/flowgo-app/src/gating.rs, `ScaleSpec`). */
export type ScaleSpec =
  | { type: "linear"; min: number; max: number }
  | { type: "log"; offset: number; decades: number }
  | { type: "biex"; pos: number; neg: number; width_basis: number; max_range: number }
  | { type: "arcsinh"; t: number; m: number; a: number }
  | { type: "logicle"; t: number; w: number; m: number; a: number }
  | { type: "hyperlog"; t: number; w: number; m: number; a: number };

export interface Axis {
  /** The parameter's position in the sample. */
  index: number;
  name: string;
  label?: string;
  scale: ScaleSpec;
  /** True when the scale is stored for the sample, false when it is FlowGo's default. */
  stored: boolean;
  /** The data values at the two ends of the axis. */
  min: number;
  max: number;
  ticks: Tick[];
  /**
   * The data value at evenly spaced positions from the start of the axis to
   * its end. Values between two of them are found by a straight line, which
   * is how the interface places a gate without knowing the scale.
   */
  curve: number[];
}

interface PlotHeader {
  sample: number;
  /** The population shown, or null for all events. */
  population: number | null;
  /** The workspace's revision the plot was made at. */
  revision: number;
  /** Events in the sample. */
  events: number;
  /** Events counted: the population's events that have a value on every axis. */
  shown: number;
  /** The largest count of any bin. */
  peak: number;
  x: Axis;
  /** The other sample whose events were counted, when one was asked for. */
  control?: number;
  /** With a control: how many of its events are inside each gate of `sample`. */
  gates?: { id: number; count: number | null; of_parent: number | null }[];
}

export interface GridHeader extends PlotHeader {
  kind: "grid";
  bins: [number, number];
  y: Axis;
}

export interface HistogramHeader extends PlotHeader {
  kind: "histogram";
  bins: [number];
}

/** The part of an axis inside a rectangle or range gate. A missing end has no limit. */
export interface Span {
  min?: number | null;
  max?: number | null;
  /** Whether events in the upper end's own bin are inside. True when left out. */
  max_inclusive?: boolean;
}

/**
 * The outline of a gate (crates/flowgo-app/src/gating.rs, `GateSpec`). `x`
 * and `y` are positions of parameters in the sample. Polygons, rectangles
 * and ranges are in data units; an ellipse is in grid units, 0 to 256 along
 * each axis as drawn.
 */
export type GateSpec =
  | { type: "polygon"; x: number; y: number; vertices: [number, number][] }
  | { type: "rectangle"; x: number; y: number; x_range: Span; y_range: Span }
  | { type: "ellipse"; x: number; y: number; foci: [[number, number], [number, number]]; distance: number }
  | { type: "range"; x: number; range: Span }
  /** Only for adding: it is stored as four rectangles. */
  | { type: "quadrant"; x: number; y: number; split: [number, number] }
  /**
   * Two halves split across parameter x at `split`: two range gates on a
   * histogram (y null), or on a dot plot two rectangles open along y.
   */
  | { type: "bisector"; x: number; y: number | null; split: number };

export type PopulationKind = "polygon" | "rectangle" | "ellipse" | "range" | "not" | "and" | "or";

/** One population of a sample's gating tree, with its count. */
export interface PopulationRow {
  id: number;
  name: string;
  /** The population it is gated from, or null for all events. */
  parent: number | null;
  kind: PopulationKind;
  /** Null for a boolean rule, and for a gate on a parameter the sample lacks. */
  gate: GateSpec | null;
  inverted: boolean;
  /** The names of the gate's parameters. */
  parameters: string[];
  operands?: number[];
  /** Null when the population cannot be evaluated on this sample. */
  count: number | null;
  /** Percent of the parent's events. */
  of_parent: number | null;
  /** Percent of the sample's events. */
  of_total: number | null;
  /** Why the population cannot be evaluated on this sample. */
  problem?: string;
  /** True when an automatic gate made it: `math.gate` says why it is where it is. */
  auto?: boolean;
  /** True when it is a copy of another sample's, a group's or a template's gate: `math.gate` says from where. */
  copied?: boolean;
}

/** The reply of `gates.tree`: parents come before their children. */
export interface TreeReply {
  sample: number;
  events: number;
  revision: number;
  /** Why there are no counts, when the sample's events cannot be read. */
  problem?: string;
  populations: PopulationRow[];
}

/** The reply of every edit of gates or scales. */
export interface GateReport {
  done: boolean;
  label: string | null;
  /** The populations the step made, in order. */
  ids: number[];
  state: WorkspaceState;
}

/** The reply of `gates.auto.preview`: the outline under a point, not stored. */
export interface AutoPreview {
  /** Null where no gate can be placed, such as an empty part of the plot. */
  gate: GateSpec | null;
  inside: number;
  of: number;
}

/** What a step of `gates.auto.plate` looks for. */
export type AutoKind = "cells" | "single_cells" | "live";

/** How tight the outline of an automatic gate is. The live gate has no such setting. */
export type AutoTightness = "loose" | "usual" | "tight";

/** One gate of the series `gates.auto.plate` places. `x` and `y` are positions in the sample in focus. */
export interface AutoStepSpec {
  kind: AutoKind;
  name?: string;
  x: number;
  y: number;
  tightness?: AutoTightness;
}

/** Cells off the instrument's scale, whose dye the live gate reads on other detectors. */
export interface OffScale {
  /** The derived parameter the live gates are on. */
  parameter: string;
  /** The unmixed dye it stands for. */
  dye: string;
  samples: number;
  cells: number;
  /** Those the live gates keep. */
  kept: number;
  detectors: string[];
  /** Empty when the dye cannot be read, and then none is kept. */
  read_on: string[];
}

/** The reply of `gates.auto.lines`: the plate-map columns that can tell cell lines apart for the live gate. */
export interface LineColumns {
  /** The one FlowGo takes by itself: it is called Cell line or the like. */
  usual: string | null;
  /** `values`: how many different ones the samples have. */
  columns: { name: string; values: number; samples: number }[];
}

/** Which cell lines have a live line of their own. */
export interface LiveLines {
  /** The plate-map column that told them apart. Null: one line for all samples. */
  column: string | null;
  asked: boolean;
  columns: string[];
  /** `own` is false for one without a clear gap of its own, which follows all the samples together. */
  lines: { value: string; samples: number; own: boolean; kept_percent: number }[];
  /** Samples without a value in the column. */
  unnamed: number;
  /** What holds for whole cell lines, in sentences: nearly all cells dyed, nothing to tell by, or the advice to unmix first. */
  notes: string[];
}

/** The reply of `gates.auto.plate`. */
export interface AutoPlateReport extends GateReport {
  gated: number;
  /** Samples with too few events for a fit of their own, given the gate of all the samples together. */
  shared: number;
  /** Samples whose live gate was set by the width of the live cluster: together they show no dead one. */
  lone: number;
  /** Samples with one group of cells on the dye, whose live gate follows the gap of the other samples. */
  borrowed: number;
  /** Live gates on a corrected dye, because some cells are too bright for the instrument. One entry per matrix. */
  off_scale: OffScale[];
  /** Null when no live gate was placed. */
  live_lines: LiveLines | null;
  /** The gates worth a look, sample by sample, and why. */
  review: { sample: number; name: string; gate: string; reason: string }[];
  skipped: { sample: number; name: string; reason: string }[];
}

/** One row of `scales.list`. */
export interface ScaleRow {
  index: number;
  name: string;
  label?: string;
  scale: ScaleSpec;
  stored: boolean;
  /** True for a compensated, unmixed or derived parameter: `math.event` shows one event's math. */
  calculated?: boolean;
}

export type StatName =
  | "count"
  | "freq_parent"
  | "freq_grandparent"
  | "freq_total"
  | "freq_of"
  | "mean"
  | "geometric_mean"
  | "median"
  | "percentile"
  | "mode"
  | "sd"
  | "cv"
  | "robust_sd"
  | "robust_cv"
  | "mad"
  | "mad_percent";

/** One request of `stats.compute`, which answers `{ values }` in request order. */
export interface StatSpec {
  /** The population, or nothing for all events. */
  population?: number | null;
  stat: StatName;
  /** The parameter's position, for a statistic of a parameter. */
  parameter?: number;
  /** 0 to 100, for `percentile`. */
  percentile?: number;
  /** The other population, for `freq_of`. */
  of?: number;
}

// ---- FlowJo workspaces (crates/flowgo-app/src/flowjo) ----

/** One population of a sample in a FlowJo workspace. */
export interface WspPopulationRow {
  name: string;
  /** 0 for a population gated from all events. */
  depth: number;
  kind: PopulationKind | "other";
  /** The event count FlowJo stored. */
  count: number | null;
  /** Why FlowGo leaves the population out, when it does. */
  problem?: string;
}

/** One sample of a FlowJo workspace, and where its FCS file is. */
export interface WspSampleRow {
  /** FlowJo's sampleID. */
  id: string;
  name: string;
  events: number | null;
  well: string | null;
  plate: string | null;
  /** Where the FCS file is: where FlowJo last saw it, found elsewhere, or not found. */
  link: "recorded" | "found" | "ambiguous" | "missing";
  file: string | null;
  /** Where FlowJo last saw the file. */
  recorded: string;
  populations: WspPopulationRow[];
}

/** The reply of `flowjo.inspect`. */
export interface WspPreview {
  path: string;
  name: string;
  /** The FlowJo version that wrote the file. */
  version: string | null;
  bytes: number;
  samples: WspSampleRow[];
  groups: { name: string; samples: number }[];
  found: number;
  missing: number;
  ambiguous: number;
  populations: number;
  /** Populations FlowGo cannot evaluate yet. */
  left_out: number;
  matrices: number;
  tables: number;
  layouts: number;
  /** The folders that were searched for FCS files. */
  searched: string[];
  /** A FlowGo workspace file next to the .wsp file that does not exist yet. */
  suggested: string;
}

/** The reply of `flowjo.import`. */
export interface FlowJoImportReport {
  workspace: string;
  added: number[];
  /** Each new sample with FlowJo's id of the sample it came from. */
  links: { sample: number; wsp: string }[];
  skipped: { path: string; reason: string }[];
  populations: number;
  scales: number;
  matrices: number;
  /** The groups that were imported. */
  groups: number;
  /** The layouts that were imported. */
  layouts: number;
  /** What was left out of the populations, groups and layouts, one line each. */
  left_out: string[];
  left_out_total: number;
  state: WorkspaceState;
}

/** The reply of `flowjo.save`. */
export interface FlowJoSaveReport {
  path: string;
  bytes: number;
  samples: number;
  populations: number;
  /** The FlowJo workspace the file was built on, when there was one. */
  based_on: string | null;
  /** Elements written anew. 0 means the file is identical to FlowJo's. */
  changed: number;
  notes: string[];
}

// ---- compensation and unmixing (crates/flowgo-app/src/comp.rs) ----

/** What a control sample is for. `auto` lets its name and events decide. */
export type ControlUse = "unstained" | "stain" | "auto";

export interface ControlSpec {
  sample: number;
  use: ControlUse;
  /** The name of its stain, such as "PE". */
  stain?: string;
  /** The detector that measures its stain, by name. Without one the engine finds it. */
  detector?: string;
}

export type CompMethod = "compensation" | "spectral";

export interface DetectorRow {
  name: string;
  /** The stain the instrument names for the detector. */
  stain: string | null;
}

/** The reply of `comp.channels`. */
export interface ChannelReply {
  detectors: DetectorRow[];
  /** The method that suits the instrument. */
  method: CompMethod;
  cytometer: string | null;
}

/** One control as the engine saw it. */
export interface ControlRow {
  sample: number;
  name: string;
  outcome: "unstained" | "stain" | "failed";
  stain: string | null;
  /** The detector its stain is brightest in, as a position among the detectors. */
  detector: number | null;
  /** The unstained control the stains were compared with. */
  reference: boolean;
  events: number;
  /** The events looked at: on scale and inside the scatter gate. */
  gated: number;
  positive: number | null;
  negative: number | null;
  /** The stain index. */
  separation: number | null;
  /** Its spectrum over the detectors, with the brightest at 1. */
  signal: number[] | null;
  problem: string | null;
  notices: string[];
}

export interface AfRow {
  label: string;
  signal: number[];
  events: number;
  brightness: number;
}

export interface AfReport {
  signatures: AfRow[];
  events: number;
  /** How much of the unstained events the signatures describe, 0 to 1. */
  explained: number | null;
}

export interface OutputSpec {
  detector: string;
  label: string | null;
  /** The result's name as a parameter, such as "Comp-B5 (575)-A". */
  name: string;
}

export interface MatrixSpec {
  name: string;
  spectral: boolean;
  detectors: string[];
  outputs: OutputSpec[];
  /** One value per output and detector, row by row. */
  values: number[];
}

/** The reply of `comp.run`. Nothing is stored by it. */
export interface CompPreview {
  method: CompMethod;
  detectors: DetectorRow[];
  controls: ControlRow[];
  autofluorescence: AfReport | null;
  matrix: MatrixSpec | null;
  /** Why there is no matrix. */
  problem: string | null;
  notes: string[];
  /** How far the matrix can be trusted, when one was built. */
  quality?: CompQuality | null;
}

/** One stain of a matrix and how far its signature can be trusted. */
export interface StainQuality {
  stain: string;
  detector: string;
  grade: "good" | "weak" | "poor";
  /** The stain index of its best control. */
  stain_index?: number;
  /** The stained events behind the signature. */
  stained: number;
  /** How many controls carried the stain, and the samples that were used. */
  controls: number;
  used: number[];
  best: number;
  reasons?: string[];
  /** Controls left out because they show only another stain's light. */
  shows_only?: { stain: string; controls: number }[];
  /** How much wider the other rows make this stain's results (1 is no wider). */
  spread_factor?: number;
  /** Where the unstained controls land in this stain after unmixing. */
  background_median?: number;
  background_spread?: number;
}

/** How far a matrix can be trusted. It is kept with the matrix. */
export interface CompQuality {
  /** The grade of the weakest stain. */
  grade: "good" | "weak" | "poor";
  stains: StainQuality[];
  unstained_events?: number;
  /** How many of the samples the matrix is for were looked at for light no row explains, when that was checked. */
  samples_checked?: number;
  /** That light, when enough of them carry the same: a dye without a control, say. */
  unexplained?: { samples: number[]; looked_at: number; detectors: string[]; share: number };
  /** The samples in which part of the cells (`share`) read below zero in the file, the largest share first, and the stains that come out too low there. */
  reads_low?: {
    samples: { sample: number; detector: string; share: number }[];
    looked_at: number;
    detectors: string[];
    stains: string[];
  };
  /** The stains that got no row, because their controls are brightest where that dye does not shine. */
  wrong_color?: WrongColor[];
}

export interface WrongColor {
  stain: string;
  /** The dye the stain's name speaks of. */
  dye: string;
  /** Where its controls are brightest, and where the dye should be. */
  detector: string;
  expected?: string;
  controls: number[];
  /** Samples that show the dye well, the brightest first. */
  brighter?: number[];
}

/** What a matrix was made from. */
export interface CompSetup {
  controls: ControlSpec[];
  autofluorescence: boolean;
  quality?: CompQuality | null;
}

export interface LeftOut {
  sample: number;
  name: string | null;
  reason: string;
}

/** The gates a change of matrix would take away (crates/flowgo-app/src/lost_gates.rs). */
export interface LostGates {
  gates: { gate: string; parameters: string[]; samples: number }[];
  /** The populations that would go with those gates. */
  inside: string[];
  samples: number;
  text: string;
}

/** The reply of `comp.apply`, `comp.assign` and `comp.remove`. */
export interface CompReport {
  done: boolean;
  label: string | null;
  matrix: number | null;
  assigned: number[];
  left_out: LeftOut[];
  /** The gates that would have been lost, when the step was to hold for them. Nothing was stored then. */
  held?: LostGates;
  state: WorkspaceState;
}

/** One control FlowGo would take (crates/flowgo-app/src/controlmap.rs). */
export interface Proposed extends ControlSpec {
  name: string;
  well: string | null;
  /** Why FlowGo would take it, as a sentence. */
  why: string;
  /** What the plate map says of it, when that is why. */
  says?: string;
  /** It is not among the samples asked about. */
  elsewhere?: boolean;
}

/** A text of the plate map's stain columns that FlowGo cannot read. */
export interface AskedStain {
  text: string;
  samples: number;
  /** The first few wells that have it. */
  wells: string[];
}

/** The reply of `comp.propose`. Nothing is stored by it. */
export interface Proposal {
  source: "map" | "plate_map" | "names" | "cells" | "none";
  map: string | null;
  controls: Proposed[];
  asked: AskedStain[];
  notes: string[];
  /** The names of the control maps that are kept. */
  maps: string[];
}

/** One control well of a control map. */
export interface MapEntry {
  well: string;
  use: ControlUse;
  stain?: string;
  detector?: string;
}

/** Which wells of a plate hold the controls, kept by name on this computer. */
export interface ControlMap {
  name: string;
  entries: MapEntry[];
}

/** The reply of `comp.unmix`. */
export interface UnmixReply {
  controls: Proposed[];
  preview: CompPreview;
  report: CompReport;
  saved_map: string | null;
  notes: string[];
}

/** A stored matrix in the list of `comp.list`. */
export interface MatrixRow {
  id: number;
  name: string;
  spectral: boolean;
  outputs: string[];
  detectors: number;
  samples: number[];
}

/** The reply of `comp.get`. */
export interface StoredMatrix {
  id: number;
  matrix: MatrixSpec;
  samples: number[];
  setup: CompSetup | null;
}

/** One file `events.export` wrote. */
export interface ExportedFile {
  path: string;
  events: number;
  bytes: number;
}

/** What `events.export` did. */
export interface ExportedEvents {
  files: ExportedFile[];
  /** Samples left out, and why. */
  warnings: string[];
}

// ---- Gating-ML 2.0 (crates/flowgo-app/src/flowjo/gatingml.rs) ----

export interface GatingMlExported {
  path: string;
  bytes: number;
  populations: number;
  /** One line for each population that is not in the file, with the reason. */
  left_out: string[];
  notes: string[];
}

export interface GatingMlImported {
  populations: number;
  scales: number;
  /** One line for each gate that was not added, with the reason. */
  left_out: string[];
  notes: string[];
  state: WorkspaceState;
}

export interface TemplateCounts {
  groups: number;
  populations: number;
  matrices: number;
  derived: number;
  layouts: number;
}

export interface TemplateSaved {
  path: string;
  counts: TemplateCounts;
}

export interface TemplateApplied {
  counts: TemplateCounts;
  state: WorkspaceState;
}
