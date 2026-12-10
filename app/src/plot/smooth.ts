// What the plot types make of the engine's counts: a smoothed grid for the
// density plot, contour lines at equal steps of probability, and a smoothed
// row of bins for the histogram. All of it works on the one frame the engine
// sent, so changing the plot type asks the engine for nothing.

/** The weights of a Gaussian of `sigma` cells, out to three sigma, summing to 1. */
export function gaussianKernel(sigma: number): Float32Array {
  const radius = Math.max(1, Math.ceil(sigma * 3));
  const weights = new Float32Array(radius * 2 + 1);
  let sum = 0;
  for (let i = -radius; i <= radius; i++) {
    const weight = Math.exp(-(i * i) / (2 * sigma * sigma));
    weights[i + radius] = weight;
    sum += weight;
  }
  for (let i = 0; i < weights.length; i++) weights[i] = (weights[i] as number) / sum;
  return weights;
}

/**
 * Blurs a grid with a Gaussian of `sigma` cells, one pass along the rows and
 * one along the columns. What would spread past the edge of the grid is
 * dropped, so the sum can only fall.
 */
export function blurGrid(
  values: ArrayLike<number>,
  columns: number,
  rows: number,
  sigma: number,
): Float32Array {
  const weights = gaussianKernel(sigma);
  const radius = (weights.length - 1) / 2;
  const across = new Float32Array(columns * rows);
  // Rows with nothing in them are common, and skipping them is most of the speed.
  const live = new Uint8Array(rows);
  for (let row = 0; row < rows; row++) {
    const start = row * columns;
    let first = -1;
    let last = -1;
    for (let column = 0; column < columns; column++) {
      if ((values[start + column] as number) !== 0) {
        if (first < 0) first = column;
        last = column;
      }
    }
    if (first < 0) continue;
    live[row] = 1;
    const from = Math.max(0, first - radius);
    const to = Math.min(columns - 1, last + radius);
    for (let column = from; column <= to; column++) {
      const low = Math.max(-radius, -column);
      const high = Math.min(radius, columns - 1 - column);
      let sum = 0;
      for (let k = low; k <= high; k++) {
        sum += (values[start + column + k] as number) * (weights[k + radius] as number);
      }
      across[start + column] = sum;
    }
  }
  const out = new Float32Array(columns * rows);
  for (let row = 0; row < rows; row++) {
    const low = Math.max(-radius, -row);
    const high = Math.min(radius, rows - 1 - row);
    const start = row * columns;
    for (let k = low; k <= high; k++) {
      if (live[row + k] === 0) continue;
      const weight = weights[k + radius] as number;
      const source = (row + k) * columns;
      for (let column = 0; column < columns; column++) {
        out[start + column] = (out[start + column] as number) + (across[source + column] as number) * weight;
      }
    }
  }
  return out;
}

/**
 * Blurs a row of bins with a Gaussian of `sigma` bins. Unlike a grid, a row
 * keeps its height at its two ends, where events off the scale pile up: a
 * bin there is averaged over the neighbours it has.
 */
export function blurRow(values: ArrayLike<number>, sigma: number): Float32Array {
  const weights = gaussianKernel(sigma);
  const radius = (weights.length - 1) / 2;
  const out = new Float32Array(values.length);
  for (let bin = 0; bin < values.length; bin++) {
    const low = Math.max(-radius, -bin);
    const high = Math.min(radius, values.length - 1 - bin);
    let sum = 0;
    let weight = 0;
    for (let k = low; k <= high; k++) {
      sum += (values[bin + k] as number) * (weights[k + radius] as number);
      weight += weights[k + radius] as number;
    }
    out[bin] = sum / weight;
  }
  return out;
}

/** The grid at half the size along each axis: each cell the sum of four. */
export function halveGrid(values: ArrayLike<number>, columns: number, rows: number): Float32Array {
  const halfColumns = columns >> 1;
  const halfRows = rows >> 1;
  const out = new Float32Array(halfColumns * halfRows);
  for (let row = 0; row < halfRows; row++) {
    const upper = row * 2 * columns;
    const lower = upper + columns;
    for (let column = 0; column < halfColumns; column++) {
      const at = column * 2;
      out[row * halfColumns + column] =
        (values[upper + at] as number) +
        (values[upper + at + 1] as number) +
        (values[lower + at] as number) +
        (values[lower + at + 1] as number);
    }
  }
  return out;
}

/**
 * The densities at which contours are drawn so that they enclose equal steps
 * of the events: with a step of 0.1, the first level's contour holds 90% of
 * them, the next 80%, down to 10%. Levels come out in rising order, and
 * fewer come out when the grid is too flat to tell them apart.
 */
export function probabilityLevels(density: Float32Array, step: number): number[] {
  const sorted = density.filter((value) => value > 0).sort();
  let total = 0;
  for (const value of sorted) total += value;
  if (total <= 0) return [];
  const levels: number[] = [];
  // Walking up from the thinnest cell, the mass left out grows.
  let outside = 0;
  let next = step;
  for (let i = 0; i < sorted.length && next < 1 - 1e-9; i++) {
    outside += sorted[i] as number;
    while (next < 1 - 1e-9 && outside >= next * total) {
      const level = sorted[i] as number;
      if (levels.length === 0 || level > (levels[levels.length - 1] as number)) levels.push(level);
      next += step;
    }
  }
  return levels;
}

/**
 * The lines along which a grid crosses each of `levels` (in rising order),
 * by marching squares. The grid is taken to be zero outside itself, so every
 * line closes. The answer has one list per level; a line piece is four
 * numbers, x1, y1, x2, y2, in cells: a cell's centre is at its index plus
 * one half.
 */
export function contourSegments(
  density: Float32Array,
  columns: number,
  rows: number,
  levels: readonly number[],
): number[][] {
  const lines: number[][] = levels.map(() => []);
  const lowest = levels[0];
  if (lowest === undefined) return lines;
  const at = (column: number, row: number): number =>
    column < 0 || row < 0 || column >= columns || row >= rows ? 0 : (density[row * columns + column] as number);
  for (let row = -1; row < rows; row++) {
    for (let column = -1; column < columns; column++) {
      const a = at(column, row); // lower left
      const b = at(column + 1, row); // lower right
      const c = at(column + 1, row + 1); // upper right
      const d = at(column, row + 1); // upper left
      const high = Math.max(a, b, c, d);
      if (high < lowest) continue;
      const low = Math.min(a, b, c, d);
      const x = column + 0.5;
      const y = row + 0.5;
      for (let index = 0; index < levels.length; index++) {
        const level = levels[index] as number;
        if (level > high) break;
        if (level <= low) continue;
        const code = (a >= level ? 1 : 0) | (b >= level ? 2 : 0) | (c >= level ? 4 : 0) | (d >= level ? 8 : 0);
        const out = lines[index] as number[];
        // The crossing on each side of the square, used only where there is one.
        const bottomX = x + (level - a) / (b - a);
        const rightY = y + (level - b) / (c - b);
        const topX = x + (level - d) / (c - d);
        const leftY = y + (level - a) / (d - a);
        switch (code) {
          case 1:
          case 14:
            out.push(x, leftY, bottomX, y);
            break;
          case 2:
          case 13:
            out.push(bottomX, y, x + 1, rightY);
            break;
          case 3:
          case 12:
            out.push(x, leftY, x + 1, rightY);
            break;
          case 4:
          case 11:
            out.push(x + 1, rightY, topX, y + 1);
            break;
          case 6:
          case 9:
            out.push(bottomX, y, topX, y + 1);
            break;
          case 7:
          case 8:
            out.push(x, leftY, topX, y + 1);
            break;
          case 5:
          case 10: {
            // Two opposite corners are inside: the middle says which pair joins.
            const middle = (a + b + c + d) / 4 >= level;
            if ((code === 5) === middle) {
              out.push(x, leftY, topX, y + 1, bottomX, y, x + 1, rightY);
            } else {
              out.push(x, leftY, bottomX, y, x + 1, rightY, topX, y + 1);
            }
            break;
          }
          default:
            break;
        }
      }
    }
  }
  return lines;
}

/** Ticks for an axis that counts from zero: at most about `wanted` round steps up to `top`. */
export function countTicks(top: number, wanted = 5): number[] {
  if (!(top > 0)) return [0];
  const rough = top / wanted;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((factor) => factor * power).find((candidate) => candidate >= rough) ?? rough;
  const ticks: number[] = [];
  for (let value = 0; value <= top * (1 + 1e-9); value += step) ticks.push(Number(value.toPrecision(12)));
  return ticks;
}
