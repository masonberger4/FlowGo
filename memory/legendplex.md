# LEGENDplex bead immunoassay analysis (flowgo-legendplex; PR 72 to 75)

- Engine: identify_beads (Beads A and B from the two densest log FSC/SSC peaks, 3.5 robust-sd gates; bead ids by k-means on the log classification channel, dimmest = lowest id); bead_stat (median reporter, count); fit_curve (4PL or 5PL, Levenberg-Marquardt on log10 MFI; Auto = 5PL if the F-test gives p < 0.05); analyze (C1..C7 = top / 4^(7-level); C0 blank sets LOD = mean + 2 sd read off the curve; sample concentration x dilution; replicate mean and CV; flags); write_results (Summary, Wells, Standards, Curves, Issues, Method).
- Sources: BioLegend's software manual 02-0022-02 (median PE MFI; 5PL default with 4PL compared by F-test; C0 not plotted, used for LOD; replicate CV > 30% and bead count < 100 flagged) and a panel kit manual (C7 top, 1:4 serial to C1, C0 = buffer; about 300 beads per analyte).
- kits.rs holds 11 BioLegend panels with analyte names and bead ids from each kit manual, not checked against a physical kit; tops load as 10,000 pg/mL because the real value varies by lot.
- Choices: bead id order; LOD rule; fitting on log10 MFI; recovery range 70 to 130%; loq_sd = 10 (LOQ = blank mean + 10 sd off the curve; the manual gives no rule).

## In the app
- crates/flowgo-app/src/legendplex.rs: legendplex.get, set, run, export, kits, files, events. Setup under kind "legendplex.setup": source (auto or gates), channels (defaults FSC-A, SSC-A, APC-A, PE-A), parent population, a gate per analyte, sample ids. A well is matched by $WELLID or the file-name well, by position, so A1 and A01 match.
- Exclusions per well or analyte, a curve model per analyte, replicate layouts (AABBCC, ABCABC), "Order standards by reporter MFI", and a gating review section (edited gates by well, Stamp to every well; automatic bead source only). Interface: app/src/ui/legendplex/, state/legendplex.ts.
- Tested only on made-up plates; concentrations within 10% of the known curve from both bead sources.

## The math behind the numbers (`math.legendplex`, crates/flowgo-app/src/math_legendplex.rs)
- Opens from the concentrations, the curve's caption (4PL or 5PL, R², F-test p, LOD, LOQ), the points on a curve and the Every well table. The pattern is in show-math.md.
- It is the math of the last run (`Session::last_legendplex`), and says so when the workspace has changed since. An export does not replace that run.
- The curve is found by search, so its math is the points, what is left over, and what is left over with each number 1% lower or higher.
- The analysis refits the analyte for its math; the fit has no random part, so it gives the same curve.
- A median finds the well's beads again. If they are no longer those of the run (another parent gate, for example), the window says so and leaves out the middle values. With "My gates" it is the gate's own `math.stat`.
- A sample with no mean shows "< LOD × dilution" only when a well is below the LOD, "> curve" when one is above the curve, and otherwise a dash, as the workbook does.
- Not on a number of the screen: the CV of a standard's MFI (workbook only) and the bead gates' centers and spreads.
