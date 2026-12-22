# App logos and icons (PR 37)

- Through December, by the local clock, the welcome screen shows app/src/assets/holiday-logo.png instead of the mark (app/src/ui/season.ts, isHolidaySeason).
- The Windows installer step in ci.yml adds `--config src-tauri/tauri.holiday.conf.json` when the UTC month is 12, pointing the bundle icons at app/src-tauri/icons/holiday/. Both revert on 1 January with no code change. An installed December build keeps its holiday shortcut icon until a newer build is installed.
