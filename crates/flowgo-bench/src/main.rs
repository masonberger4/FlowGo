//! Command line for the FlowGo benchmark harness. Run with `--help`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use flowgo_bench::scan::{self, Error, Params, ScanOptions};
use flowgo_bench::synth::{self, Storage};
use flowgo_cache::{Access, CacheConfig};

const HELP: &str = "\
FlowGo benchmark harness

  flowgo-bench scan  --cache DIR (--dir DIR | --manifest CSV)... [options]
  flowgo-bench synth --out DIR --files N --events N --params N [--uint32]

scan reads every chosen parameter of every event three ways: straight from
the FCS files, through an empty cache (which builds the columns), and
through the cache again. It prints the time of each pass, the most memory
the budget granted and the most memory the process held.

  --dir DIR         every .fcs file under DIR (may be given more than once)
  --manifest CSV    a CSV with a header row and a `path` column
  --cache DIR       the cache folder: empty, or a FlowGo cache.
                    It is emptied first unless --keep is given
  --budget SIZE     memory budget, such as 2G or 512M (default 2G)
  --cap SIZE        most disk space the cache may use (default 64G)
  --params WHAT     all, a number (the first N), or names separated by
                    commas (default all)
  --threads N       worker threads (default 1)
  --window EVENTS   events per window (default 1048576)
  --read            read every window into memory instead of mapping
  --map-min SIZE    smallest window that is mapped instead of read
                    (default 1M)
  --no-sync         do not flush each pack to the drive
  --no-direct       skip the pass over the FCS files without the cache
  --keep            keep what the cache already holds
  --repeat N        passes through the cache after the first (default 1)
  --json FILE       also write the results as JSON

synth writes FCS 3.1 files of pseudo-random 32-bit floats (or 32-bit
integers with --uint32), so scan can run at any size without lab data.
";

/// Parses a size such as `2G`, `512M`, `64K` or a plain number of bytes.
fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let (digits, shift) = match text.chars().last()?.to_ascii_uppercase() {
        'K' => (&text[..text.len() - 1], 10),
        'M' => (&text[..text.len() - 1], 20),
        'G' => (&text[..text.len() - 1], 30),
        'T' => (&text[..text.len() - 1], 40),
        _ => (text, 0),
    };
    let value: f64 = digits.trim().parse().ok()?;
    (value.is_finite() && value >= 0.0).then(|| (value * (1u64 << shift) as f64) as u64)
}

/// Splits one CSV line, honoring double quotes.
fn split_csv(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    fields
}

fn manifest_paths(csv: &Path) -> Result<Vec<PathBuf>, Error> {
    let text = std::fs::read_to_string(csv).map_err(|e| format!("{}: {e}", csv.display()))?;
    let mut lines = text.lines();
    let header = split_csv(lines.next().unwrap_or(""));
    let column = header
        .iter()
        .position(|name| name.trim() == "path")
        .ok_or_else(|| format!("{}: no `path` column", csv.display()))?;
    Ok(lines
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| split_csv(line).into_iter().nth(column))
        .map(PathBuf::from)
        .collect())
}

fn fcs_files_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            fcs_files_under(&path, out)?;
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fcs")) {
            out.push(path);
        }
    }
    Ok(())
}

/// The arguments after the subcommand, taken one flag at a time.
struct Args(std::vec::IntoIter<String>);

impl Args {
    fn value(&mut self, flag: &str) -> Result<String, Error> {
        self.0
            .next()
            .ok_or_else(|| format!("{flag} needs a value").into())
    }

    fn number<T: std::str::FromStr>(&mut self, flag: &str) -> Result<T, Error> {
        let text = self.value(flag)?;
        text.parse()
            .map_err(|_| format!("{flag}: {text} is not a number").into())
    }

    fn size(&mut self, flag: &str) -> Result<u64, Error> {
        let text = self.value(flag)?;
        parse_size(&text).ok_or_else(|| format!("{flag}: {text} is not a size").into())
    }
}

fn run_scan(mut args: Args) -> Result<bool, Error> {
    let mut files = Vec::new();
    let mut cache_dir = None;
    let mut json = None;
    let mut options = ScanOptions {
        files: Vec::new(),
        cache_dir: PathBuf::new(),
        budget_bytes: 2 << 30,
        cache: CacheConfig::default(),
        params: Params::All,
        threads: 1,
        direct: true,
        keep: false,
        repeat: 1,
    };
    while let Some(flag) = args.0.next() {
        match flag.as_str() {
            "--dir" => fcs_files_under(Path::new(&args.value(&flag)?), &mut files)?,
            "--manifest" => files.extend(manifest_paths(Path::new(&args.value(&flag)?))?),
            "--cache" => cache_dir = Some(PathBuf::from(args.value(&flag)?)),
            "--budget" => options.budget_bytes = args.size(&flag)?,
            "--cap" => options.cache.max_disk_bytes = args.size(&flag)?,
            "--threads" => options.threads = args.number(&flag)?,
            "--window" => options.cache.window_events = args.number(&flag)?,
            "--repeat" => options.repeat = args.number(&flag)?,
            "--read" => options.cache.access = Access::Read,
            "--map-min" => options.cache.map_min_bytes = args.size(&flag)?,
            "--no-sync" => options.cache.durable = false,
            "--no-direct" => options.direct = false,
            "--keep" => options.keep = true,
            "--json" => json = Some(PathBuf::from(args.value(&flag)?)),
            "--params" => {
                let what = args.value(&flag)?;
                options.params = if what == "all" {
                    Params::All
                } else if let Ok(n) = what.parse() {
                    Params::First(n)
                } else {
                    Params::Named(what.split(',').map(|name| name.trim().to_string()).collect())
                };
            }
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    options.cache_dir = cache_dir.ok_or("scan needs --cache DIR")?;
    if files.is_empty() {
        return Err("no FCS files: give --dir DIR or --manifest CSV".into());
    }
    files.sort();
    files.dedup();
    options.files = files;

    let report = scan::scan(&options)?;
    print!("{report}");
    if let Some(path) = json {
        std::fs::write(&path, report.to_json()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(report.checksums_match())
}

fn run_synth(mut args: Args) -> Result<bool, Error> {
    let (mut out, mut files, mut events, mut params) = (None, 0u64, 0u64, 0usize);
    let mut storage = Storage::Float32;
    while let Some(flag) = args.0.next() {
        match flag.as_str() {
            "--out" => out = Some(PathBuf::from(args.value(&flag)?)),
            "--files" => files = args.number(&flag)?,
            "--events" => events = args.number(&flag)?,
            "--params" => params = args.number(&flag)?,
            "--uint32" => storage = Storage::UInt32,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let out = out.ok_or("synth needs --out DIR")?;
    if files == 0 || params == 0 {
        return Err("synth needs --files N and --params N above zero".into());
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let started = Instant::now();
    for n in 0..files {
        let path = out.join(format!("synthetic_{:04}.fcs", n + 1));
        synth::write_fcs(&path, events, params, storage, n + 1)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    println!(
        "wrote {files} files of {} events and {params} parameters, {}, in {:.1} s",
        scan::count(events),
        scan::bytes(files * events * 4 * params as u64),
        started.elapsed().as_secs_f64()
    );
    Ok(true)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("scan") => run_scan(Args(args.collect::<Vec<_>>().into_iter())),
        Some("synth") => run_synth(Args(args.collect::<Vec<_>>().into_iter())),
        Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("flowgo-bench: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("2G"), Some(2 << 30));
        assert_eq!(parse_size("512m"), Some(512 << 20));
        assert_eq!(parse_size("1.5K"), Some(1536));
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("G"), None);
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("-1M"), None);
    }

    #[test]
    fn csv_lines_split_on_commas_outside_quotes() {
        assert_eq!(split_csv(r#"a,"b,c",d"#), ["a", "b,c", "d"]);
        assert_eq!(split_csv(r#""say ""hi""",x"#), [r#"say "hi""#, "x"]);
    }
}
