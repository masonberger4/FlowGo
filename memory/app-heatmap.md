# Plate heat maps (PR 29)

- Command plate.heatmap in crates/flowgo-app/src/plate.rs (samples, path of population names, stat, parameter by short name; reply: one cell per sample with well, row, column, value, problem, plus low and high). Interface: app/src/state/heatmap.ts, app/src/ui/heatmap/. Detail: app/README.md, "Plate heat maps".
- Choices: the well comes from $WELLID or else the start of the file name; samples are chosen as all, a plate or a group; linear colour scale from smallest to largest value; the first sample is shown when two name one well; 96 wells growing to 384.
- The public fixture fortessa_fcs3.0_float_be.fcs carries the keyword WELL ID = A01, so every copy of it reports well A01 unless a test rewrites it.
- Not built: a chosen or logarithmic colour scale, storing a heat map in the workspace, picture export, FlowJo heat map settings from .wsp.
