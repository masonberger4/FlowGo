# Event cache and memory budget (flowgo-cache, flowgo-bench; PR 2)

- flowgo-cache: EventCache, MemoryBudget, Pool, SourceId, PackBuilder. flowgo-bench: `scan` and `synth` commands.
- Design: per data set, pack files (.fgp) of contiguous little-endian columns in a folder named by the content id, f32 when exact and f64 otherwise, written to a temp name, flushed, renamed. Windows of 1,048,576 events; windows of 1 MiB or more are memory-mapped, smaller ones are read.
- Benchmark: `cargo run --release -p flowgo-bench -- scan --dir FCS_FOLDER --cache EMPTY_FOLDER --budget 2G`. Synthetic data: `synth --out DIR --files 100 --events 1000000 --params 30`.
- Measured (4-core cloud Linux container; measure again before reuse): the synthetic 100 x 1M x 30 set (11.18 GiB) scans with process peak memory inside a 2 GiB budget. Builds run at 70 to 85 million values per second per thread. Opening an A8 file costs about 1 ms because of its large TEXT segment, which dominates a scan of two parameters of small files. Not measured on Windows.

## Lessons
- Memory-mapping many small windows does not scale across threads; reading them does. Map only windows of 1 MiB or more.
- A thread that holds part of the budget while waiting for more can deadlock with others doing the same. Reserve everything one operation needs in a single request.
- To make process peak memory match the budget on Linux: charge a mapped window for every page it touches, charge bookkeeping per window, and take large transient buffers from anonymous mappings, because glibc keeps freed heap memory.
- The time of a pass over FCS files depends on the system file cache (3 s warm, 20 s cold for the same pass).

## Defaults and open points
- Defaults: cache size cap 64 GiB, wait for memory 10 s, each pack flushed to disk before use.
- The source id covers file size, keywords, decoding and the first and last 64 KiB of events, not the events in between.
- Not built: one call that brings several windows into memory together; decoding all columns of a block in one pass; per-file metadata kept by the engine.
- Unverified: on NTFS a streamed build of a large pack may write the file twice because of zero-filling.
