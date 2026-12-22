//! Checks and downloads against a small web server that stands in for the
//! release page.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use flowgo_update::{UpdateError, Updater, Version};
use sha2::{Digest, Sha256};

const MANIFEST: &str = "/latest/download/latest.json";
const INSTALLER: &str = "/download/v0.1.12/FlowGo_0.1.12_x64-setup.exe";

/// A release page. `/moved` addresses in the pages are redirects.
struct Site {
    address: String,
    pages: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    requests: Arc<AtomicUsize>,
}

impl Site {
    fn new() -> Site {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let pages: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let requests = Arc::new(AtomicUsize::new(0));
        let (served, counted) = (Arc::clone(&pages), Arc::clone(&requests));
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                counted.fetch_add(1, Ordering::SeqCst);
                let path = first.split(' ').nth(1).unwrap().to_owned();
                let page = served.lock().unwrap().get(&path).cloned();
                let head = match (&page, path.starts_with("/files/")) {
                    // As GitHub does, every known page sends on to its files.
                    (Some(_), false) => format!("302 Found\r\nLocation: /files{path}"),
                    _ => match served.lock().unwrap().get(path.trim_start_matches("/files")) {
                        Some(_) => "200 OK".to_owned(),
                        None => "404 Not Found".to_owned(),
                    },
                };
                let body = if head.starts_with("200") {
                    let pages = served.lock().unwrap();
                    pages[path.trim_start_matches("/files")].clone()
                } else {
                    Vec::new()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        Site {
            address,
            pages,
            requests,
        }
    }

    fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.pages.lock().unwrap().insert(path.into(), body.into());
    }

    /// Publishes 0.1.12 with this installer.
    fn publish(&self, installer: &[u8]) {
        self.put(INSTALLER, installer);
        self.put(
            MANIFEST,
            format!(
                r#"{{"version":"0.1.12","size":{},"sha256":"{:x}"}}"#,
                installer.len(),
                Sha256::digest(installer)
            ),
        );
    }

    fn updater(&self, current: &str, dir: &Path) -> Updater {
        Updater::new(&self.address, current.parse().unwrap(), dir.join("updates"))
    }
}

fn installer() -> Vec<u8> {
    (0..300_000_u32).flat_map(u32::to_le_bytes).collect()
}

#[test]
fn versions_compare_as_numbers() {
    let version = |text: &str| text.parse::<Version>();
    assert!(version("0.1.10").unwrap() > version("0.1.9").unwrap());
    assert!(version("0.2.0").unwrap() > version("0.1.999").unwrap());
    assert_eq!(version("0.1.10").unwrap().to_string(), "0.1.10");
    for bad in [
        "", "1.2", "1.2.3.4", "1.2.x", "1.2.+3", "1..3", "../../a", "v1.2.3",
    ] {
        assert!(version(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_newer_version_is_found_and_downloaded() {
    let (site, dir) = (Site::new(), tempfile::tempdir().unwrap());
    site.publish(&installer());
    let updater = site.updater("0.1.9", dir.path());

    let update = updater.check().unwrap().expect("0.1.12 is newer");
    assert_eq!(update.version.to_string(), "0.1.12");

    let mut seen = Vec::new();
    let path = updater.download(&update, |bytes| seen.push(bytes)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), installer());
    assert!(path.ends_with("FlowGo_0.1.12_x64-setup.exe"));
    assert!(seen.is_sorted());
    assert_eq!(seen.last(), Some(&update.size));

    // It is not fetched twice.
    let before = site.requests.load(Ordering::SeqCst);
    assert_eq!(updater.download(&update, |_| {}).unwrap(), path);
    assert_eq!(site.requests.load(Ordering::SeqCst), before);

    // Once the update is installed its installer is deleted.
    assert_eq!(site.updater("0.1.12", dir.path()).check().unwrap(), None);
    assert!(!path.exists());
}

#[test]
fn an_older_version_is_not_offered() {
    let (site, dir) = (Site::new(), tempfile::tempdir().unwrap());
    site.publish(&installer());
    assert_eq!(site.updater("0.1.13", dir.path()).check().unwrap(), None);
}

#[test]
fn an_installer_that_differs_is_deleted() {
    let (site, dir) = (Site::new(), tempfile::tempdir().unwrap());
    site.publish(&installer());
    let updater = site.updater("0.1.9", dir.path());
    let update = updater.check().unwrap().unwrap();

    let mut changed = installer();
    changed[1000] ^= 1;
    let short = installer()[..5000].to_vec();
    let long = [installer(), vec![0; 9]].concat();
    for wrong in [changed, short, long] {
        site.put(INSTALLER, wrong);
        let error = updater.download(&update, |_| {}).unwrap_err();
        assert!(matches!(error, UpdateError::Damaged), "{error}");
        let left = std::fs::read_dir(dir.path().join("updates")).unwrap();
        assert_eq!(left.count(), 0);
    }
}

#[test]
fn what_cannot_be_read_is_said() {
    let (site, dir) = (Site::new(), tempfile::tempdir().unwrap());
    let updater = site.updater("0.1.9", dir.path());
    let error = updater.check().unwrap_err();
    assert!(matches!(error, UpdateError::NothingPublished), "{error}");

    let digest = "0".repeat(64);
    for bad in [
        "<html>".to_owned(),
        format!(r#"{{"version":"../x","size":5,"sha256":"{digest}"}}"#),
        format!(r#"{{"version":"0.1.12","size":0,"sha256":"{digest}"}}"#),
        r#"{"version":"0.1.12","size":5,"sha256":"abc"}"#.to_owned(),
    ] {
        site.put(MANIFEST, bad.clone());
        let error = updater.check().unwrap_err();
        assert!(matches!(error, UpdateError::BadManifest(_)), "{bad}: {error}");
    }

    // Nothing listens on this port once the listener is dropped.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let updater = Updater::new(format!("http://{closed}"), "0.1.9".parse().unwrap(), dir.path());
    let error = updater.check().unwrap_err();
    assert!(matches!(error, UpdateError::Offline(_)), "{error}");
}
