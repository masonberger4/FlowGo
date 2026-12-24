# qFACS tab (flowgo-qfacs, PR 69)

- flowgo-qfacs is the bead calibration engine: read_setup (setup workbook, calamine), write_blank_setup (the empty setup workbook) and write_results (results workbook, rust_xlsxwriter; Wells and Beads are live formulas carrying FlowGo's values).
- crates/flowgo-app/src/qfacs.rs: qfacs.get, set, import, template, run, export. Setup, plate samples and bead sources are stored under kind "qfacs.setup" (key "1"); each change is one undo step. Runs measure through stats.compute's path.
- Well from $WELLID, else the well the file name starts with. A gate by name, or by path "A/B" when the name is not unique. Default bead gates Low, Med Low, Med High, High. A plate with no samples chosen uses samples whose plate keyword matches, or every non-bead sample when there is one plate.
- Interface: app/src/ui/qfacs/, state/qfacs.ts. Browser test on a made-up plate. LibreOffice recalculation of the exported workbook matches FlowGo's values on all formulas.
- The blank setup workbook (qfacs.template, the screen's "Blank workbook…") needs no workspace. template.rs writes its headers from the reader's field tables in workbook.rs, so a new column goes in that table and gets a hint in template.rs. Rows 1 to 3 (title, purpose, one hint per column) are never read. It holds only the columns FlowGo reads, and was not compared with the Python qFACS template (unverified whether that one has more, such as a date); columns FlowGo does not know are ignored on import. Filled in with openpyxl and read back without issues (2026-12-23); not yet filled in with Excel itself.
- The math uses `blank_wells`, `isotype_wells`, `net_points` and `fit_points` of analysis.rs, which the analysis itself uses to pick wells; change the choice of wells there and nowhere else.

## Through the assistant (assistant/qfacs.rs, skill flowgo-qfacs)
- Tools: qfacs_blank_workbook, import_qfacs_setup, check_qfacs, choose_qfacs_samples, run_qfacs, qfacs_results (pages of fits or wells), show_qfacs_math, export_qfacs. They use the screen's own setup and calculation.
- An assistant's run is kept apart from the screen's (`Session::assistant_qfacs`), so a number on the screen still opens to its own math after an agent has run with other gates.
- check_qfacs calculates nothing. It finds samples with the same functions as a run (`qfacs_bead_sample`, `qfacs_plate_samples`), and says what stands in the way with the names there are, because a run only leaves such wells empty. `to_fix` stops a run or leaves a whole plate empty; `to_know` does not.
- Replies round to four significant figures; the workbook and the math have them all. export_qfacs measures again and says whether its numbers are those of the last run.
- The values of the setup (lot, F/P, layout) can't be changed by a tool, on purpose: the person corrects the workbook and it is imported again.
- gate_bead_peaks places the bead gates (qfacs-bead-gates.md). check_qfacs repeats why one of them was marked, until it is changed.

## The math behind its numbers (`math.qfacs`, math_qfacs.rs; pattern: show-math.md)
- The math is that of the last `qfacs.run`, kept in the session until the workspace closes, so it matches the screen after a gate has changed. It then says that the workspace has moved on. An export measures again and does not replace that run.
- From antigens per cell the way leads to Bmax, Kd, each point's well, the bead line and the gMFI (`math.stat`).
- Kd is found by a search, so its page shows the sum of squares at Kds near it instead of a formula. Bmax and NS have one, at the fitted Kd.
- The standard errors behind the 95% intervals are given, not worked out.
- ND says which of its four rules held (`NdReason`).
