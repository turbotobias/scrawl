//! Fetching an asset's files into a folder, once: each is downloaded beside its final name,
//! checked against its pinned SHA-256 and only then renamed into place, so a file in the folder
//! is always the one the catalogue names. Two processes fetching at once each write their own
//! partial file; the rename is atomic, the last one wins with the same bytes.
//!
//! `curl` (in macOS, and in every CI image) does the transfer: no HTTP stack to carry. The
//! source's own URL is tried first, with our User-Agent: Poly Haven's API terms (2.4) ask for it
//! so they can count what an app fetches, and a mirror in front would hide that. Mirrors, when
//! given, stand behind the source for when it fails; they hold files by their hash
//! (`<mirror>/<sha256>`), so they need no layout of their own. A file its source offers only
//! inside a zip (ambientCG) is taken out of it with `unzip` (also in both), the zip fetched once
//! for all the files a call wants from it and thrown away after (one that failed isn't asked
//! again in the same call); a mirror holds the file itself.
//!
//! A surface whose source gives its occlusion and roughness apart has them packed into one
//! ARM picture beside them, so every renderer reads every surface the same way:
//! [`Fetcher::surface`] (feature `pack`).

use crate::catalogue::{Arm, File, PACKED_ARM, Surface};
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
    /// Base URLs holding files by hash, tried only when the source fails.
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
        let mut zips: Zips = Vec::new();
        for file in files {
            let path = self.path(id, file);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == file.bytes) {
                paths.push(path);
                continue;
            }
            progress(file);
            let part = folder.join(format!(".{}.{}.part", file.name, std::process::id()));
            let mut failures = Vec::new();
            let mut done = false;
            for (url, member) in self.tries(file) {
                let got = match member {
                    None => self.download(&url, &part),
                    Some(member) => self
                        .zip(&url, &folder, &mut zips)
                        .and_then(|zip| unzip(&zip, member, &part)),
                };
                match got.and_then(|()| check(&part, file)) {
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
                drop_zips(&zips);
                return Err(Error(format!(
                    "couldn't fetch {} of {id}: {}",
                    file.name,
                    failures.join("; ")
                )));
            }
            paths.push(path);
        }
        drop_zips(&zips);
        Ok(paths)
    }

    /// Where to ask for `file`, in order: its source (which may hold it in a zip), then each
    /// mirror (which holds the file itself, by its hash).
    fn tries<'a>(&self, file: &'a File) -> Vec<(String, Option<&'a str>)> {
        std::iter::once((file.url.to_owned(), file.member))
            .chain(
                self.mirrors
                    .iter()
                    .map(|m| (format!("{}/{}", m.trim_end_matches('/'), file.sha256), None)),
            )
            .collect()
    }

    /// The zip at `url`, fetched into `folder` the first time this call wants it; if that
    /// failed, its failure again, without asking twice.
    fn zip(&self, url: &str, folder: &Path, zips: &mut Zips) -> Result<PathBuf, Error> {
        if let Some((_, got)) = zips.iter().find(|(u, _)| u == url) {
            return got.clone();
        }
        let path = folder.join(format!(".{}.{}.zip.part", zips.len(), std::process::id()));
        let got = self.download(url, &path).map(|()| path.clone());
        if got.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        zips.push((url.to_owned(), got.clone()));
        got
    }

    /// Where a surface's maps are as a renderer reads them, here or not: its colour, normal, ARM
    /// (the source's, or the one packed from its maps) and height.
    pub fn surface_files(&self, s: &Surface) -> SurfaceFiles {
        SurfaceFiles {
            base: self.path(s.id, &s.maps.base),
            normal: self.path(s.id, &s.maps.normal),
            arm: match s.maps.arm {
                Arm::Packed(f) => self.path(s.id, &f),
                Arm::Apart { .. } => self.dir.join(s.id).join(PACKED_ARM),
            },
            height: s.maps.height.map(|f| self.path(s.id, &f)),
        }
    }

    /// Whether a surface is here as a renderer reads it, its ARM packed if the source gave it
    /// apart.
    pub fn has_surface(&self, s: &Surface) -> bool {
        self.has(s.id, &s.maps.files())
            && std::fs::metadata(self.surface_files(s).arm).is_ok_and(|m| m.len() > 0)
    }

    /// A surface as a renderer reads it: fetches what is missing, then packs an ARM its source
    /// gave apart.
    #[cfg(feature = "pack")]
    pub fn surface(&self, s: &Surface, progress: impl FnMut(&File)) -> Result<SurfaceFiles, Error> {
        self.fetch(s.id, &s.maps.files(), progress)?;
        let files = self.surface_files(s);
        if let Arm::Apart {
            occlusion,
            roughness,
        } = s.maps.arm
            && !self.has_surface(s)
        {
            pack_arm(
                occlusion.map(|f| self.path(s.id, &f)).as_deref(),
                &self.path(s.id, &roughness),
                &files.arm,
            )?;
        }
        Ok(files)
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

/// A surface's maps on disk, as a renderer reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceFiles {
    /// Colour, sRGB.
    pub base: PathBuf,
    /// Normal, OpenGL's convention (green up).
    pub normal: PathBuf,
    /// Ambient occlusion, roughness and metalness in R, G and B.
    pub arm: PathBuf,
    /// Height, white high, where the source has one.
    pub height: Option<PathBuf>,
}

/// The zips one call fetched, by URL: each file, or why it couldn't be had.
type Zips = Vec<(String, Result<PathBuf, Error>)>;

fn drop_zips(zips: &Zips) {
    for path in zips.iter().filter_map(|(_, got)| got.as_ref().ok()) {
        let _ = std::fs::remove_file(path);
    }
}

/// `member` of the zip at `zip`, written to `to`. `unzip -p` writes it to its output, never to a
/// path the zip names.
fn unzip(zip: &Path, member: &str, to: &Path) -> Result<(), Error> {
    let out = Command::new("unzip")
        .arg("-p")
        .arg(zip)
        .arg(member)
        .output()
        .map_err(|e| Error(format!("can't run unzip: {e}")))?;
    if !out.status.success() {
        return Err(Error(format!(
            "{member} isn't in the zip: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    std::fs::write(to, &out.stdout).map_err(|e| Error(format!("{}: {e}", to.display())))
}

/// Occlusion (white where there is none) and roughness into R and G of one PNG, no metal, at the
/// roughness map's size: written beside `to` and renamed into place.
#[cfg(feature = "pack")]
pub fn pack_arm(occlusion: Option<&Path>, roughness: &Path, to: &Path) -> Result<(), Error> {
    let open = |p: &Path| {
        image::open(p)
            .map(|i| i.to_luma8())
            .map_err(|e| Error(format!("{}: {e}", p.display())))
    };
    let rough = open(roughness)?;
    let (w, h) = rough.dimensions();
    let ao = match occlusion {
        Some(p) => {
            let ao = open(p)?;
            if ao.dimensions() != (w, h) {
                image::imageops::resize(&ao, w, h, image::imageops::FilterType::Triangle)
            } else {
                ao
            }
        }
        None => image::GrayImage::from_pixel(w, h, image::Luma([255])),
    };
    let arm = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([ao.get_pixel(x, y)[0], rough.get_pixel(x, y)[0], 0])
    });
    let name = to.file_name().and_then(|n| n.to_str()).unwrap_or("arm");
    let part = to.with_file_name(format!(".{name}.{}.part", std::process::id()));
    arm.save_with_format(&part, image::ImageFormat::Png)
        .map_err(|e| Error(format!("{}: {e}", part.display())))?;
    std::fs::rename(&part, to).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        Error(format!("can't keep {}: {e}", to.display()))
    })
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
            member: None,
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
            member: None,
        };
        let err = fetcher.fetch("b", &[bad], |_| {}).unwrap_err();
        assert!(err.0.contains("SHA-256"), "{err}");
        assert!(!fetcher.path("b", &bad).exists());
        // No partial file left behind.
        let left: Vec<_> = std::fs::read_dir(dir.join("assets/b")).unwrap().collect();
        assert!(left.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_source_is_asked_first_and_a_mirror_only_when_it_fails() {
        let dir = scratch("mirror");
        let held = dir.join("held.bin");
        std::fs::write(&held, b"the sea").unwrap();
        let sha: &'static str = Box::leak(sha256(&held).unwrap().into_boxed_str());
        // The mirror holds the file by its hash; the source is gone.
        std::fs::create_dir_all(dir.join("mirror")).unwrap();
        std::fs::rename(&held, dir.join("mirror").join(sha)).unwrap();
        let url: &'static str =
            Box::leak(format!("file://{}", dir.join("gone.bin").display()).into_boxed_str());
        let file = File {
            name: "sea.bin",
            url,
            bytes: 7,
            sha256: sha,
            member: None,
        };
        let mut fetcher = Fetcher::new(dir.join("assets"), "look-test/0");
        fetcher.mirrors = vec![format!("file://{}/", dir.join("mirror").display())];
        let tries = fetcher.tries(&file);
        assert_eq!(tries[0], (url.to_owned(), None), "the source first");
        assert!(tries[1].0.ends_with(&format!("mirror/{sha}")), "{tries:?}");
        let paths = fetcher.fetch("s", &[file], |_| {}).unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"the sea");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A zip of `entries`, stored (not compressed), as a source's would be read.
    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 == 1 {
                        (c >> 1) ^ 0xEDB8_8320
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        }
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in entries {
            let offset = out.len() as u32;
            let (crc, len, n) = (crc32(data), data.len() as u32, name.len() as u16);
            let header = |sig: u32, central: bool| {
                let mut h = sig.to_le_bytes().to_vec();
                if central {
                    h.extend(20u16.to_le_bytes());
                }
                for v in [20u16, 0, 0, 0, 0] {
                    h.extend(v.to_le_bytes());
                }
                h.extend(crc.to_le_bytes());
                h.extend(len.to_le_bytes());
                h.extend(len.to_le_bytes());
                h.extend(n.to_le_bytes());
                h.extend(0u16.to_le_bytes());
                if central {
                    for v in [0u16, 0, 0] {
                        h.extend(v.to_le_bytes());
                    }
                    h.extend(0u32.to_le_bytes());
                    h.extend(offset.to_le_bytes());
                }
                h.extend(name.as_bytes());
                h
            };
            out.extend(header(0x0403_4b50, false));
            out.extend(*data);
            central.extend(header(0x0201_4b50, true));
        }
        let (at, size, count) = (out.len() as u32, central.len() as u32, entries.len() as u16);
        out.extend(central);
        out.extend(0x0605_4b50u32.to_le_bytes());
        for v in [0u16, 0, count, count] {
            out.extend(v.to_le_bytes());
        }
        out.extend(size.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    #[test]
    fn a_zipped_file_is_taken_out_checked_and_the_zip_thrown_away() {
        let dir = scratch("zip");
        let zip = dir.join("Ground_1K-JPG.zip");
        std::fs::write(
            &zip,
            stored_zip(&[
                ("Ground_Color.jpg", b"colour"),
                ("Ground_Roughness.jpg", b"rough!"),
            ]),
        )
        .unwrap();
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let url = leak(format!("file://{}", zip.display()));
        let member = |name: &'static str, member: &'static str, data: &[u8]| {
            let at = dir.join(format!("{name}.want"));
            std::fs::write(&at, data).unwrap();
            File {
                name,
                url,
                bytes: data.len() as u64,
                sha256: leak(sha256(&at).unwrap()),
                member: Some(member),
            }
        };
        let colour = member("base.jpg", "Ground_Color.jpg", b"colour");
        let rough = member("roughness.jpg", "Ground_Roughness.jpg", b"rough!");
        let fetcher = Fetcher::new(dir.join("assets"), "look-test/0");
        let paths = fetcher.fetch("ground", &[colour, rough], |_| {}).unwrap();
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"colour");
        assert_eq!(std::fs::read(&paths[1]).unwrap(), b"rough!");
        // Only the maps are kept: no zip, no partial file.
        let mut left: Vec<String> = std::fs::read_dir(dir.join("assets/ground"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["base.jpg", "roughness.jpg"]);

        // A member not in the zip, or not as pinned, is not kept.
        let wrong = File {
            name: "normal.jpg",
            member: Some("Ground_NormalGL.jpg"),
            ..colour
        };
        let err = fetcher.fetch("ground", &[wrong], |_| {}).unwrap_err();
        assert!(err.0.contains("isn't in the zip"), "{err}");
        let swapped = File {
            name: "height.jpg",
            member: Some("Ground_Roughness.jpg"),
            ..colour
        };
        let err = fetcher.fetch("ground", &[swapped], |_| {}).unwrap_err();
        assert!(err.0.contains("SHA-256"), "{err}");
        assert_eq!(
            std::fs::read_dir(dir.join("assets/ground"))
                .unwrap()
                .count(),
            2
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "pack")]
    #[test]
    fn occlusion_and_roughness_given_apart_are_packed_as_arm() {
        let dir = scratch("arm");
        let ao = dir.join("ao.png");
        let rough = dir.join("rough.png");
        image::GrayImage::from_fn(4, 2, |x, _| image::Luma([x as u8 * 50]))
            .save(&ao)
            .unwrap();
        image::GrayImage::from_fn(4, 2, |_, y| image::Luma([100 + y as u8]))
            .save(&rough)
            .unwrap();
        let arm = dir.join("arm.png");
        pack_arm(Some(&ao), &rough, &arm).unwrap();
        let got = image::open(&arm).unwrap().to_rgb8();
        assert_eq!(got.dimensions(), (4, 2));
        assert_eq!(got.get_pixel(3, 1).0, [150, 101, 0]);
        // No occlusion map: nothing occluded.
        pack_arm(None, &rough, &arm).unwrap();
        assert_eq!(
            image::open(&arm).unwrap().to_rgb8().get_pixel(0, 0).0,
            [255, 100, 0]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_surface_given_apart_reads_its_packed_arm() {
        let s = crate::catalogue::surface("grass").unwrap();
        let fetcher = Fetcher::new("/assets", "look-test/0");
        let files = fetcher.surface_files(s);
        assert_eq!(files.arm, Path::new("/assets/grass").join(PACKED_ARM));
        assert_eq!(files.base, Path::new("/assets/grass/base.jpg"));
        assert_eq!(
            files.height.as_deref(),
            Some(Path::new("/assets/grass/height.jpg"))
        );
        let s = crate::catalogue::surface("oak").unwrap();
        assert_eq!(
            fetcher.surface_files(s).arm,
            Path::new("/assets/oak/arm.jpg")
        );
        assert!(!fetcher.has_surface(s));
    }
}
