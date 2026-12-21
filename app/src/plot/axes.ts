import type { Axis, GateSpec } from "../engine/types";

/** The parameters a first look at a sample starts with: scatter, area. Positions in the list. */
export function defaultAxes(parameters: readonly { name: string }[]): [number, number] {
  const find = (pattern: RegExp) => parameters.findIndex((parameter) => pattern.test(parameter.name));
  const x = find(/^FSC.*-A$/i) >= 0 ? find(/^FSC.*-A$/i) : find(/^FSC/i);
  const y = find(/^SSC.*-A$/i) >= 0 ? find(/^SSC.*-A$/i) : find(/^SSC/i);
  const first = x >= 0 ? x : 0;
  const second = y >= 0 && y !== first ? y : first === 0 ? Math.min(1, parameters.length - 1) : 0;
  return [first, second];
}

/**
 * The positions of the parameters on the axes: the ones remembered by name
 * where the sample has them, and the usual ones otherwise.
 */
export function chosenAxes(
  parameters: readonly { index: number; name: string }[],
  remembered: readonly [string, string] | undefined,
): [number, number] | null {
  if (parameters.length === 0) return null;
  const usual = defaultAxes(parameters);
  const at = (axis: 0 | 1): number =>
    parameters.find((row) => row.name === remembered?.[axis])?.index ?? parameters[usual[axis]]?.index ?? 0;
  return [at(0), at(1)];
}

/** The parameters a stored gate lies on, y null on a histogram, or null when it is no gate on this sample. */
export function gateAxes(gate: GateSpec | null): { x: number; y: number | null } | null {
  return gate === null ? null : { x: gate.x, y: gate.type === "range" ? null : gate.y };
}

/** Whether a gate on `gate` is drawn on a plot of `shown`, either way round. */
export function onAxes(gate: { x: number; y: number | null }, shown: { x: number; y: number | null }): boolean {
  if (gate.y === null || shown.y === null) return gate.y === shown.y && gate.x === shown.x;
  return (gate.x === shown.x && gate.y === shown.y) || (gate.x === shown.y && gate.y === shown.x);
}

/**
 * The data value at a position along an axis, 0 at its start and 1 at its
 * end. Positions beyond the ends continue the curve's last step.
 */
export function valueAt(axis: Axis, position: number): number {
  const { curve } = axis;
  const steps = curve.length - 1;
  if (steps < 1) return axis.min;
  const at = position * steps;
  const step = Math.min(steps - 1, Math.max(0, Math.floor(at)));
  const low = curve[step] as number;
  const high = curve[step + 1] as number;
  return low + (at - step) * (high - low);
}

/** The position of a data value along an axis: the opposite of `valueAt`. */
export function positionOf(axis: Axis, value: number): number {
  const { curve } = axis;
  const steps = curve.length - 1;
  if (steps < 1 || Number.isNaN(value)) return Number.NaN;
  // The step whose two ends the value lies between, by halving.
  let low = 0;
  let high = steps;
  while (high - low > 1) {
    const middle = (low + high) >> 1;
    if ((curve[middle] as number) <= value) low = middle;
    else high = middle;
  }
  const from = curve[low] as number;
  const to = curve[low + 1] as number;
  return to === from ? low / steps : (low + (value - from) / (to - from)) / steps;
}

const SCALE_NAMES: Record<Axis["scale"]["type"], string> = {
  linear: "linear",
  log: "log",
  biex: "biexponential",
  arcsinh: "arcsinh",
  logicle: "Logicle",
  hyperlog: "Hyperlog",
};

/** What a scale is called in a sentence. */
export function scaleName(axis: Axis): string {
  return SCALE_NAMES[axis.scale.type];
}
