import type { PanelParameter } from "../engine/types";

/** The parameters a first look at a sample starts with: scatter, area. */
export function defaultAxes(parameters: readonly PanelParameter[]): [number, number] {
  const find = (pattern: RegExp) => parameters.findIndex((parameter) => pattern.test(parameter.name));
  const x = find(/^FSC.*-A$/i) >= 0 ? find(/^FSC.*-A$/i) : find(/^FSC/i);
  const y = find(/^SSC.*-A$/i) >= 0 ? find(/^SSC.*-A$/i) : find(/^SSC/i);
  const first = x >= 0 ? x : 0;
  const second = y >= 0 && y !== first ? y : first === 0 ? Math.min(1, parameters.length - 1) : 0;
  return [first, second];
}
