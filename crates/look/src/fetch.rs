//! Fetching an asset's files into a folder, once: each is downloaded beside its final name,
//! checked against its pinned SHA-256 and only then renamed into place, so a file in the folder
//! is always the one the catalogue names. Two processes fetching at once each write their own
//! partial file; the rename is atomic, the last one wins with the same bytes.
//!
//! `curl` (in macOS, and in every CI image) does the transfer: no HTTP stack to carry. Mirrors,
//! when given, are tried first and hold files by their hash (`<mirror>/<sha256>`), so they need
//! no layout of their own; the source's URL is the last resort.

use crate::catalogue::File;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Where and how to fetch.
#[derive(Clone, Debug)]
pub struct Fetcher {
    /// The folder assets live in, one folder each (`<dir>/<asset id>/<file name>`).
    pub dir: PathBuf,
    /// The User-Agent: the software's name and version, as Poly Haven's terms ask.
    pub agent: String,
    /// Base URLs holding files by hash, tried before the source.
    pub mirrors: Vec<String>,
}

impl Fetcher {
    pub fn new(dir: impl Into<PathBuf>, agent: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            agent: agent.into(),
            mirrors: Vec::new(),
        }
    }

    /// Where `file` of asset `id` lives once fetched.
    pub fn path(&self, id: &str, file: &File) -> PathBuf {
        self.dir.join(id).join(file.name)
    }

    /// Whether every file is here at its pinned size (the hash was checked when it arrived).
    pub fn has(&self, id: &str, files: &[File]) -> bool {
        files
            .iter()
            .all(|f| std::fs::metadata(self.path(id, f)).is_ok_and(|m| m.len() == f.bytes))
    }

    /// The files' paths, fetching any that are missing. `progress` hears each file as it starts.
    pub fn fetch(
        &self,
        id: &str,
        files: &[File],
        mut progress: impl FnMut(&File),
    ) -> Result<Vec<PathBuf>, Error> {
        let folder = self.dir.join(id);
        std::fs::create_dir_all(&folder)
            .map_err(|e| Error(format!("can't make {}: {e}", folder.display())))?;
        let mut paths = Vec::with_capacity(files.len());
        for file in files {
            let path = self.path(id, file);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == file.bytes) {
                paths.push(path);
                continue;
            }
            progress(file);
            let part = folder.join(format!(".{}.{}.part", file.name, std::process::id()));
            let mut failures = Vec::new();
            let urls = self
                .mirrors
                .iter()
                .map(|m| format!("{}/{}", m.trim_end_matches('/'), file.sha256))
                .chain(std::iter::once(file.url.to_owned()));
            let mut done = false;
            for url in urls {
                match self.download(&url, &part).and_then(|()| check(&part, file)) {
                    Ok(()) => {
                        std::fs::rename(&part, &path)
                            .map_err(|e| Error(format!("can't keep {}: {e}", path.display())))?;
                        done = true;
                        break;
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&part);
                        failures.push(format!("{url}: {e}"));
                    }
                }
            }
            if !done {
                return Err(Error(format!(
                    "couldn't fetch {} of {id}: {}",
                    file.name,
                    failures.join("; ")
                )));
            }
            paths.push(path);
        }
        Ok(paths)
    }

    fn download(&self, url: &str, to: &Path) -> Result<(), Error> {
        let out = Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error"])
            .args([
                "--retry",
                "2",
                "--connect-timeout",
                "20",
                "--max-time",
                "900",
            ])
            .arg("--user-agent")
            .arg(&self.agent)
            .arg("--output")
            .arg(to)
            .arg(url)
            .output()
            .map_err(|e| Error(format!("can't run curl: {e}")))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Error(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            ))
        }
    }
}

/// Whether the file at `path` is `file`: its size, then its SHA-256.
pub fn check(path: &Path, file: &File) -> Result<(), Error> {
    let len = std::fs::metadata(path)
        .map_err(|e| Error(format!("{}: {e}", path.display())))?
        .len();
    if len != file.bytes {
        return Err(Error(format!("{len} bytes, not {}", file.bytes)));
    }
    let got = sha256(path)?;
    if got != file.sha256 {
        return Err(Error(format!("SHA-256 {got}, not {}", file.sha256)));
    }
    Ok(())
}

pub fn sha256(path: &Path) -> Result<String, Error> {
    let mut f = std::fs::File::open(path).map_err(|e| Error(format!("{}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| Error(format!("{}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("look-fetch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_is_kept_only_when_its_hash_matches() {
        let dir = scratch("hash");
        let source = dir.join("source.bin");
        std::fs::write(&source, b"the sky").unwrap();
        let sha = sha256(&source).unwrap();
        let url: &'static str = Box::leak(format!("file://{}", source.display()).into_boxed_str());
        let sha: &'static str = Box::leak(sha.into_boxed_str());
        let good = File {
            name: "sky.bin",
            url,
            bytes: 7,
            sha256: sha,
        };
        let fetcher = Fetcher::new(dir.join("assets"), "look-test/0");
        let mut heard = 0;
        let paths = fetcher.fetch("a", &[good], |_| heard += 1).unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"the sky");
        assert_eq!(heard, 1);
        // Already here: nothing fetched.
        fetcher.fetch("a", &[good], |_| heard += 1).unwrap();
        assert_eq!(heard, 1);
        assert!(fetcher.has("a", &[good]));

        let bad = File {
            name: "bad.bin",
            url,
            bytes: 7,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        };
        let err = fetcher.fetch("b", &[bad], |_| {}).unwrap_err();
        assert!(err.0.contains("SHA-256"), "{err}");
        assert!(!fetcher.path("b", &bad).exists());
        // No partial file left behind.
        let left: Vec<_> = std::fs::read_dir(dir.join("assets/b")).unwrap().collect();
        assert!(left.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
