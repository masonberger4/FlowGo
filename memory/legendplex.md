# LEGENDplex bead immunoassay analysis (flowgo-legendplex; PR 72 to 75)

- Engine: identify_beads (Beads A and B from the two densest log FSC/SSC peaks, 3.5 robust-sd gates; bead ids by k-means on the log classification channel, dimmest = lowest id); bead_stat (median reporter, count); fit_curve (4PL or 5PL, Levenberg-Marquardt on log10 MFI; Auto = 5PL if the F-test gives p < 0.05); analyze (C1..C7 = top / 4^(7-level); C0 blank sets LOD = mean + 2 sd read off the curve; sample concentration x dilution; replicate mean and CV; flags); write_results (Summary, Wells, Standards, Curves, Issues, Method).
- Sources: BioLegend's software manual 02-0022-02 (median PE MFI; 5PL default with 4PL compared by F-test; C0 not plotted, used for LOD; replicate CV > 30% and bead count < 100 flagged) and a panel kit manual (C7 top, 1:4 serial to C1, C0 = buffer; about 300 beads per analyte).
- kits.rs holds 11 BioLegend panels with analyte names and bead ids from each kit manual, not checked against a physical kit; tops load as 10,000 pg/mL because the real value varies by lot.
- Choices: bead id order; LOD rule; fitting on log10 MFI; recovery range 70 to 130%; loq_sd = 10 (LOQ = blank mean + 10 sd off the curve; the manual gives no rule).

## In the app
- crates/flowgo-app/src/legendplex.rs: legendplex.get, set, run, export, kits, files, events. Setup under kind "legendplex.setup": source (auto or gates), channels (defaults FSC-A, SSC-A, APC-A, PE-A), parent population, a gate per analyte, sample ids. A well is matched by $WELLID or the file-name well, by position, so A1 and A01 match.
- Exclusions per well or analyte, a curve model per analyte, replicate layouts (AABBCC, ABCABC), "Order standards by reporter MFI", and a gating review section (edited gates by well, Stamp to every well; automatic bead source only). Interface: app/src/ui/legendplex/, state/legendplex.ts.
- Tested only on made-up plates; concentrations within 10% of the known curve from both bead sources.
