//! Times the journal on the drive it is given, so the numbers come from the
//! machine that matters.
//!
//! ```sh
//! cargo run --release -p flowgo-journal --example timing -- D:/some/empty/folder
//! ```

use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use flowgo_journal::WorkspaceFile;

const SINGLE_EDITS: usize = 300;
const BULK_OBJECTS: usize = 10_000;

fn main() -> Result<(), Box<dyn Error>> {
    let Some(folder) = std::env::args_os().nth(1).map(PathBuf::from) else {
        return Err("usage: timing <an empty folder on the drive to test>".into());
    };
    std::fs::create_dir_all(&folder)?;
    let path = folder.join("timing.flowgo");
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }

    // The default settings: every edit is flushed to the drive.
    let mut workspace = WorkspaceFile::open(&path)?;

    // What moving one gate costs.
    let gate = vec![b'g'; 300];
    let mut times = Vec::with_capacity(SINGLE_EDITS);
    for edit_number in 0..SINGLE_EDITS {
        let mut value = gate.clone();
        value.extend_from_slice(edit_number.to_string().as_bytes());
        let started = Instant::now();
        workspace.edit("gate.move", "Move gate", |edit| {
            edit.put("gate", "moved", &value)?;
            Ok(())
        })?;
        times.push(started.elapsed());
    }
    times.sort_unstable();
    println!(
        "one small edit, on disk before it returns: median {}, 95th percentile {}, slowest {}",
        ms(times[times.len() / 2]),
        ms(times[times.len() * 95 / 100]),
        ms(times[times.len() - 1]),
    );
    let started = Instant::now();
    workspace.undo()?;
    println!("undo of one small edit: {}", ms(started.elapsed()));

    // What applying gates to every sample of a large experiment costs.
    let started = Instant::now();
    workspace.edit("group.apply", "Apply gates to group", |edit| {
        for object in 0..BULK_OBJECTS {
            edit.put("gate", &format!("bulk-{object:06}"), &gate)?;
        }
        Ok(())
    })?;
    println!(
        "one command that writes {BULK_OBJECTS} objects: {}",
        ms(started.elapsed())
    );
    let started = Instant::now();
    workspace.undo()?;
    println!("undo of that command: {}", ms(started.elapsed()));
    let started = Instant::now();
    workspace.redo()?;
    println!("redo of that command: {}", ms(started.elapsed()));

    workspace.close()?;
    println!(
        "file size: {:.1} MiB",
        std::fs::metadata(&path)?.len() as f64 / (1024.0 * 1024.0)
    );

    let started = Instant::now();
    let mut workspace = WorkspaceFile::open(&path)?;
    println!("reopen: {}", ms(started.elapsed()));
    let started = Instant::now();
    let mut bytes = 0;
    workspace.for_each("gate", |_, value| bytes += value.len())?;
    println!(
        "load all {} objects ({bytes} bytes): {}",
        workspace.count("gate")?,
        ms(started.elapsed())
    );
    let started = Instant::now();
    workspace.check()?;
    println!("full check of the file: {}", ms(started.elapsed()));

    // What a version of that workspace costs, and going back to it after
    // every object has changed.
    let started = Instant::now();
    let version = workspace.save_version("Timing")?;
    println!("save a version: {}", ms(started.elapsed()));
    workspace.edit("gate.move", "Move every gate", |edit| {
        for id in edit.ids("gate")? {
            edit.put("gate", &id, b"moved")?;
        }
        Ok(())
    })?;
    let started = Instant::now();
    workspace.go_back_to(version.id)?;
    println!("go back to it: {}", ms(started.elapsed()));
    let copy = folder.join("timing copy.flowgo");
    let _ = std::fs::remove_file(&copy);
    let started = Instant::now();
    workspace.copy_to(&copy)?;
    println!("save a copy: {}", ms(started.elapsed()));
    Ok(())
}

fn ms(duration: Duration) -> String {
    format!("{:.2} ms", duration.as_secs_f64() * 1000.0)
}
