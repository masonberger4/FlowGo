# FlowJo .wsp file layout, measured in FlowJo 10.10.1 files

- Children of Workspace, in order: WindowPosition, TextTraits, Columns, Matrices, Cytometers, Groups, SampleList, TableEditor, LayoutEditor, Scripts, Experiment (with PlateModel, in A8 files only), Exports, SOPS, experiment, weights.
- A Sample holds DataSet (uri is a percent-encoded file: address; sampleID), an optional transforms:spilloverMatrix, Transformations, Keywords and SampleNode. The matrix on a sample repeats the entry under Matrices with the same transforms:id.
- Group members are GroupNode/Group/SampleRefs/SampleRef in FlowJo's display order, with ManuallyIncludedSamples, BlacklistedSamples and Criteria/Criterion (connector, keyword, function, value) beside them. A GroupNode has its own Subpopulations (the group's gates) with count="-1".
- Statistic elements sit in the Subpopulations of the population they belong to: name, id (the $PnN), ancestor, value ("NaN" when not computed).
- ZE5 files write $TOT zero-padded, so compare it as a number.
- Copied keywords can list more $PnN than $PAR when a matrix adds Comp- results; the reader takes the first $PAR as the file's. Whether FlowJo itself writes that is unverified.
- Tables: a Table holds PrintLayout, PageSection (header, footer), Iteration (iterationType, iterationValue, iterationKeyword, discriminator, panelSize, groupName) and TColumn. Every TColumn has analysisPath, name, identifier, statistic, parameterName, rename, formula, iscontrolvalue, ishiddencolumn, shownumbers, valueType, discriminator and originalSample. A parameter statistic has parameterName in the form "$PnN :: $PnS" and also stain (the $PnS). Statistic names seen: fj.stat.freqofparent, Geometric Mean, Count. A Count column can also carry keyword, ancestor and percentile; how FlowJo fills those is unverified.
- Privacy: DataSet uris and the outputFile attribute of tables and layouts hold a user's folder path. Keep them out of anything shared.
- Text format: flowjo-wsp-text.md. Layouts: layout-engine.md.
