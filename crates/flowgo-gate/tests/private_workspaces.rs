//! Checks the engine against the numbers FlowJo itself stored in real
//! workspaces that are not in the repository.
//!
//! A FlowJo workspace records an event count on every population and a
//! value on every statistic. `tools/reference/gating/wsp_cases.py` copies
//! those, with the gates and axis scales, into a case file. This test gates
//! each sample's FCS file with the engine and compares.
//!
//! Lab data is private and never committed. With `FLOWGO_GATE_CASES` unset,
//! the test passes without doing anything.
//!
//! ```text
//! python3 -I tools/reference/gating/wsp_cases.py /tmp/cases.json --wsp "Plate 1.wsp" --manifest manifest.csv
//! FLOWGO_GATE_CASES=/tmp/cases.json cargo test --release -p flowgo-gate --test private_workspaces -- --nocapture
//! ```
//!
//! The test fails if any count differs from FlowJo's, if a geometric mean
//! is not the number FlowJo wrote, digit for digit, or if any other
//! statistic differs by more than one part in a million.
//! Gates and statistics the engine has no rule for are listed, not failed.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod cases;

use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::{Columns, EventSource};

#[test]
fn counts_and_statistics_match_flowjo() {
    cases::run(&mut |sample| {
        let columns = sample
            .file
            .read_columns::<f64>(sample.used)
            .map_err(|e| e.to_string())?;
        let columns = columns
            .into_iter()
            .map(|c| c.into_iter().map(|v| flowjo_value(v, sample.rescale)).collect())
            .collect();
        let mut source = Columns::new(columns).map_err(|e| e.to_string())?;
        let evaluation = sample
            .tree
            .evaluate(sample.scales, &mut source)
            .map_err(|e| e.to_string())?;
        Ok((evaluation, Box::new(source) as Box<dyn EventSource>))
    });
}
