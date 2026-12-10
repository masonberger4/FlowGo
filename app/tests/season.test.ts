import { describe, expect, it } from "vitest";
import { isHolidaySeason } from "../src/ui/season";

describe("the holiday look", () => {
  it("is on for the whole of December", () => {
    expect(isHolidaySeason(new Date(2026, 11, 1, 0, 0, 0))).toBe(true);
    expect(isHolidaySeason(new Date(2026, 11, 31, 23, 59, 59))).toBe(true);
  });

  it("is off from 1 January and before December", () => {
    expect(isHolidaySeason(new Date(2027, 0, 1, 0, 0, 0))).toBe(false);
    expect(isHolidaySeason(new Date(2026, 10, 30, 23, 59, 59))).toBe(false);
    expect(isHolidaySeason(new Date(2027, 5, 15))).toBe(false);
  });
});
