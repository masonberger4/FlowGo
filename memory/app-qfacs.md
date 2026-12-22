# qFACS tab (flowgo-qfacs, PR 69)

- flowgo-qfacs is the bead calibration engine: read_setup (setup workbook, calamine) and write_results (results workbook, rust_xlsxwriter; Wells and Beads are live formulas carrying FlowGo's values).
- crates/flowgo-app/src/qfacs.rs: qfacs.get, set, import, run, export. Setup, plate samples and bead sources are stored under kind "qfacs.setup" (key "1"); each change is one undo step. Runs measure through stats.compute's path.
- Well from $WELLID, else the well the file name starts with. A gate by name, or by path "A/B" when the name is not unique. Default bead gates Low, Med Low, Med High, High. A plate with no samples chosen uses samples whose plate keyword matches, or every non-bead sample when there is one plate.
- Interface: app/src/ui/qfacs/, state/qfacs.ts. Browser test on a made-up plate. LibreOffice recalculation of the exported workbook matches FlowGo's values on all formulas.
