//! Checks GitHub for a newer version and installs it.
//!
//! Each release holds the program and a small `latest.json` that describes it.
//! Updating downloads the program next to this one, checks it is complete and
//! unaltered, swaps the two files and restarts.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where releases live. GitHub fills this in when it builds the program.
const REPOSITORY: Option<&str> = option_env!("GITHUB_REPOSITORY");
const PROGRAM: &str = "identity-crisis.exe";
/// Far above the real size. Stops a bad download from filling the disk.
const LARGEST: u64 = 200 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Release {
    version: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Checking,
    UpToDate,
    /// The new version, and how much has arrived from 0 to 1.
    Downloading(String, f32),
    /// Installed. The program at this path should be started, and this one closed.
    Ready(PathBuf),
    Failed(String),
}

/// An update check running in the background.
pub struct Update {
    progress: Arc<Mutex<Progress>>,
}

impl Update {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let progress = Arc::new(Mutex::new(Progress::Checking));
        let shared = progress.clone();
        std::thread::spawn(move || {
            let report = |new: Progress| {
                *shared.lock().unwrap() = new;
                wake();
            };
            let result = std::env::current_exe().map_err(|e| e.to_string()).and_then(|program| {
                let repository = REPOSITORY.ok_or("This copy wasn't built by GitHub, so it can't update itself.")?;
                run(&format!("https://github.com/{repository}/releases"), VERSION, &program, &report)
            });
            report(result.unwrap_or_else(Progress::Failed));
        });
        Self { progress }
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }
}

/// Removes what the last update left behind. The old program can't be deleted
/// until it has closed, so this waits for the next start.
pub fn clean_up() {
    if let Ok(program) = std::env::current_exe() {
        std::thread::spawn(move || {
            for _ in 0..10 {
                if !old_name(&program).exists() || std::fs::remove_file(old_name(&program)).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
}

fn old_name(program: &Path) -> PathBuf {
    program.with_extension("old")
}

fn run(releases: &str, current: &str, program: &Path, report: &dyn Fn(Progress)) -> Result<Progress, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .https_only(releases.starts_with("https:"))
        .build()
        .into();

    let text = agent
        .get(format!("{releases}/latest/download/latest.json"))
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => "No release has been published yet.".to_string(),
            _ => "Couldn't reach GitHub. Check your internet connection and try again.".to_string(),
        })?;
    let release: Release = serde_json::from_str(&text).map_err(|_| "GitHub's reply made no sense. Try again later.")?;
    let newest = parse(&release.version).ok_or("GitHub's reply made no sense. Try again later.")?;
    if newest <= parse(current).unwrap_or_default() {
        return Ok(Progress::UpToDate);
    }

    report(Progress::Downloading(release.version.clone(), 0.0));
    let fresh = program.with_extension("new");
    let result = download(&agent, releases, &release, &fresh, report).and_then(|()| swap(program, &fresh));
    if result.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    result.map(|()| Progress::Ready(program.to_path_buf()))
}

fn download(
    agent: &ureq::Agent,
    releases: &str,
    release: &Release,
    fresh: &Path,
    report: &dyn Fn(Progress),
) -> Result<(), String> {
    const BROKEN: &str = "The download was interrupted. Try again.";
    let mut file = std::fs::File::create(fresh)
        .map_err(|_| "Can't save the update here. Move the game to a folder like Documents and try again.")?;
    let reply = agent
        .get(format!("{releases}/download/v{}/{PROGRAM}", release.version))
        .call()
        .map_err(|_| BROKEN)?;
    let size = reply.body().content_length().unwrap_or(0);
    let mut body = reply.into_body().into_with_config().limit(LARGEST).reader();
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 256 << 10];
    let mut got = 0;
    loop {
        let n = body.read(&mut chunk).map_err(|_| BROKEN)?;
        if n == 0 {
            break;
        }
        hash.update(&chunk[..n]);
        file.write_all(&chunk[..n]).map_err(|e| format!("Couldn't save the update: {e}"))?;
        got += n as u64;
        report(Progress::Downloading(release.version.clone(), got as f32 / size.max(got) as f32));
    }
    file.sync_all().map_err(|e| format!("Couldn't save the update: {e}"))?;
    let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if !hash.eq_ignore_ascii_case(&release.sha256) {
        return Err("The download didn't match what was published, so it wasn't installed. Try again.".into());
    }
    Ok(())
}

/// Windows won't overwrite a running program, but it will rename one.
fn swap(program: &Path, fresh: &Path) -> Result<(), String> {
    let old = old_name(program);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old).map_err(|e| format!("Couldn't replace the old version: {e}"))?;
    if let Err(e) = std::fs::rename(fresh, program) {
        let _ = std::fs::rename(&old, program);
        return Err(format!("Couldn't install the new version: {e}"));
    }
    Ok(())
}

/// "3.10.0" is newer than "3.9.1", so the parts are compared as numbers.
fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// A stand-in for GitHub offering one version.
    fn github(version: &str, program: &'static [u8], sha256: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let version = version.to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                while !lines.next().unwrap().unwrap().is_empty() {}
                let body = if request.contains("/latest/download/latest.json ") {
                    format!("{{\"version\":\"{version}\",\"sha256\":\"{sha256}\"}}").into_bytes()
                } else if request.contains(&format!("/download/v{version}/identity-crisis.exe ")) {
                    program.to_vec()
                } else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        format!("http://{address}")
    }

    fn hash(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|b| format!("{b:02X}")).collect()
    }

    fn installed(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("identity-crisis-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("My Game.exe");
        std::fs::write(&program, b"old").unwrap();
        program
    }

    #[test]
    fn a_newer_version_is_installed() {
        let program = installed("newer");
        let site = github("3.10.0", b"brand new", hash(b"brand new"));
        let result = run(&site, "3.9.4", &program, &|_| {});
        assert_eq!(result, Ok(Progress::Ready(program.clone())));
        assert_eq!(std::fs::read(&program).unwrap(), b"brand new");
        assert_eq!(std::fs::read(old_name(&program)).unwrap(), b"old");
    }

    #[test]
    fn the_same_or_an_older_version_is_left_alone() {
        let program = installed("same");
        let site = github("3.1.0", b"other", hash(b"other"));
        for current in ["3.1.0", "3.2.0", "4.0.0"] {
            assert_eq!(run(&site, current, &program, &|_| {}), Ok(Progress::UpToDate));
        }
        assert_eq!(std::fs::read(&program).unwrap(), b"old");
    }

    #[test]
    fn a_damaged_download_is_never_installed() {
        let program = installed("damaged");
        let site = github("9.0.0", b"damaged", hash(b"as published"));
        assert!(run(&site, "3.0.0", &program, &|_| {}).unwrap_err().contains("didn't match"));
        assert_eq!(std::fs::read(&program).unwrap(), b"old");
        assert!(!program.with_extension("new").exists());
    }

    #[test]
    fn being_offline_is_explained() {
        let program = installed("offline");
        assert!(run("http://127.0.0.1:1", "3.0.0", &program, &|_| {}).unwrap_err().contains("internet"));
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parse("3.10.0") > parse("3.9.9"));
        assert_eq!(parse("v1.2.3"), Some([1, 2, 3]));
        for bad in ["", "1.2", "1.2.3.4", "1.x.3"] {
            assert_eq!(parse(bad), None);
        }
    }
}
