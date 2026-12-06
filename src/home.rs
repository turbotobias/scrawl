//! Settings › Home, the page Scrawl opens on (and when its icon is clicked while it runs): the
//! latest captures with what to do with each, how many were made each day lately, and the ways
//! to start one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::Serialize;

use crate::model::ScrawlBundle;

/// Captures shown.
pub const RECENT: usize = 6;
/// How far back the activity strip counts.
pub const DAYS: u64 = 14;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    pub path: String,
    pub created_at_ms: u64,
    /// The app or window it was of.
    pub title: String,
    /// The first words said, if any.
    pub words: Option<String>,
    pub duration_ms: u64,
    pub frames: usize,
    /// `contact-sheet.png`, when it's there.
    pub thumbnail: Option<String>,
    /// The agent session it went to.
    pub sent_to: Option<String>,
    /// The recording is still there (Studio and export need it).
    pub video: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeView {
    pub recent: Vec<Recent>,
    /// When each capture of the last `DAYS` days was made (ms), for the activity strip, which
    /// the window buckets into its own days.
    pub times: Vec<u64>,
    pub total: usize,
    /// Studio is offered (`studio::offered`) and Improve Transcript is on (`improveTranscript`).
    pub studio: bool,
    pub improve: bool,
    /// A capture just copied, for a moment (the window shows Copied on it).
    pub copied: Option<String>,
    /// A capture Studio is opening.
    pub opening: Option<String>,
}

/// When a capture was made: from its folder name (`scrawl-<ms>-…`), else the folder's time.
fn made_at(path: &Path) -> u64 {
    let named = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("scrawl-"))
        .and_then(|rest| rest.split('-').next())
        .and_then(|ms| ms.parse::<u64>().ok())
        .filter(|ms| *ms > 1_000_000_000_000);
    named.unwrap_or_else(|| {
        std::fs::metadata(path)
            .and_then(|m| m.created().or_else(|_| m.modified()))
            .ok()
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_millis() as u64)
    })
}

/// A capture's card, read from its `scrawl.json` (remembered while that file doesn't change).
fn card(path: &Path, made: u64) -> Option<Recent> {
    /// Each card with the name of its video, by folder, and when `scrawl.json` last changed.
    type Cached = HashMap<PathBuf, (SystemTime, Recent, Option<String>)>;
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let json = path.join("scrawl.json");
    let changed = std::fs::metadata(&json).and_then(|m| m.modified()).ok()?;
    // Retention takes the video away without touching scrawl.json.
    let present = |name: &Option<String>| name.as_deref().is_some_and(|n| path.join(n).is_file());
    if let Ok(mut cache) = CACHE.lock()
        && let Some((at, recent, video)) = cache.get_or_insert_with(HashMap::new).get(path)
        && *at == changed
    {
        return Some(Recent {
            video: present(video),
            ..recent.clone()
        });
    }
    let bundle: ScrawlBundle = serde_json::from_slice(&std::fs::read(&json).ok()?).ok()?;
    // What `scrawl record` filmed beside the app is an automation's take, not the person's.
    if bundle.automated {
        return None;
    }
    let title = bundle
        .target
        .app
        .clone()
        .or_else(|| bundle.target.window_title.clone())
        .or_else(|| bundle.device.as_ref().map(|_| "iPhone".to_owned()))
        .unwrap_or_else(|| "Screen".to_owned());
    let words = bundle
        .transcript
        .text
        .split_whitespace()
        .collect::<Vec<_>>();
    let words = (!words.is_empty()).then(|| {
        let mut said = words.iter().take(18).copied().collect::<Vec<_>>().join(" ");
        if words.len() > 18 {
            said.push('…');
        }
        said
    });
    let sheet = path.join(&bundle.contact_sheet);
    let recent = Recent {
        path: path.to_string_lossy().into_owned(),
        created_at_ms: if bundle.created_at_ms > 0 {
            bundle.created_at_ms
        } else {
            made
        },
        title,
        words,
        duration_ms: bundle.duration_ms,
        frames: bundle.keyframes.len(),
        thumbnail: sheet
            .is_file()
            .then(|| sheet.to_string_lossy().into_owned()),
        sent_to: bundle.destination.as_ref().map(|d| {
            if d.title.is_empty() {
                d.session.clone()
            } else {
                d.title.clone()
            }
        }),
        video: present(&bundle.video),
    };
    if let Ok(mut cache) = CACHE.lock() {
        cache
            .get_or_insert_with(HashMap::new)
            .insert(path.to_owned(), (changed, recent.clone(), bundle.video));
    }
    Some(recent)
}

/// The newest `count` captures in `dir` that still have their video, as cards (Studio's desk).
pub fn recent(dir: &Path, count: usize) -> Vec<Recent> {
    let mut all: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "scrawl") && path.is_dir())
        .map(|path| (made_at(&path), path))
        .collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.iter()
        .filter_map(|(made, path)| card(path, *made))
        .filter(|r| r.video)
        .take(count)
        .collect()
}

/// The captures in `dir`: the newest `RECENT` as cards, and when each of the last `DAYS` days'
/// were made.
pub fn read(dir: &Path, now_ms: u64) -> HomeView {
    let mut all: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "scrawl") && path.is_dir())
        .map(|path| (made_at(&path), path))
        .collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    let since = now_ms.saturating_sub(DAYS * 86_400_000);
    HomeView {
        recent: all
            .iter()
            .filter_map(|(made, path)| card(path, *made))
            .take(RECENT)
            .collect(),
        times: all
            .iter()
            .map(|(made, _)| *made)
            .filter(|made| *made >= since)
            .collect(),
        total: all.len(),
        studio: crate::studio::offered(),
        improve: crate::handoff::experiment("improveTranscript"),
        copied: None,
        opening: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(dir: &Path, name: &str, app: &str, said: &str) -> PathBuf {
        let path = dir.join(format!("{name}.scrawl"));
        std::fs::create_dir_all(&path).unwrap();
        let made: u64 = name
            .trim_start_matches("scrawl-")
            .split('-')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let json = serde_json::json!({
            "version": 1, "id": name, "createdAtMs": made, "durationMs": 15_000,
            "target": {"mode": "window", "app": app, "displayId": 1,
                       "frame": {"x": 0, "y": 0, "width": 100, "height": 100, "scale": 2}},
            "transcript": {"source": "test", "text": said, "segments": []},
            "strokes": [], "marks": [], "events": [], "keyframes": [], "contactSheet": "contact-sheet.png",
        });
        std::fs::write(path.join("scrawl.json"), json.to_string()).unwrap();
        std::fs::write(path.join("contact-sheet.png"), b"png").unwrap();
        path
    }

    #[test]
    fn newest_captures_first_with_what_was_said() {
        let dir = std::env::temp_dir().join(format!("scrawl-home-{}", crate::make_bundle_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let day = 86_400_000;
        let now = 1_800_000_000_000;
        bundle(
            &dir,
            "scrawl-1799999000000-a",
            "Safari",
            "the pay button runs out of its window",
        );
        bundle(&dir, "scrawl-1799990000000-b", "Xcode", "");
        bundle(
            &dir,
            &format!("scrawl-{}-c", now - 20 * day),
            "Notes",
            "old",
        );
        std::fs::create_dir_all(&dir.join("not-a-capture")).unwrap();
        // The newest of all, filmed by `scrawl record` without sound: counted, never a card.
        let take = bundle(&dir, "scrawl-1799999500000-d", "Simulator", "");
        let manifest = take.join("scrawl.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        json["automated"] = true.into();
        std::fs::write(&manifest, json.to_string()).unwrap();
        let home = read(&dir, now);
        let titles: Vec<&str> = home.recent.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["Safari", "Xcode", "Notes"]);
        assert_eq!(
            home.recent[0].words.as_deref(),
            Some("the pay button runs out of its window")
        );
        assert_eq!(home.recent[1].words, None);
        assert!(
            home.recent[0]
                .thumbnail
                .as_deref()
                .unwrap()
                .ends_with("contact-sheet.png")
        );
        assert!(!home.recent[0].video);
        assert_eq!(home.total, 4);
        assert_eq!(
            home.times,
            [1_799_999_500_000, 1_799_999_000_000, 1_799_990_000_000],
            "only the last 14 days"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
