# Samples worth a look: marked automatic gates, in the order of what they change

Engine: crates/flowgo-app/src/doubtful.rs, command `gates.doubtful`. Screen: "N worth a look" above the sample list (app/src/state/doubtful.ts, ui/SampleList.tsx). Assistant: `open_first` and the order in check_plate and auto_gate_samples. Why a gate is marked: auto-gating.md, live-gate.md.

- On private plates most wells have a mark, so the marks alone are no list to work through. The order is by effect: each stain's median with the gates as they are, against the median with the marked gate left out and the others kept. The stain that moves most counts.
- The median is taken in the last automatic gate below the marked one, where results are read, not in the marked gate itself. A cells gate that keeps too little debris out changes nothing there when the gates below it take the debris out. Gates a person drew below are not looked at, nor is a percentage: a gate whose only effect is on the share of a hand-drawn population comes low.
- The distance is along the stain's axis, in percent of its length. A ratio would explode for medians near zero, and a difference would only see bright stains. It depends on the axis: a wider linear part makes changes near zero smaller.
- Left out as stains: the marked gate's own parameters, viability dyes (`viability` in auto.rs), autofluorescence, derived parameters. Without a matrix the labelled detectors are taken. With no stain there is no effect, and the samples keep their own order.
- Medians of under 100 events come after the others, however far they move (`FEW_EVENTS`). FlowGo's own limit.
- **It is the most a gate can matter, not how wrong it is.** Leaving out a good live gate moves a median too, when dead cells carry another amount of stain.
- The effect is never stored: it is worked out again after every edit while the list is open. A 96-well plate takes 0.2 s in a release build on a 4-core cloud container; the marks alone take milliseconds.
- A live gate is marked too when 20% or more of the cells it keeps are off the instrument's scale (off-scale-results.md). That reason comes after any other of the same gate.
- A live gate on an unmixed dye is also marked when it decides a stain's median by a hair: 1% of that stain more or less in the dye moves the median by over half (unsteady-medians.md).
- "Why the gate is here" of a marked gate gives both medians. A moved gate and a copied one are not listed.
- `Store.openGate` shows a gate of another sample: it waits for that sample's gating tree and then its parameters.

## Checked
- Two private A8 plates, unmixed in one step: of the marked live gates with enough events, one in twenty moves a stain by more than 5% of its axis on one plate, and under half on the other. For every marked live gate the two medians equal those `stats.compute` gives for it and its parent.
- Leaving out the cells gate gives the same median as the two gates below it placed by hand on all events (tests/doubtful.rs).

## Not built
- Saying of a gate that it was looked at and is right. It stays in the list until it is moved.
- Populations with too few events, and samples far from their plate (app-panels.md), are not in this list.
