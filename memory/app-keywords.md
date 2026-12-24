# Keyword editing (PR 57, 61)

- crates/flowgo-app/src/keywords.rs; commands keywords.list, keywords.set (samples, name, value), keywords.revert. Edits live in SampleRecord.edited, so a set on many samples is one undo step; the FCS file is never written. Matched to file keywords case-insensitively.
- Locked: $PAR, $TOT, $Pn..., data offsets, byte order, mode, datatype, and spillover/$COMP keywords.
- Group rules, groups by keyword and the sample list's well, plate and date read the edits (`SampleRecord::value`, known_keywords).
- Save for FlowJo writes edits: `Sample::keyword_edits` in flowgo-wsp; save() replaces same-named keywords in place, appends new ones, and replaces only that sample's Keywords element.
- Not built: keywords edited in FlowJo shown as edits on open. FlowJo rewrites $PnF on every sample and adds FJ_FCS_VERSION and FILENAME, and Keyword elements carry no edited flag, so a plain diff marks false edits.
- Plate maps set many keywords at once: [app-plate-map](app-plate-map.md). `SampleRecord::labels` is the set keywords without the instrument's own ($..., and those of KEPT_KEYWORDS); samples.list hands them out as `labels`.
