# Percent positive against a control: a gate at the control's 99th percentile (isotype, secondary only, FMO)

- Rule: crates/flowgo-gate/src/positive.rs (`control_cut`). App: crates/flowgo-app/src/positive.rs, command `gates.auto.positive`. Screen: "Add percent positive" among the settings of a table by condition, under the control (app/src/ui/tables/ConditionsForm.tsx). Assistant: gate_positive (assistant/positive.rs), then results_table. Tests: crates/flowgo-app/tests/positive.rs, app/e2e/conditions.spec.ts.
- Each sample gets a range gate without an upper end, named after the stain ("PE+"), in the population the stain is read in. The percentage is that population's percent of parent, an ordinary column.
- What a sample's control is follows the rule of tables by condition (`Conditions::control_of`, app-conditions.md). Its wells are pooled cell by cell. Those of the sample's own plate go first; another plate's are used only when its own has none, and the notes count that.
- The control's wells get the gate too and should read about 1%. A gate counts by 256 steps of the axis, so the step the cut falls in is inside: on private plates the lone controls read 1.0 to 1.2%. Pooled wells that differ from each other can read far from 1% each.
- Cells off the instrument's scale do not decide where the gate begins: the percentile is that of the control's cells on scale (`Session::events_off_scale`, off-scale-results.md). They count by what they read, which puts nearly all of them in the gate, the control's own too. A control then reads 1% plus its share of such cells. Those that read below the gate, or that another stain clipped, may be on the wrong side; samples with 1% or more of them are named in the notes (2 on eight private A8 plates, December 2026).
- "Leave out a bright tail of the control" (`leave_out_tail`, off unless asked): where the tail check below fires, the cut is the percentile of the cells up to 8 lower spreads above the median. Controls without a tail keep their cut, so nothing jumps. It is another definition of positive: the tail counts as positive in the control too, so percentages are compared with the control's own.
- The record keeps how many cells were left out (`LeftOut`), and the math has no link to the percentile then, since no statistic of FlowGo's is of such a part.
- One step of undo, the table's new columns included. Placing again moves the gates under their own ids. A gate that was moved by hand, copied, or drawn under the same name is left alone and told.
- The gates do not follow a later change of the control, its gates or the matrix. Place them again.

## The percentage goes beside the median, never instead of it
A control with a bright tail puts its 99th percentile in the tail, and then hardly any cell is positive although the medians differ by a lot. A few percent of such cells are enough. Many were off the instrument's scale: dead ones the live gate now leaves out (off-scale-cells.md), and live ones that no longer set the cut. Tails of cells on scale remain: 0 to 5 of 8 to 12 controls on six private plates, 15 of 16 on one. So:
- `ControlCheck::Tail`: the cut is more than 8 lower spreads (median less the 15.87th percentile) above the median. Without a tail, controls were at 2.6 to 7.3.
- `TailLeftOut`: the same, when the tail was left out.
- `OffScale`: 5% or more of the control's cells are off scale, so that share of background counts as positive.
- `Top`: the cut is above a third of the axis's largest value, for controls whose main group is itself bright, which the first test cannot see.
- `Few`: fewer than 5 cells above the cut (under 500 cells at the 99th percentile). With none above it (under 100) there is no gate.
- 8, a third, 5 cells, 5% and the 99th percentile are FlowGo's own. The first was set on three private plates; on two others it marked the controls whose cut lies far above those of the rest.
- The reason marks only the control's own gates (doubtful-gates.md), or one bad control would list every well of its kind. The other gates keep it in their record (`caution`).

## What must not treat these gates as populations to read results in
`Session::positive_gates` names them, copies included. results_table keeps the medians in the population above and puts the percentage after its stain, check_plate does not call them "few events", and `Session::automatic` leaves them out, so that doubtful-gates.md still measures in the live gate. New code that looks for the innermost population needs the same.

## Checked
Eight private A8 plates: every control's cut equals the percentile numpy gives for its exported live cells on scale. Each gate holds what lies above the cut plus the rest of its axis step, up to 6 points where the cut falls in a dense group. 0.4 to 1.5 s a plate once its events are cached, most of it reading the heights.

Against the largest gap between the curves of sample and control, on the four plates where percentages used to read about 0: 15 of 70 samples with a gap over 25 points still got under 5 points more than their control. In 14 the control was marked (tail or few cells); the last was a shift of the whole group. With the tail left out 6 are left.

Before off-scale cells were left out, on three private A8 plates, unmixed in one step: the same percentages as gates placed one by one at `compute_stats`'s percentile, within 0.05 points, but for one sample whose control has two wells (the older way took only the first).

## Not built
Taking the control's own percentage off a sample's. Marks (≥, ~) on percentages in tables. A gate from the stained cells themselves, Overton or SED subtraction, a control in FlowJo's sense of a superimposed histogram, one gate for all kinds of cells. How FlowJo users' own positive gates compare is not measured.
