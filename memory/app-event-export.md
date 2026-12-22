# Population export as FCS or CSV (PR 42)

- `write::FcsWriter` in flowgo-fcs writes FCS 3.1 with 32-bit floats, one event at a time. DATA offsets go in both HEADER and TEXT, HEADER ones set to 0 past 99,999,999 bytes. `write::is_structural` lists the keywords it sets itself.
- Command events.export (crates/flowgo-app/src/export.rs): sample, population, samples, format fcs or csv, parameters, downsample, concatenate, path. Other samples use the population with the same path of names. Concatenation adds a SampleID parameter. Downsampling is a seeded uniform pick, the same every time.
- FCS values are in the file's own units (multiplied back by the ZE5 rescale); CSV values are as FlowGo shows them. Source keywords are copied, minus the spillover keywords when Comp- parameters are written, plus FLOWGO SOURCE, FLOWGO POPULATION and FLOWGO EVENTS. Memory use: one 4096-event block per parameter.
- Not checked: no exported FCS file has been opened in FlowJo.
