//! What the private checks share: finding the FCS files of a workspace and
//! loading a sample's events from one.

#![allow(
    missing_docs,
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use flowgo_comp::Unmixer;
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_wsp::{FileIdentity, Sample, Workspace};

/// Every FCS file in the folders of a `;`-separated list, with what
/// identifies it. A file is taken for an FCS file by its first bytes, not
/// by its name.
pub fn fcs_files(folders: &str) -> Vec<(PathBuf, FileIdentity)> {
    let mut found = Vec::new();
    for folder in folders.split(';').filter(|f| !f.is_empty()) {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
            .unwrap_or_else(|e| panic!("cannot list a folder of FLOWGO_WSP_FCS: {e}"))
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        for path in paths {
            let mut magic = [0u8; 3];
            let is_fcs = File::open(&path)
                .and_then(|mut f| f.read_exact(&mut magic))
                .is_ok()
                && &magic == b"FCS";
            if !is_fcs {
                continue;
            }
            let Ok(file) = FcsFile::open(&path) else { continue };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if let Ok(identity) = FileIdentity::of_fcs(&file, name.as_deref()) {
                found.push((path, identity));
            }
        }
    }
    found
}

/// Loads the parameters a sample's gates use, in the order of `ids`: FCS
/// columns in FlowJo's units, and matrix results computed from them.
pub fn load(
    workspace: &Workspace,
    sample: &Sample,
    file: &FcsFile<File>,
    ids: &[usize],
) -> Result<Vec<Vec<f64>>, String> {
    let rescale = workspace.rescale_of(sample);
    let raw_count = file.parameters().len();
    let read = |params: &[usize]| -> Result<Vec<Vec<f64>>, String> {
        let columns = file.read_columns::<f64>(params).map_err(|e| e.to_string())?;
        Ok(columns
            .into_iter()
            .map(|c| c.into_iter().map(|v| flowjo_value(v, rescale)).collect())
            .collect())
    };
    let raw_ids: Vec<usize> = ids.iter().copied().filter(|&id| id < raw_count).collect();
    let mut raw = read(&raw_ids)?.into_iter();
    let mut derived: Option<(Unmixer, Vec<Vec<f64>>)> = None;
    let names = workspace.parameter_names(sample);
    let mut out = Vec::new();
    for &id in ids {
        if id < raw_count {
            out.push(raw.next().ok_or("a column went missing")?);
            continue;
        }
        if derived.is_none() {
            let matrix = workspace
                .matrix_of(sample)
                .ok_or("a matrix result without a matrix")?;
            let raw_names: Vec<&str> = file.parameters().iter().map(|p| p.name.as_str()).collect();
            let unmixer = Unmixer::new(matrix, &raw_names).map_err(|e| e.to_string())?;
            let inputs = read(unmixer.inputs())?;
            let refs: Vec<&[f64]> = inputs.iter().map(Vec::as_slice).collect();
            let results = unmixer.apply(&refs).map_err(|e| e.to_string())?;
            derived = Some((unmixer, results));
        }
        let (unmixer, results) = derived.as_ref().ok_or("no matrix results")?;
        let at = unmixer
            .output_index(&names[id])
            .ok_or("the matrix lacks a result a gate uses")?;
        out.push(results[at].clone());
    }
    Ok(out)
}
