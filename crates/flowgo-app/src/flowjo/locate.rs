//! Finding the FCS files of a FlowJo workspace.
//!
//! A workspace records where each file was on the computer that saved it.
//! That is tried first. Then the folder the workspace is in is searched,
//! and any folder the person adds. Which file belongs to which sample is
//! decided by `flowgo_wsp::relink`, from what FlowJo copied out of each
//! file, never by the file's name alone.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use flowgo_fcs::FcsFile;
use flowgo_wsp::{FileIdentity, Workspace};

use crate::error::file_name;
use crate::sample::expand;

/// How far below the workspace's own folder FCS files are looked for.
/// Folders the person names are searched to the depth `samples.add` uses.
const NEAR_DEPTH: usize = 3;

/// The most folder entries looked at below the workspace's own folder, so
/// that a workspace saved on the desktop does not start a search of the
/// whole disk.
const NEAR_ENTRIES: usize = 50_000;

/// The threads that open files to identify them.
const THREADS: usize = 8;

/// The path a FlowJo `uri` names: `file:/C:/Users/me/My%20plate/A01.fcs`
/// on Windows, `file:/Users/me/A01.fcs` on a Mac. Anything else is taken
/// as a path, relative to the workspace's folder when it is not absolute.
pub(crate) fn uri_path(uri: &str, beside: &Path) -> Option<PathBuf> {
    let text = percent_decode(uri.trim());
    if text.is_empty() {
        return None;
    }
    let Some(rest) = text.strip_prefix("file:") else {
        let path = PathBuf::from(&text);
        return Some(if path.is_absolute() {
            path
        } else {
            beside.join(path)
        });
    };
    let rest = rest.trim_start_matches('/');
    let mut letters = rest.chars();
    let drive = matches!(
        (letters.next(), letters.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    );
    Some(if drive {
        PathBuf::from(rest)
    } else {
        PathBuf::from(format!("/{rest}"))
    })
}

/// The `uri` FlowJo writes for a file.
pub(crate) fn path_uri(path: &str) -> String {
    let slashed = path.replace('\\', "/");
    let mut uri = String::from("file:");
    if !slashed.starts_with('/') {
        uri.push('/');
    }
    for byte in slashed.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                uri.push(char::from(byte));
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| char::from(*b).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_fcs(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("fcs"))
}

/// The FCS files in `dir` and a few levels below it.
fn near(dir: &Path, depth: usize, budget: &mut usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => folders.push(path),
            Ok(kind) if kind.is_file() && is_fcs(&path) => files.push(path),
            _ => {}
        }
    }
    if depth > 0 {
        folders.sort();
        for folder in folders {
            near(&folder, depth - 1, budget, files);
        }
    }
}

/// The files that might belong to the workspace's samples, each once, and
/// the folders that were searched, for the person to read.
pub(crate) fn candidates(
    workspace: &Workspace,
    wsp: &Path,
    folders: &[PathBuf],
) -> (Vec<PathBuf>, Vec<String>) {
    let beside = wsp.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut add = |path: PathBuf, files: &mut Vec<PathBuf>| {
        if seen.insert(path.clone()) {
            files.push(path);
        }
    };

    for sample in &workspace.samples {
        if let Some(path) = uri_path(&sample.uri, &beside).filter(|path| path.is_file()) {
            add(path, &mut files);
        }
    }

    let mut searched = vec![beside.display().to_string()];
    let mut found = Vec::new();
    let mut budget = NEAR_ENTRIES;
    near(&beside, NEAR_DEPTH, &mut budget, &mut found);
    found.sort();
    for path in found {
        add(path, &mut files);
    }

    let (more, _) = expand(folders);
    for folder in folders {
        searched.push(folder.display().to_string());
    }
    for path in more {
        add(path, &mut files);
    }
    (files, searched)
}

fn identify(path: &Path) -> Option<FileIdentity> {
    let file = FcsFile::open(path).ok()?;
    FileIdentity::of_fcs(&file, Some(&file_name(path))).ok()
}

/// What identifies each file, in the order of `files`. A file that cannot
/// be read gets an identity nothing matches.
pub(crate) fn identities(files: &[PathBuf]) -> Vec<FileIdentity> {
    let unreadable = || FileIdentity {
        events: Some(u64::MAX),
        ..FileIdentity::default()
    };
    each_file(
        files,
        |path| identify(path).unwrap_or_else(unreadable),
        unreadable,
    )
}

/// Runs `work` on every file, on a few threads, and returns the results in
/// the order of `files`. A fault while working on one file gives `lost()`
/// for that file and does not stop the others.
pub(crate) fn each_file<T: Send>(
    files: &[PathBuf],
    work: impl Fn(&Path) -> T + Sync,
    lost: impl Fn() -> T + Sync,
) -> Vec<T> {
    let guarded = |path: &Path| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(path))).unwrap_or_else(|_| lost())
    };
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(THREADS)
        .min(files.len().max(1));
    if threads <= 1 {
        return files.iter().map(|path| guarded(path)).collect();
    }
    let chunk = files.len().div_ceil(threads);
    thread::scope(|scope| {
        let guarded = &guarded;
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().map(|path| guarded(path)).collect::<Vec<_>>()))
            .collect();
        let mut all = Vec::with_capacity(files.len());
        for (worker, part) in workers.into_iter().zip(files.chunks(chunk)) {
            match worker.join() {
                Ok(found) => all.extend(found),
                Err(_) => all.extend(part.iter().map(|_| lost())),
            }
        }
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowjo_uris_become_paths() {
        let beside = Path::new("/data/run");
        assert_eq!(
            uri_path("file:/C:/Users/me/Plate%201/A01%20Well.fcs", beside),
            Some(PathBuf::from("C:/Users/me/Plate 1/A01 Well.fcs"))
        );
        assert_eq!(
            uri_path("file:///Users/me/A01.fcs", beside),
            Some(PathBuf::from("/Users/me/A01.fcs"))
        );
        assert_eq!(
            uri_path("A01.fcs", beside),
            Some(PathBuf::from("/data/run/A01.fcs"))
        );
        assert_eq!(uri_path("  ", beside), None);
    }

    #[test]
    fn paths_become_flowjo_uris_and_back() {
        assert_eq!(
            path_uri("C:\\Users\\me\\Plate 1\\A01 Well.fcs"),
            "file:/C:/Users/me/Plate%201/A01%20Well.fcs"
        );
        assert_eq!(path_uri("/Users/me/é.fcs"), "file:/Users/me/%C3%A9.fcs");
        let back = uri_path(&path_uri("/Users/me/é 100%.fcs"), Path::new("/"));
        assert_eq!(back, Some(PathBuf::from("/Users/me/é 100%.fcs")));
    }
}
