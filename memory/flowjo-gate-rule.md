# FlowJo's polygon gate rule, measured

Measured on private A8 and ZE5 workspaces from FlowJo 10.10.1, where it reproduces every stored polygon gate count. "Reproduced on this data", not settled: a larger set once overturned a rule that had matched every gate before it.

- FlowJo evaluates polygon gates on an integer grid of gateResolution (256) per axis, not on exact geometry. Linear axis: bin = floor((x - minRange)/(maxRange - minRange)*256 + 0.5). Biex axis: FlowJo's 4096-channel biexponential table (4097 values, built from pos, neg, width, maxRange; transforms:length="256" is not the table size), integer channel = floor of the table lookup, bin = channel div 16. Gate vertices go through the same functions. An event is in the gate when its integer point is inside the integer polygon or on its boundary.
- Refinement 1: an event exactly on an edge of the integer polygon is in only if FlowJo's double-precision on-edge test holds: B.y + (px - B.x)/(A.x - B.x)*(A.y - B.y) == py for consecutive stored vertices A and B (vertical edge: px == A.x). It fails by one rounding step at a few lattice points.
- Refinement 2: FlowJo scales ZE5 values in single precision, float32(raw) * float32(0.0001).
- Refinement 3: the biex channel index is capped at 4095, so saturated events can be inside a gate.
- The biex root must be fully converged. An open-source port that casts to integer in its convergence tests stops early and leaves counts off by 1 or 2. A 256-entry table is also wrong.
- Reference code: tools/reference/gating/flowjo_gate.py. Geometric mean: flowjo-geomean-rule.md.

Not settled, no such case in the data: edge clamping of off-axis events, biex on y, non-polygon gates, log axes, gateResolution other than 256, self-intersecting polygons, eventsInside="0", biex with neg above 0, other FlowJo versions; for the on-edge test, which endpoint anchors it (the second vertex, max-x and max-y all fit; the first vertex, min-x and min-y do not), failing points on left or upper edges, vertical edges, the lower channel end.
