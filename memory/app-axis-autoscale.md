# Axis title picker and auto scale (PR 35)

- An axis title on the plot is a button that opens app/src/plot/AxisPicker.tsx, a list of parameters, searchable from 9 entries on. Under a histogram the y title offers Count and % of peak.
- Command scales.fit {sample, parameter, type: linear|log|biex, population?} returns a ScaleSpec and stores nothing (crates/flowgo-app/src/fit.rs). It lets 0.1% of events fall beyond each end. Linear uses round ends, starting from 0 when the events begin near it. Log covers whole decades from a power of ten, at most 8. Biex has neg 0, pos 2 or more, and a width basis from -3.17 to -100, chosen on FlowJo's own table so the linear part takes about a quarter of the axis. These rules are FlowGo's own.
- In the scale editor, picking a kind fits and applies it (one undo step), and "Auto scale" refits.
- Fitted scales save to a .wsp as linear, log and biex elements and read back equal. Not checked in FlowJo itself.
