import { describe, expect, it } from "vitest";
import {
  chosenParameters,
  formatStat,
  PARAMETER_STATS,
  parameterDetail,
  parameterTitle,
  readStatistics,
  statisticsText,
  statRequests,
  toggleParameter,
} from "../src/ui/statistics";

describe("statRequests", () => {
  it("asks for the count and the three frequencies of the population first", () => {
    expect(statRequests(7, [])).toEqual([
      { population: 7, stat: "count" },
      { population: 7, stat: "freq_parent" },
      { population: 7, stat: "freq_grandparent" },
      { population: 7, stat: "freq_total" },
    ]);
  });

  it("then asks for every statistic of every chosen parameter, in order", () => {
    const requests = statRequests(7, [2, 5]);
    expect(requests).toHaveLength(4 + 2 * PARAMETER_STATS.length);
    expect(requests.slice(4, 4 + PARAMETER_STATS.length)).toEqual([
      { population: 7, stat: "median", parameter: 2 },
      { population: 7, stat: "mean", parameter: 2 },
      { population: 7, stat: "geometric_mean", parameter: 2 },
      { population: 7, stat: "sd", parameter: 2 },
      { population: 7, stat: "cv", parameter: 2 },
      { population: 7, stat: "robust_sd", parameter: 2 },
      { population: 7, stat: "robust_cv", parameter: 2 },
    ]);
    expect(requests.at(-1)).toEqual({ population: 7, stat: "robust_cv", parameter: 5 });
  });

  it("names no population for all events", () => {
    expect(statRequests(null, [0]).every((request) => !("population" in request))).toBe(true);
    expect(statRequests(null, [0])[4]).toEqual({ stat: "median", parameter: 0 });
  });
});

describe("readStatistics", () => {
  it("lays the engine's values out by population and by parameter", () => {
    const values = [5610, 99.5, 48.4, 48.4, 1, 2, 3, 4, 5, 6, 7, 11, 12, 13, 14, 15, 16, 17];
    expect(readStatistics([2, 5], values)).toEqual({
      count: 5610,
      ofParent: 99.5,
      ofGrandparent: 48.4,
      ofTotal: 48.4,
      parameters: [
        { parameter: 2, values: [1, 2, 3, 4, 5, 6, 7] },
        { parameter: 5, values: [11, 12, 13, 14, 15, 16, 17] },
      ],
    });
  });

  it("keeps a statistic without a value as nothing", () => {
    // All events: no parent and no grandparent. No events: no median.
    const read = readStatistics([0], [0, null, null, null, null, null, null, null, null, null, null]);
    expect(read.count).toBe(0);
    expect(read.ofParent).toBeNull();
    expect(read.ofTotal).toBeNull();
    expect(read.parameters[0]?.values).toEqual([null, null, null, null, null, null, null]);
  });

  it("reads a reply that is too short as nothing rather than failing", () => {
    expect(readStatistics([3], [12]).parameters[0]?.values.every((value) => value === null)).toBe(true);
  });

  it("matches the order of the requests", () => {
    const parameters = [4, 1];
    const requests = statRequests(9, parameters);
    // Each value is the position of its request.
    const read = readStatistics(
      parameters,
      requests.map((_, index) => index),
    );
    read.parameters.forEach((row) => {
      row.values.forEach((value, column) => {
        const request = requests[value ?? -1];
        expect(request?.parameter).toBe(row.parameter);
        expect(request?.stat).toBe(PARAMETER_STATS[column]?.stat);
      });
    });
  });
});

describe("formatStat", () => {
  it("shows four significant digits", () => {
    expect(formatStat(2646.2)).toBe("2,646");
    expect(formatStat(123456.7)).toBe("123,457");
    expect(formatStat(523.44)).toBe("523.4");
    expect(formatStat(52.346)).toBe("52.35");
    expect(formatStat(5.2346)).toBe("5.235");
    expect(formatStat(0.012346)).toBe("0.01235");
    expect(formatStat(0.5)).toBe("0.5");
  });

  it("keeps the sign and steps up cleanly at each size", () => {
    expect(formatStat(-14.8)).toBe("-14.80");
    expect(formatStat(-1853.4)).toBe("-1,853");
    expect(formatStat(999.96)).toBe("1,000");
    expect(formatStat(99.996)).toBe("100.0");
    expect(formatStat(9.99996)).toBe("10.00");
  });

  it("uses powers of ten only for the very large and the very small", () => {
    expect(formatStat(2.5e9)).toBe("2.50e9");
    expect(formatStat(0.00001234)).toBe("1.23e-5");
    expect(formatStat(262144)).toBe("262,144");
  });

  it("shows zero as zero and nothing as a dash", () => {
    expect(formatStat(0)).toBe("0");
    expect(formatStat(null)).toBe("–");
    expect(formatStat(undefined)).toBe("–");
    expect(formatStat(Number.POSITIVE_INFINITY)).toBe("–");
  });
});

describe("parameters", () => {
  const rows = [
    { index: 0, name: "FSC-A" },
    { index: 1, name: "BV421-A", label: "CD3" },
    { index: 2, name: "PE-A", label: "  " },
    { index: 3, name: "FITC-A", label: "FITC-A" },
  ];

  it("lists a parameter by its marker, with the detector beside it", () => {
    expect(parameterTitle(rows[1]!)).toBe("CD3");
    expect(parameterDetail(rows[1]!)).toBe("BV421-A");
  });

  it("lists a parameter without a marker by its name alone", () => {
    expect(parameterTitle(rows[0]!)).toBe("FSC-A");
    expect(parameterDetail(rows[0]!)).toBe("");
    expect(parameterTitle(rows[2]!)).toBe("PE-A");
    expect(parameterDetail(rows[3]!)).toBe("");
  });

  it("keeps the choice by name and shows it in the sample's order", () => {
    expect(chosenParameters(rows, ["PE-A", "FSC-A", "APC-A"]).map((row) => row.index)).toEqual([0, 2]);
    expect(chosenParameters(rows, [])).toEqual([]);
  });

  it("switches one parameter and keeps the rest, also those of other samples", () => {
    expect(toggleParameter(["APC-A", "FSC-A"], "PE-A")).toEqual(["APC-A", "FSC-A", "PE-A"]);
    expect(toggleParameter(["APC-A", "FSC-A"], "FSC-A")).toEqual(["APC-A"]);
  });
});

describe("statisticsText", () => {
  const statistics = {
    count: 5610,
    ofParent: 99.52102182011708,
    ofGrandparent: null,
    ofTotal: 48.424687095381955,
    parameters: [{ parameter: 1, values: [2646.25, 3531.5, 2491, 6796, 192.4, 1750, null] }],
  };
  const rows = [
    { index: 0, name: "FSC-A" },
    { index: 1, name: "BV421-A", label: "CD3" },
  ];

  it("writes every number in full, tab-separated", () => {
    expect(statisticsText("A01.fcs", "Cells / Singlets", statistics, rows).split("\n")).toEqual([
      "Sample\tA01.fcs",
      "Population\tCells / Singlets",
      "Count\t5610",
      "Freq. of parent\t99.52102182011708",
      "Freq. of grandparent\t",
      "Freq. of total\t48.424687095381955",
      "",
      "Parameter\tMedian\tMean\tGeometric mean\tSD\tCV\tRobust SD\tRobust CV",
      "CD3 (BV421-A)\t2646.25\t3531.5\t2491\t6796\t192.4\t1750\t",
      "",
    ]);
  });

  it("stops after the population when no parameter is chosen", () => {
    const text = statisticsText("A01.fcs", "All events", { ...statistics, parameters: [] }, rows);
    expect(text.trimEnd().split("\n")).toHaveLength(6);
  });
});
