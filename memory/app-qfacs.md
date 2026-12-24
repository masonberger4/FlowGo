# qFACS tab (flowgo-qfacs, PR 69)

- flowgo-qfacs is the bead calibration engine: read_setup (setup workbook, calamine), write_blank_setup (the empty setup workbook) and write_results (results workbook, rust_xlsxwriter; Wells and Beads are live formulas carrying FlowGo's values).
- crates/flowgo-app/src/qfacs.rs: qfacs.get, set, import, template, run, export. Setup, plate samples and bead sources are stored under kind "qfacs.setup" (key "1"); each change is one undo step. Runs measure through stats.compute's path.
- Well from $WELLID, else the well the file name starts with. A gate by name, or by path "A/B" when the name is not unique. Default bead gates Low, Med Low, Med High, High. A plate with no samples chosen uses samples whose plate keyword matches, or every non-bead sample when there is one plate.
- Interface: app/src/ui/qfacs/, state/qfacs.ts. Browser test on a made-up plate. LibreOffice recalculation of the exported workbook matches FlowGo's values on all formulas.
- The blank setup workbook (qfacs.template, the screen's "Blank workbook…") needs no workspace. template.rs writes its headers from the reader's field tables in workbook.rs, so a new column goes in that table and gets a hint in template.rs. Rows 1 to 3 (title, purpose, one hint per column) are never read. It holds only the columns FlowGo reads, and was not compared with the Python qFACS template (unverified whether that one has more, such as a date); columns FlowGo does not know are ignored on import. Filled in with openpyxl and read back without issues (2026-12-23); not yet filled in with Excel itself.
- The math uses `blank_wells`, `isotype_wells`, `net_points` and `fit_points` of analysis.rs, which the analysis itself uses to pick wells; change the choice of wells there and nowhere else.

## The math behind its numbers (`math.qfacs`, math_qfacs.rs; pattern: show-math.md)
- The math is that of the last `qfacs.run`, kept in the session until the workspace closes, so it matches the screen after a gate has changed. It then says that the workspace has moved on. An export measures again and does not replace that run.
- From antigens per cell the way leads to Bmax, Kd, each point's well, the bead line and the gMFI (`math.stat`).
- Kd is found by a search, so its page shows the sum of squares at Kds near it instead of a formula. Bmax and NS have one, at the fitted Kd.
- The standard errors behind the 95% intervals are given, not worked out.
- ND says which of its four rules held (`NdReason`).
