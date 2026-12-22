//! Finds, downloads and checks a newer FlowGo installer.
//!
//! CI publishes a GitHub release for every change merged to main: the
//! installer, and `latest.json`, which names the version and the installer's
//! size and SHA-256 (see `memory/app-updates.md`). [`Updater::check`] reads
//! that file and [`Updater::download`] fetches the installer it describes. An
//! installer whose size or digest differs is deleted, never handed back.

mod version;

use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use version::Version;

/// Where FlowGo's versions are published.
pub const RELEASES: &str = "https://github.com/masonberger4/flowgo/releases";

/// The arguments that make the installer replace the installed FlowGo with
/// only a progress window, keep its shortcuts and start it again. CI runs the
/// installer with the same ones.
pub const INSTALLER_ARGS: [&str; 3] = ["/P", "/R", "/UPDATE"];

/// `latest.json` is a few hundred bytes. Anything far larger is not it.
const MANIFEST_LIMIT: u64 = 64 << 10;
/// The largest installer accepted, well above FlowGo's own.
const INSTALLER_LIMIT: u64 = 1 << 30;

/// Why a check or a download did not work.
#[derive(Debug)]
pub enum UpdateError {
    /// The release page could not be reached.
    Offline(String),
    /// No version has been published.
    NothingPublished,
    /// What was published does not make sense.
    BadManifest(String),
    /// The downloaded installer is not the published one.
    Damaged,
    /// The installer could not be written.
    Disk(io::Error),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateError::Offline(why) => {
                write!(f, "FlowGo's download page could not be reached ({why}).")
            }
            UpdateError::NothingPublished => f.write_str("No version of FlowGo is published yet."),
            UpdateError::BadManifest(why) => {
                write!(f, "The published version could not be read ({why}).")
            }
            UpdateError::Damaged => f.write_str(
                "The download did not match the published installer, so it was deleted. Try again.",
            ),
            UpdateError::Disk(why) => write!(f, "The installer could not be saved ({why})."),
        }
    }
}

impl Error for UpdateError {}

impl From<ureq::Error> for UpdateError {
    fn from(error: ureq::Error) -> UpdateError {
        match error {
            ureq::Error::StatusCode(404) => UpdateError::NothingPublished,
            other => UpdateError::Offline(other.to_string()),
        }
    }
}

/// A published version, as `latest.json` describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    /// The version, such as `0.1.220`.
    pub version: Version,
    /// The installer's size in bytes.
    pub size: u64,
    /// The installer's SHA-256, in lower-case hex.
    pub sha256: String,
}

impl Update {
    /// The installer's file name, as Tauri names it.
    pub fn file_name(&self) -> String {
        format!("FlowGo_{}_x64-setup.exe", self.version)
    }

    fn check(self) -> Result<Update, UpdateError> {
        if self.size == 0 || self.size > INSTALLER_LIMIT {
            return Err(UpdateError::BadManifest(format!("size {}", self.size)));
        }
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if self.sha256.len() != 64 || !self.sha256.bytes().all(hex) {
            return Err(UpdateError::BadManifest("its digest is malformed".into()));
        }
        Ok(self)
    }
}

/// Looks for versions newer than the one that is running.
#[derive(Debug)]
pub struct Updater {
    releases: String,
    current: Version,
    dir: PathBuf,
    agent: ureq::Agent,
}

impl Updater {
    /// An updater for the running version, which keeps installers in `dir`.
    /// `releases` is [`RELEASES`] everywhere but in tests.
    pub fn new(releases: impl Into<String>, current: Version, dir: impl Into<PathBuf>) -> Updater {
        let releases = releases.into();
        let config = ureq::Agent::config_builder()
            // A redirect must not lead to an unprotected address either.
            .https_only(releases.starts_with("https:"))
            .user_agent("FlowGo")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(20)));
        #[cfg(feature = "tls")]
        let config = config.tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        );
        Updater {
            releases,
            current,
            dir: dir.into(),
            agent: config.build().into(),
        }
    }

    /// The published version when it is newer than the running one. When it
    /// is not, installers left from earlier updates are deleted.
    pub fn check(&self) -> Result<Option<Update>, UpdateError> {
        let url = format!("{}/latest/download/latest.json", self.releases);
        let mut response = self
            .agent
            .get(&url)
            .config()
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .call()?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MANIFEST_LIMIT)
            .read_to_vec()?;
        let update = serde_json::from_slice::<Update>(&bytes)
            .map_err(|e| UpdateError::BadManifest(e.to_string()))?
            .check()?;
        if update.version > self.current {
            return Ok(Some(update));
        }
        // Not worth an error: they are looked for again at the next check.
        let _ = fs::remove_dir_all(&self.dir);
        Ok(None)
    }

    /// Downloads an update's installer and returns where it is, once its size
    /// and digest are the published ones. `progress` is called with the bytes
    /// received so far. An installer that is already here is not fetched again.
    pub fn download(&self, update: &Update, mut progress: impl FnMut(u64)) -> Result<PathBuf, UpdateError> {
        let path = self.dir.join(update.file_name());
        if matches_file(update, &path) {
            progress(update.size);
            return Ok(path);
        }
        let url = format!(
            "{}/download/v{}/{}",
            self.releases,
            update.version,
            update.file_name()
        );
        let response = self
            .agent
            .get(&url)
            .config()
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .build()
            .call()?;
        // One byte more than promised is enough to see that it is wrong.
        let mut body = response.into_body().into_reader().take(update.size + 1);

        fs::create_dir_all(&self.dir).map_err(UpdateError::Disk)?;
        let part = path.with_extension("part");
        let received = receive(&mut body, &part, &mut progress);
        let result = match received {
            Ok((size, digest)) if size == update.size && digest == update.sha256 => {
                fs::rename(&part, &path).map_err(UpdateError::Disk)
            }
            Ok(_) => Err(UpdateError::Damaged),
            Err(error) => Err(error),
        };
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result.map(|()| path)
    }
}

/// Writes what `body` holds to a file and returns its size and digest.
fn receive(
    body: &mut impl Read,
    path: &Path,
    progress: &mut impl FnMut(u64),
) -> Result<(u64, String), UpdateError> {
    let mut file = File::create(path).map_err(UpdateError::Disk)?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; 64 << 10];
    loop {
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(UpdateError::Offline(error.to_string())),
        };
        file.write_all(&buffer[..read]).map_err(UpdateError::Disk)?;
        hash.update(&buffer[..read]);
        size += read as u64;
        progress(size);
    }
    file.sync_all().map_err(UpdateError::Disk)?;
    Ok((size, format!("{:x}", hash.finalize())))
}

/// Whether the file is there and is the update's installer.
fn matches_file(update: &Update, path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    matches!(io::copy(&mut file, &mut hash), Ok(size) if size == update.size)
        && format!("{:x}", hash.finalize()) == update.sha256
}
