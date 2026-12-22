# How FlowJo 10.10.1 writes the text of a .wsp file, measured

1. One tag per line; the indent is 1 space plus 2 per level; line ends are LF, with CRLF only after the XML declaration; the file ends with a line break after </Workspace>.
2. Attributes are separated by two spaces, with one space before > or />. An empty element without attributes is <Name/>.
3. Only &amp; &lt; &gt; and &quot; are used as entities; a tab inside an attribute is written raw.
4. Gate coordinates and scale numbers are the shortest decimal that reads back as the same number, with at most 10 decimals and never an exponent.
5. Every gating:id is unique within a file; a nested gate carries gating:parent_id right after gating:id.
6. A Group element leaves out SampleRefs and ManuallyIncludedSamples when they are empty. Inside GroupNode the order is Graph, Subpopulations, Group. A group's Graph names no axes.
7. Population and SampleNode hold a Graph element (plot settings) that FlowGo's model does not keep: save copies it, and write_new writes FlowJo's defaults.
