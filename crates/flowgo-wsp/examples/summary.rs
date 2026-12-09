//! Prints what a FlowJo workspace holds, in counts only: no names, paths or
//! keyword values.
//!
//! ```text
//! cargo run --release -p flowgo-wsp --example summary -- experiment.wsp
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::fs::File;
use std::io::{self, Read, Write};
use std::time::Instant;

use flowgo_wsp::{Binder, GateShape, PopulationKind, rewrite};

/// Compares what is written to it with a file, without holding either.
struct Same {
    original: File,
    identical: bool,
    scratch: Vec<u8>,
}

impl Write for Same {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.scratch.resize(bytes.len(), 0);
        self.identical &= self.original.read_exact(&mut self.scratch).is_ok() && self.scratch == bytes;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("usage: summary <workspace.wsp>")?;
    let started = Instant::now();
    let workspace = flowgo_wsp::read_file(&path)?;
    let read_seconds = started.elapsed().as_secs_f64();

    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut transforms: BTreeMap<String, usize> = BTreeMap::new();
    let (mut with_count, mut statistics, mut with_value, mut keywords) = (0, 0, 0, 0);
    for sample in &workspace.samples {
        keywords += sample.keyword_count;
        for transform in &sample.transforms {
            *transforms
                .entry(transform.transform.kind().to_owned())
                .or_default() += 1;
        }
        for node in &sample.populations {
            let kind = match &node.kind {
                PopulationKind::Gate(gate) => match &gate.shape {
                    GateShape::Polygon { .. } => "polygon".to_owned(),
                    GateShape::Rectangle { dimensions } if dimensions.len() == 1 => "range".to_owned(),
                    GateShape::Rectangle { .. } => "rectangle".to_owned(),
                    GateShape::Ellipse { .. } => "ellipse".to_owned(),
                    GateShape::Other { element } => element.clone(),
                },
                PopulationKind::Not(_) => "not".to_owned(),
                PopulationKind::And(_) => "and".to_owned(),
                PopulationKind::Or(_) => "or".to_owned(),
                PopulationKind::Other(_) => "other".to_owned(),
            };
            *kinds.entry(kind).or_default() += 1;
            with_count += usize::from(node.count.is_some());
            statistics += node.statistics.len();
            with_value += node.statistics.iter().filter(|s| s.value.is_some()).count();
        }
    }

    let started = Instant::now();
    let mut binder = Binder::new();
    let (mut bound, mut left_out, mut bound_statistics) = (0, 0, 0);
    for sample in &workspace.samples {
        let binding = binder.bind(sample, &workspace.parameter_names(sample));
        bound += binding.tree.len();
        left_out += sample.populations.len() - binding.tree.len();
        bound_statistics += binding.statistics.len();
    }
    let bind_seconds = started.elapsed().as_secs_f64();

    // Written back with nothing edited, the file must come out identical.
    let mut source = File::open(&path)?;
    let mut same = Same {
        original: File::open(&path)?,
        identical: true,
        scratch: Vec::new(),
    };
    rewrite(&mut source, workspace.source_len, &[], &mut same)?;
    let identical = same.identical && same.original.read(&mut [0])? == 0;

    println!(
        "FlowJo version      {}",
        workspace.flowjo_version().unwrap_or("not stated")
    );
    println!(
        "file                {} bytes, read in {read_seconds:.2} s",
        workspace.source_len
    );
    println!("samples             {}", workspace.samples.len());
    println!("groups              {}", workspace.groups.len());
    println!("cytometers          {}", workspace.cytometers.len());
    println!("matrices            {}", workspace.matrices.len());
    println!(
        "samples with matrix {}",
        workspace.samples.iter().filter(|s| s.matrix.is_some()).count()
    );
    println!("keywords passed by  {keywords}");
    println!("populations         {kinds:?}");
    println!("  with a count      {with_count}");
    println!("statistics          {statistics}, {with_value} with a value");
    println!("axis scales         {transforms:?}");
    println!("tables              {}", workspace.tables().len());
    println!("layouts             {}", workspace.layouts().len());
    println!(
        "sections            {}",
        workspace
            .sections
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    println!(
        "notes               {} (+{} dropped)",
        workspace.notes.len(),
        workspace.notes_dropped
    );
    println!(
        "bound for engine    {bound} populations, {bound_statistics} statistics, {left_out} left out, {bind_seconds:.2} s"
    );
    println!(
        "rewrite unchanged   {}",
        if identical { "identical" } else { "DIFFERENT" }
    );
    Ok(())
}
