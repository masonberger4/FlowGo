# FlowJo's geometric mean and stored statistic text, measured

Measured on FlowJo 10.10.1 workspaces; reproduces every stored value digit for digit.

## The value
- On a biex-scaled parameter the geometric mean is the mean of the events' integer 4096 channels mapped back through the table, not exp(mean(ln x)). It is single precision: mean channel = float32(sum of integer channels) / float32(event count), divided in single precision; that mean goes through the double-precision 4097-value table by linear interpolation in double; the result is rounded to float32. Double division, a float32 table and a float32 running sum all fail.

## How a .wsp stores a statistic
- Below 100,000: the float32 value to 9 decimals, ties to even, trailing zeros dropped.
- From 100,000 up: 16 significant digits from a single-precision digit loop: m = value / 1e5 in float32, then repeatedly d = int(m), m = (m - d) * 10 in float32, the 16th digit rounded up when the remainder is 5 or more. A value just at .5 can therefore be stored slightly below it, which shows in the table export's rounding.
- Never round a stored text to float32: some stored texts are not nearest their own float32. Compare texts.

## Not settled
Values of 1,000,000 and more (FlowGo divides by the value's own power of ten), negative values, a tie in the 16th digit, sums or counts above 2^24, whether other statistics are stored the same way, linear or log parameters.

Code: crates/flowgo-gate/src/stats.rs, `flowgo_gate::flowjo_stored_value` (PR 12); Python: biex_geometric_mean, flowjo_stored, flowjo_stored_text in tools/reference/gating/flowjo_gate.py.
