# FlowJo's ZE5 value scaling

- FlowJo divides YETI (ZE5) values by 10000 (axis max 214748), automatically only when $CYT is YETI. FlowGo scales the same way. An NYU core guide gives the same numbers: https://med.nyu.edu/research/scientific-cores-shared-resources/sites/default/files/cytometry/manually-adjusting-scaling-ze5-data-flowjo.pdf
- FlowJo 10.10.1 saves per-cytometer value scaling in each .wsp as a Cytometer element with linearRescale and logRescale attributes. ZE5: cyt="YETI", linearRescale="10000", logRescale="10000", linMax="214748", linFromKW="0". A8: cyt="FACSDiscover A8", linearRescale="1", logRescale="1", linMax="262144", linFromKW="1".
- The division is a single-precision multiply (flowjo-gate-rule.md).
