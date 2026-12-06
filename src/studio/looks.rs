//! Studio's skies and surfaces, from `look`'s catalogue (shared with PaceMap): found on disk for
//! a plan without ever waiting on the network (`find`), fetched when chosen (`fetch`, checked
//! against their pinned SHA-256), and a sky's light baked once and kept, in memory and on disk.
//!
//! They live in `~/Library/Application Support/scrawl/assets/<id>/`, out of any capture, and are
//! fetched from Poly Haven naming Scrawl and its version (its terms ask that), so a document
//! that names one works on another Mac once it has been fetched there.

use super::environment::{FoundSky, FoundSurface, Looks, World};
use anyhow::{Context, Result, anyhow};
use look::bake::Light;
use look::catalogue::{self, Repeat};
use look::fetch::Fetcher;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// A person's own sky has no known ground: its picture's lower half is laid on the floor out to
/// this many metres, as a city plaza's would be.
const OWN_REACH: f32 = 20.0;
const OWN_HEIGHT: f32 = 1.7;

pub fn dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("scrawl/assets")
}

pub fn fetcher() -> Fetcher {
    Fetcher::new(
        dir(),
        format!(
            "Scrawl/{} (+https://github.com/turbotobias/scrawl)",
            env!("CARGO_PKG_VERSION")
        ),
    )
}

/// The chosen sky and surface that are here; a sky's light from its bake (made now if it was
/// never made: under a second). Nothing is fetched.
pub fn find(world: &World, own: Option<&Path>) -> Looks {
    let fetcher = fetcher();
    let sky = match world.sky.as_str() {
        "painted" => None,
        "own" => own.and_then(|path| {
            baked(path)
                .map_err(|e| crate::capture::scrawl_log(format!("Studio sky: {e:#}")))
                .ok()
                .map(|light| FoundSky {
                    path: path.to_owned(),
                    light,
                    reach: OWN_REACH,
                    height: OWN_HEIGHT,
                })
        }),
        id => catalogue::sky(id)
            .filter(|s| fetcher.has(s.id, &[s.file]))
            .and_then(|s| {
                let path = fetcher.path(s.id, &s.file);
                baked(&path)
                    .map_err(|e| crate::capture::scrawl_log(format!("Studio sky {id}: {e:#}")))
                    .ok()
                    .map(|light| FoundSky {
                        path,
                        light,
                        reach: s.reach,
                        height: s.height,
                    })
            }),
    };
    let surface = catalogue::surface(world.surface.as_str())
        .filter(|s| fetcher.has_surface(s))
        .map(|s| {
            let files = fetcher.surface_files(s);
            FoundSurface {
                maps: [files.base, files.normal, files.arm],
                metres: s.metres,
                aspect: s.aspect,
                free: s.repeat == Repeat::Free,
            }
        });
    Looks { sky, surface }
}

/// The chosen catalogue sky and surface that are not here yet: id and label.
pub fn missing(world: &World) -> Vec<(&'static str, &'static str)> {
    let fetcher = fetcher();
    let mut out = Vec::new();
    if let Some(s) = catalogue::sky(world.sky.as_str())
        && !fetcher.has(s.id, &[s.file])
    {
        out.push((s.id, s.label));
    }
    if let Some(s) = catalogue::surface(world.surface.as_str())
        && !fetcher.has_surface(s)
    {
        out.push((s.id, s.label));
    }
    out
}

/// Fetches a catalogue sky or surface (and bakes a sky's light), unless it is here already.
pub fn fetch(id: &str) -> Result<()> {
    let fetcher = fetcher();
    if let Some(s) = catalogue::sky(id) {
        let paths = fetcher
            .fetch(s.id, &[s.file], |f| {
                crate::capture::scrawl_log(format!(
                    "Studio: fetching {} ({}, {} MB) from {}",
                    s.label,
                    f.name,
                    f.bytes / 1_000_000,
                    s.source.name()
                ))
            })
            .map_err(|e| anyhow!("{e}"))?;
        baked(&paths[0])?;
        return Ok(());
    }
    if let Some(s) = catalogue::surface(id) {
        fetcher
            .surface(s, |f| {
                crate::capture::scrawl_log(format!(
                    "Studio: fetching {} ({}, {} MB) from {}",
                    s.label,
                    f.name,
                    f.bytes / 1_000_000,
                    s.source.name()
                ))
            })
            .map_err(|e| anyhow!("{e}"))?;
        return Ok(());
    }
    Err(anyhow!("no sky or surface is called {id}"))
}

/// Fetches whatever `world` names that is not here: what an export does first. Returns what
/// could not be had (the export paints those instead).
pub fn ensure(world: &World) -> Vec<String> {
    missing(world)
        .into_iter()
        .filter_map(|(id, label)| {
            fetch(id)
                .err()
                .map(|e| format!("{label} couldn't be fetched, so it is painted: {e:#}"))
        })
        .collect()
}

/// `scrawl looks`: the catalogue, one line each; `fetch` gets an id (or `all`) first.
pub fn command(fetch_id: Option<&str>) -> Result<()> {
    let fetcher = fetcher();
    if let Some(id) = fetch_id {
        let ids: Vec<&str> = if id == "all" {
            catalogue::SKIES
                .iter()
                .map(|s| s.id)
                .chain(catalogue::SURFACES.iter().map(|s| s.id))
                .collect()
        } else {
            vec![id]
        };
        for id in ids {
            fetch(id)?;
        }
    }
    let mb = |bytes: u64| bytes as f64 / 1e6;
    println!("Skies (world.sky), from {}:", dir().display());
    for s in catalogue::SKIES {
        let here = if fetcher.has(s.id, &[s.file]) {
            "here"
        } else {
            "not fetched"
        };
        println!(
            "  {:<12} {:<16} {:>4.1} MB  {} · {} · {here}",
            s.id,
            s.label,
            mb(s.file.bytes),
            look::credits::line(s.source, s.source_id),
            s.source.page(s.source_id)
        );
    }
    println!("Surfaces (world.surface), besides the painted plain, concrete, wood and tile:");
    for s in catalogue::SURFACES {
        let files = s.maps.files();
        let here = if fetcher.has_surface(s) {
            "here"
        } else {
            "not fetched"
        };
        println!(
            "  {:<14} {:<16} {:>4.1} MB  {:.2} m  {} · {} · {here}",
            s.id,
            s.label,
            mb(files.iter().map(|f| f.bytes).sum()),
            s.metres,
            look::credits::line(s.source, s.source_id),
            s.source.page(s.source_id)
        );
    }
    println!("Your own sky: Studio's Light → Your own sky… (.hdr or .exr).");
    println!(
        "Poly Haven is funded by its patrons; if these help you, consider supporting it: {}",
        look::credits::support(catalogue::Source::PolyHaven)
    );
    Ok(())
}

/// A sky's light: from memory, from the bake kept on disk, or baked now.
pub fn baked(path: &Path) -> Result<Light> {
    let meta = std::fs::metadata(path).with_context(|| format!("no sky at {}", path.display()))?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    let key = format!(
        "{}\n{}\n{stamp}\n{}",
        path.display(),
        meta.len(),
        look::bake::VERSION
    );
    static MEMO: OnceLock<Mutex<HashMap<String, Light>>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(light) = memo.lock().ok().and_then(|m| m.get(&key).copied()) {
        return Ok(light);
    }
    let name = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        format!("{:016x}", h.finish())
    };
    let kept = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("scrawl/sky-light")
        .join(format!("{name}.json"));
    let light = match std::fs::read_to_string(&kept)
        .ok()
        .and_then(|text| serde_json::from_str::<Light>(&text).ok())
        .filter(|l| l.version == look::bake::VERSION)
    {
        Some(light) => light,
        None => {
            let sky = look::bake::read(path).map_err(|e| anyhow!("{e}"))?;
            let light = look::bake::bake(&sky);
            if let Some(parent) = kept.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&kept, serde_json::to_string(&light).unwrap_or_default());
            light
        }
    };
    if let Ok(mut m) = memo.lock() {
        m.insert(key, light);
    }
    Ok(light)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::environment::Name;

    #[test]
    fn painted_needs_nothing_and_a_missing_scan_is_named() {
        let world = World::default();
        assert!(missing(&world).is_empty());
        let looks = find(&world, None);
        assert!(looks.sky.is_none() && looks.surface.is_none());
        // An id that is no sky or surface is neither found nor fetched.
        let odd = World {
            sky: Name::new("nowhere"),
            surface: Name::new("nothing"),
            ..World::default()
        };
        assert!(missing(&odd).is_empty());
        assert!(fetch("nowhere").is_err());
    }
}
