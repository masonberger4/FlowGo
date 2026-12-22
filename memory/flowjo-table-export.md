# FlowJo's Excel table export, measured (FlowJo 10.10.1, .xls)

1. One sheet "Sheet0", Arial 10, every cell format General. Row 1: empty first cell, then one header per column, "<population path> | <statistic>", with " (<parameter>)" added for a statistic on a parameter, for example "A/B | Geometric Mean (X-A)". Then one row per sample of the table's group, in the order of the group's SampleRefs (not the workspace's sample order). Last two rows: "Mean" and "SD".
2. Frequencies are text, "83.0 %" (number, space, percent sign). Geometric means are numeric cells holding the rounded value, not the full one.
3. 0 decimals at 100 and above, 1 decimal from 10, 2 decimals below 10, trailing zeros kept. Ties round half to even, on the stored value (flowjo-geomean-rule.md explains why a value can be stored just under a tie).
4. Large values keep 3 significant digits. The threshold is somewhere between about 345,000 and 525,000; FlowGo assumes 500,000 (unverified).
5. The Mean and SD rows are computed from the displayed (rounded) cell values, SD with n - 1. A mean on a decimal tie rounds half to even.

Not pinned down: values below 0.1, negative values, a value that rounds across 10 or 100, whether large counts are also cut to 3 digits, CV, keyword and formula columns, a sample that lacks the population, and FlowJo's CSV export.

Tooling: xlrd 2.0.2 reads the legacy .xls exports, with formatting_info=True for fonts and formats.
