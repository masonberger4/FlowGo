# FlowJo statistics and gate types, from documentation

- FlowJo's statistics page (https://docs.flowjo.com/flowjo/workspaces-and-samples/ws-statistics/ws-statdefinitions/) says "Almost all statistics are calculated on the binned values, then translated back to scale values"; Robust CV = 100 * 1/2 * (value at the 84.13 percentile - value at the 15.87 percentile) / median; the geometric mean is "calculated as the geometric mean of the graph space".
- cytolib and CytoML (github.com/RGLab, gate.hpp and winFlowJoWorkspace.hpp): FlowJo stores an ellipse gate's foci, edge points and distance in 256 x 256 display coordinates, not data units; a RectangleGate dimension may lack min or max (open ended, as in quadrants), and one dimension makes a range gate; NotNode, AndNode and OrNode are boolean populations; eventsInside="0" inverts a gate.

## FlowGo's choices, unverified against FlowJo
- Rectangle and range gates include the upper end's bin, so a rectangle counts like the same polygon.
- Quadrants put the split's own bin on the high side, so every event is in exactly one quadrant.
- Ellipse membership is the distance sum to the two foci on integer bins.
- Events beyond an axis pile into the first and last bin. NaN events are in no gate.
- Every statistic other than count, frequencies and the biex geometric mean uses exact event values with textbook definitions: SD with n - 1, percentiles by linear interpolation, geometric mean off a biex scale = exp(mean ln x) over positive events, mode = middle of the fullest of 256 bins.
