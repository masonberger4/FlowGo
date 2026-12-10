// The holiday look: for December the welcome screen shows the "Flow Ho Ho"
// logo, and from 1 January the regular mark comes back by itself. The Windows
// icon follows the same rule when the installer is built (see
// src-tauri/tauri.holiday.conf.json and the CI workflow).

/** True through December, by the clock of the machine FlowGo runs on. */
export function isHolidaySeason(now: Date = new Date()): boolean {
  return now.getMonth() === 11;
}
