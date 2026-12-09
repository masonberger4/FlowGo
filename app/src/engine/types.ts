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

export interface Axis {
  name: string;
  label?: string;
  scale: string;
  min: number;
  max: number;
  ticks: Tick[];
}

export interface DensityHeader {
  kind: "density";
  bins: [number, number];
  /** Events in the sample. */
  events: number;
  /** Events counted into the grid. */
  shown: number;
  /** Of those, the events beyond an axis, which are counted on its edge. */
  clipped: number;
  /** The largest count of any bin. */
  peak: number;
  x: Axis;
  y: Axis;
}
