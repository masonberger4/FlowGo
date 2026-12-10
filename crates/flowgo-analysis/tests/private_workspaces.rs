//! Checks gating through the event cache against the numbers FlowJo itself
//! stored in real workspaces that are not in the repository.
//!
//! This is the private check of `flowgo-gate` (see its
//! `tests/private_workspaces.rs` for the case file), with every event read
//! from the event cache under a 64 MiB budget instead of from memory. On
//! top of FlowJo's counts and statistics it checks, for every sample, that
//! an evaluation grown one population at a time equals the one computed in
//! a single pass.
//!
//! Lab data is private and never committed. With `FLOWGO_GATE_CASES` unset,
//! the test passes without doing anything.
//!
//! ```text
//! FLOWGO_GATE_CASES=/tmp/cases.json cargo test --release -p flowgo-analysis --test private_workspaces -- --nocapture
//! ```

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../flowgo-gate/tests/cases/mod.rs"]
mod cases;

use std::time::Duration;

use flowgo_analysis::{CacheSource, Evaluations};
use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
use flowgo_gate::{Evaluation, EventSource, GatingTree};

#[test]
fn counts_and_statistics_match_flowjo_through_the_cache() {
    if std::env::var_os("FLOWGO_GATE_CASES").is_none() {
        cases::run(&mut |_| Err("no case file".into()));
        return;
    }
    let dir = std::env::temp_dir().join(format!("flowgo-analysis-private-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let budget = MemoryBudget::new(64 << 20);
    let cache = EventCache::open(&dir, CacheConfig::default(), &budget).expect("open a cache");
    let evaluations = Evaluations::new(&budget, Duration::from_secs(10));

    cases::run(&mut |sample| {
        let text = |e: &dyn std::fmt::Display| e.to_string();
        let id = SourceId::of(sample.file).map_err(|e| text(&e))?;
        let mut source = CacheSource::new(id, sample.file.event_count());
        if !sample.used.is_empty() {
            let columns = cache
                .columns(sample.file, id, sample.used)
                .map_err(|e| text(&e))?;
            for (parameter, column) in columns.into_iter().enumerate() {
                source
                    .set(parameter, column, sample.rescale)
                    .map_err(|e| text(&e))?;
            }
        }
        let (held, _) = evaluations
            .evaluate(sample.name, sample.tree, sample.scales, &mut source)
            .map_err(|e| text(&e))?;

        // The same tree, one population at a time.
        let mut grown = GatingTree::new();
        let mut step_by_step = Evaluation::empty();
        for population in sample.tree.populations() {
            grown.insert(population.clone()).map_err(|e| text(&e))?;
            let update = grown
                .update(sample.scales, &mut source, &mut step_by_step)
                .map_err(|e| text(&e))?;
            if update.recomputed != [population.id] {
                return Err(format!("adding one population computed {:?}", update.recomputed));
            }
        }
        if step_by_step != **held {
            return Err("an evaluation grown step by step differs from one pass".into());
        }
        evaluations.forget(sample.name);
        Ok((step_by_step, Box::new(source) as Box<dyn EventSource>))
    });

    let stats = budget.stats();
    println!("memory budget: peak {} of {} bytes", stats.peak, stats.limit);
    assert!(stats.peak <= stats.limit);
    drop(cache);
    let _ = std::fs::remove_dir_all(&dir);
}
