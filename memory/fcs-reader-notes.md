# FCS reader (crates/flowgo-fcs)

- API: `FcsFile::open`, `keyword()` with lazy values, `parameters()`, `events()` in blocks of about 1 MiB, `read_column`; `scale::flowjo_rescale("YETI")` = 10000. Reads FCS 2.0 to 3.2, no dependencies (PR 1).
- ZE5 timer parameter T0 can hold values at or above 2^31 while $PnR is 2147483647. FlowIO 1.4.0 and fcsparser 0.2.8 mask integers to the next power of two, as the FCS standard says, which wraps those values. What FlowJo does with T0 is unverified.
- FlowGo's rule: mask stored integers only when $PnR is an exact power of two, so ZE5 timer words are not wrapped. The reader has an option for each rule. Unverified against FlowJo.
- FlowIO 1.4.0 does not know $PnDATATYPE (FCS 3.2): it reads the A8's uint32 parameters as float32. The bits are preserved, so they can be reinterpreted.
- On the private A8 and ZE5 test files every keyword and event value is identical to FlowIO 1.4.0 (SHA-256 per column), with zero warnings.
