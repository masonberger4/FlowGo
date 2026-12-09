//! Coverage-guided fuzzing of the whole read path.
//!
//! Feeds arbitrary bytes to the reader and reads everything it offers:
//! keywords (including deferred ones), parameters, and every event in both
//! output types. Any panic, overflow, hang or runaway allocation is a bug.
//!
//! ```text
//! cargo +nightly fuzz run read_fcs -- -max_total_time=60
//! ```

#![no_main]

use flowgo_fcs::scale::ChannelScale;
use flowgo_fcs::{FcsFile, IntegerMask, ReadOptions};
use libfuzzer_sys::fuzz_target;

fn exercise(bytes: &[u8], options: &ReadOptions) {
    let mut offset = 0u64;
    // Follow $NEXTDATA, but not forever.
    for _ in 0..4 {
        let Ok(file) = FcsFile::from_source_at(bytes, offset, options) else {
            return;
        };
        for k in file.keywords().iter() {
            let _ = file.keyword_value(k);
        }
        let _ = file.keyword("$CYT");
        let _ = file.parameter_keyword(0, "V");
        let mut reader = file.events();
        let mut narrow = Vec::<f32>::new();
        let mut wide = Vec::<f64>::new();
        while let Ok(Some(block)) = reader.next_block() {
            for p in 0..file.parameters().len() {
                narrow.clear();
                wide.clear();
                let _ = block.column(p, &mut narrow);
                let _ = block.column(p, &mut wide);
            }
            let _ = block.value(block.len().saturating_sub(1), 0);
        }
        for p in file.parameters() {
            let _ = ChannelScale::standard(p).apply(1.0);
        }
        match file.next_dataset_offset() {
            Some(next) if next > offset => offset = next,
            _ => return,
        }
    }
}

fuzz_target!(|data: &[u8]| {
    exercise(data, &ReadOptions::default());
    let mut other = ReadOptions::default();
    other.inline_value_limit = 16;
    other.integer_mask = IntegerMask::Standard;
    exercise(data, &other);
});
