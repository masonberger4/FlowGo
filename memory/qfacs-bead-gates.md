# Automatic gates on the four Quantibrite bead peaks (qFACS): Low, Med Low, Med High, High

Engine: crates/flowgo-gate/src/peaks.rs (`auto_bead_gates`). App: crates/flowgo-app/src/auto_beads.rs, command `gates.auto.beads`; "Gate the four peaks" on the qFACS screen; the assistant's tool gate_bead_peaks. The records are in auto-gate-record.md.

## The rule
- First a gate named Beads on forward against side scatter area, by the Cells rule (auto-gating.md). A population named Beads that is there already is used as it is. Without scatter areas the peaks are looked for in all events, and the reply says so.
- Then a range gate on each peak of the PE parameter, on the plot's own axis. The histogram has 1,024 steps; the ends of the gates are on the 256-step grid, and neighbours share no event.
- An inner end is where the density is lowest between two peaks. An outer end is as far from its peak as the inner one is.
- Inner ends in the valley, not a number of standard deviations: on one private tube valley ends gave the results of hand-drawn gates within 0.2%, and ends at 3 to 5 standard deviations read 1 to 3% lower, because they cut the tails.

## When it is not sure
- Nothing is placed, and the reason names the peaks found, when there are more or fewer than four peaks (each with at least 3% of the events), when the smallest has under a quarter of the events of the largest, when there are under 100 events, or when 3% are beyond the ends of the axis.
- Placed but marked: a peak under half of the largest, peaks that run into each other (the density between them over a tenth of the lower peak's), a peak under 100 events, small extra peaks left out, and 1% of the top peak at one same highest value (the detector's limit).
- With a setup, the four gMFIs are held against the lot's PE per bead by the run's own test (R² and recovery). That is told in the reply and is not in the gates' records.
- The limits are FlowGo's own choices, not BD's.

## Behaviour to know
- The setup's bead run then uses the sample and the gate names, in the same undo step.
- A sample that has a population of one of the four names is refused. Remove the gates to have them placed again.
- Without a sample it takes the setup's, else the only one with "bead" in its name, else the only one without a well.

## Checked
- One private A8 tube with hand-drawn gates: gMFIs within 0.5%, antigens per cell within 0.2% on all 24 fits. The first 200 to 3,000 events of the same tube give the same four peaks. 240 wells of cells were all refused.
- Only one real bead tube has been seen, from one cytometer. Others are made-up data.
