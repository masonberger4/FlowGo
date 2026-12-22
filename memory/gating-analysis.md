# Gating through the event cache (crates/flowgo-analysis; PR 8)

- `GatingTree::update` (in place) and `updated` (copying): only populations whose rule, parent, axis scales, parameter values or upstream members changed are computed again, with the same kernel as evaluate. Also `EventSource::fingerprint`, `Evaluation::is_current` and `Update { recomputed, kept, blocks_read }`.
- Byte encoding: to_bytes and from_bytes on Gate, Rule, Population and Scale (flowgo-gate `src/codec.rs`; version byte 1, a tag byte, settings as f64 bits). Scale tags: linear 1, biex 2, log 3, arcsinh 4, Logicle 5, Hyperlog 6. The match has no catch-all arm. A linear axis's gain is not stored.
- CacheSource is an EventSource over cache columns: a sample's FCS parameters at their file positions, then its matrix outputs, with FlowJo's single-precision rescale; it holds no window between reads. Evaluations are per sample, charged to the MemoryBudget and updated incrementally.
- Private check through the cache: `FLOWGO_GATE_CASES=/tmp/cases.json cargo test --release -p flowgo-analysis --test private_workspaces -- --nocapture`. Counts equal those from memory, under a 64 MiB budget.

## Lessons
- A pool entry is charged for life with the bytes asked at load. `Pool::get_or_load_sized` gives the transient part back after the load, so an evaluation is charged for its masks and not its scratch.
- In flowgo-comp a matrix row is the signature of an output, so editing how much B1 spills into B2 changes the compensated B2 column only; compensated B1 keeps its cache key.
- Evaluations of one sample from Columns and from CacheSource are not == even when counts and masks agree, because each holds its source's fingerprints. Compare counts and masks across source types.
