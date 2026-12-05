//! A Screen capture writes `unfinished.json` beside its video and audio before its bundle is built
//! and removes it once `scrawl.json` is there: the target, ink, clicks and window log that only
//! lived in memory. If the build dies with the process (#58: transcription crashed on CPUs without
//! AVX-512), the next launch runs `scrawl recover` in a child process, which builds the bundle
//! from those files in place. Each bundle gets one try (`.recovering`), so a crash that happens
//! again can't take every launch down with it.
//!
//! An iPhone capture whose app died before its bundle was built leaves the mirror's movie,
//! `recording.mov` (its sound is the built-in microphone), and the narration every Mac input kept
//! on disk as it recorded (`audio::SPOOL`). Once those have sat untouched for `ORPHAN_SETTLE` it is
//! rebuilt from them (`phone::recover_movie`): no ink or clicks. A Screen capture whose app died
//! while recording is rebuilt the same way from its video and that narration.
//!
//! Captures from before the journal (0.3.10 on Windows crashed the same way) left only
//! `recording.mp4` and `audio.wav`. Once those have sat untouched for `ORPHAN_SETTLE` they are
//! rebuilt too, from the video and audio alone: the whole frame, no ink or clicks, keyframes from
//! scene changes and the transcript. A live capture never looks like that: `audio.wav` is written
//! only when the recording has stopped, just before `unfinished.json`.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::capture::scrawl_log;
use crate::model::{
    CaptureMode, InteractionEvent, RgbaFrame, Stroke, TargetFrame, TargetInfo, TranscriptData,
};
use crate::windows::{CursorSample, WindowSnapshot};

pub const UNFINISHED: &str = "unfinished.json";
pub const RECOVERING: &str = ".recovering";

/// A journal younger than this may belong to a build still running in another process.
const SETTLE: Duration = Duration::from_secs(15);
/// Video and audio without a journal are left alone until nothing in the bundle changed for this
/// long.
const ORPHAN_SETTLE: Duration = Duration::from_secs(10 * 60);
const VIDEO: &str = "recording.mp4";
const PHONE_MOVIE: &str = "recording.mov";
const AUDIO: &str = "audio.wav";
/// The movie starts this much after the audio at most (measured: 50–500 ms).
const MAX_VIDEO_OFFSET_MS: u64 = 1_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unfinished {
    pub target: TargetInfo,
    pub duration_ms: u64,
    #[serde(default)]
    pub video: Option<String>,
    #[serde(default)]
    pub video_offset_ms: u64,
    #[serde(default)]
    pub strokes: Vec<Stroke>,
    #[serde(default)]
    pub events: Vec<InteractionEvent>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub windows: Vec<WindowSnapshot>,
    #[serde(default)]
    pub cursor: Vec<CursorSample>,
}

pub fn write(bundle_dir: &Path, unfinished: &Unfinished) {
    let written = serde_json::to_vec(unfinished)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| Ok(std::fs::write(bundle_dir.join(UNFINISHED), bytes)?));
    if let Err(error) = written {
        scrawl_log(format!("recover: could not write {UNFINISHED}: {error:#}"));
    }
}

pub fn finished(bundle_dir: &Path) {
    let _ = std::fs::remove_file(bundle_dir.join(UNFINISHED));
    let _ = std::fs::remove_file(bundle_dir.join(RECOVERING));
}

pub fn read(bundle_dir: &Path) -> Result<Unfinished> {
    let path = bundle_dir.join(UNFINISHED);
    serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("Could not read {}", path.display()))?,
    )
    .with_context(|| format!("Invalid {}", path.display()))
}

/// The narration a recording kept on disk as it went (`audio::SPOOL`): its files, if any.
fn spool_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join(crate::audio::SPOOL))
        .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

/// A bundle with a Screen capture's video and its audio (or the narration it kept on disk while
/// recording) and no journal: its build never ran, or the app died recording. A phone
/// recording's (`timeline.json`) is left to the phone, which sends it again.
fn orphaned(dir: &Path) -> bool {
    dir.join(VIDEO).is_file()
        && (dir.join(AUDIO).is_file() || !spool_files(dir).is_empty())
        && !dir.join(UNFINISHED).exists()
        && !dir.join("timeline.json").exists()
}

/// The narration a recording kept on disk (`audio::SPOOL`), merged as its stop would have, written
/// as the bundle's `audio.wav` and `tracks/`; with when it started (epoch ms).
fn audio_from_spool(dir: &Path) -> Result<Option<(u64, crate::audio::RecordedAudio)>> {
    let Some((started_at_ms, takes)) = crate::audio::read_spool(dir) else {
        return Ok(None);
    };
    let (merged, switched, tracks) = crate::audio::mixdown(takes, 0);
    let wav = crate::audio::encode_wav_16k(&merged)?;
    std::fs::write(dir.join(AUDIO), &wav)?;
    crate::tracks::write(dir, &merged, &tracks)?;
    let mut audio = crate::audio::recorded_audio_from_wav(wav)?;
    audio.switched = switched;
    audio.tracks = tracks;
    scrawl_log(format!(
        "recover: {} s of narration from {} input(s) kept on disk",
        audio.duration_ms / 1_000,
        audio.tracks.len()
    ));
    Ok(Some((started_at_ms, audio)))
}

/// A bundle with only an iPhone mirror's movie: the app died before building it. A ScrawlKit
/// import (`timeline.json`) is left to the phone, which sends it again.
fn orphaned_phone(dir: &Path) -> bool {
    dir.join(PHONE_MOVIE).is_file()
        && !dir.join(UNFINISHED).exists()
        && !dir.join("timeline.json").exists()
}

/// Whether a build is still owed to `dir`: nothing built it and it hasn't been tried.
pub fn owed(dir: &Path) -> bool {
    !dir.join("scrawl.json").exists()
        && !dir.join(RECOVERING).exists()
        && (dir.join(UNFINISHED).is_file() || orphaned(dir) || orphaned_phone(dir))
}

fn untouched_for(path: &Path, now: SystemTime, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|ago| ago >= age))
}

/// Bundles in `captures` whose build never finished and hasn't been retried.
pub fn pending(captures: &Path, now: SystemTime) -> Vec<PathBuf> {
    pending_unless(captures, now, crate::live::holds)
}

/// `live` is the bundles a running process still records or builds (`crate::live`): theirs are
/// not unfinished, however long their files have sat (a still screen, a long transcription).
fn pending_unless(captures: &Path, now: SystemTime, live: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(captures) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|dir| {
            dir.extension().is_some_and(|ext| ext == "scrawl")
                && owed(dir)
                && if orphaned(dir) || orphaned_phone(dir) {
                    // Nothing in it changed for a while: not a recording still going.
                    [
                        dir.clone(),
                        dir.join(VIDEO),
                        dir.join(AUDIO),
                        dir.join(PHONE_MOVIE),
                    ]
                    .into_iter()
                    .filter(|path| path.exists())
                    .chain(spool_files(dir))
                    .all(|path| untouched_for(&path, now, ORPHAN_SETTLE))
                } else {
                    untouched_for(&dir.join(UNFINISHED), now, SETTLE)
                }
                && !live(dir)
        })
        .collect();
    dirs.sort();
    dirs
}

/// What an orphaned bundle's build would have been given: its whole video as a Screen capture.
pub fn orphan_recipe(video: &crate::helper::Probe, audio_ms: Option<u64>) -> Unfinished {
    // The audio runs from the start of the capture, the movie from its first frame.
    let offset = audio_ms
        .map_or(0, |audio| audio.saturating_sub(video.duration_ms))
        .min(MAX_VIDEO_OFFSET_MS);
    Unfinished {
        target: TargetInfo {
            mode: CaptureMode::Display,
            app: None,
            bundle_id: None,
            window_title: None,
            window_id: None,
            display_id: 0,
            frame: TargetFrame {
                x: 0.0,
                y: 0.0,
                width: f64::from(video.width.max(1)),
                height: f64::from(video.height.max(1)),
                scale: 1.0,
            },
        },
        duration_ms: audio_ms.unwrap_or(0).max(offset + video.duration_ms),
        video: Some(VIDEO.into()),
        video_offset_ms: offset,
        strokes: Vec::new(),
        events: Vec::new(),
        note: None,
        windows: Vec::new(),
        cursor: Vec::new(),
    }
}

/// The steps that read media, swapped out in tests.
#[derive(Clone, Copy)]
pub struct Media {
    pub probe: fn(&Path) -> Result<crate::helper::Probe>,
    pub frames: fn(&Path, crate::helper::FrameTimes, u32) -> Result<Vec<RgbaFrame>>,
    pub transcribe: fn(Option<&Path>, Option<&crate::audio::RecordedAudio>) -> TranscriptData,
}

impl Media {
    pub const SYSTEM: Media = Media {
        probe: crate::helper::probe,
        frames: crate::helper::frames,
        transcribe: crate::transcribe::transcribe,
    };
}

/// Builds one bundle in place from its journal, or from its video and audio alone, and marks it
/// tried first so a crash here isn't repeated at every launch.
pub fn rebuild(dir: &Path, media: &Media) -> Result<String> {
    anyhow::ensure!(
        !dir.join("scrawl.json").exists(),
        "{} is already built; `scrawl reprocess` rebuilds it into a new bundle",
        dir.display()
    );
    let _ = std::fs::write(dir.join(RECOVERING), "");
    scrawl_log(format!("recover: rebuilding {}", dir.display()));
    let result = if dir.join(UNFINISHED).is_file() {
        read(dir)
            .and_then(|unfinished| crate::rebuild_screen_bundle_with(dir, unfinished, None, media))
    } else if orphaned(dir) {
        if !dir.join(AUDIO).is_file() {
            audio_from_spool(dir)?;
        }
        let probe = (media.probe)(&dir.join(VIDEO));
        let audio_ms = std::fs::read(dir.join(AUDIO))
            .ok()
            .and_then(|wav| crate::audio::recorded_audio_from_wav(wav).ok())
            .map(|audio| audio.duration_ms);
        probe.and_then(|probe| {
            crate::rebuild_screen_bundle_with(
                dir,
                orphan_recipe(&probe, audio_ms),
                Some(None),
                media,
            )
        })
    } else if orphaned_phone(dir) {
        let movie = dir.join(PHONE_MOVIE);
        // The movie's first frame is about when its file was made.
        let movie_ms = std::fs::metadata(&movie)
            .and_then(|m| m.created())
            .ok()
            .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|at| at.as_millis() as i64);
        let narration = audio_from_spool(dir)?.map(|(started, audio)| crate::phone::Narration {
            late_ms: movie_ms.map_or(0, |movie| started as i64 - movie),
            audio,
        });
        crate::phone::recover_movie(dir, &movie, narration).map(|(_, _, summary)| summary)
    } else {
        Err(anyhow::anyhow!(
            "{} has neither {UNFINISHED}, {VIDEO} and {AUDIO}, nor {PHONE_MOVIE}",
            dir.display()
        ))
    };
    match &result {
        Ok(_) => {
            finished(dir);
            scrawl_log(format!("recover: rebuilt {}", dir.display()));
        }
        Err(error) => scrawl_log(format!(
            "recover: could not rebuild {}: {error:#}",
            dir.display()
        )),
    }
    result
}

/// At launch: rebuilds unfinished bundles in a child process, so a crash there leaves the app up.
pub fn start() {
    let captures = crate::handoff::default_captures_dir();
    if pending(&captures, SystemTime::now()).is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("scrawl-recover".into())
        .spawn(move || {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let mut command = std::process::Command::new(exe);
            command
                .arg("recover")
                .arg("--captures")
                .arg(&captures)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            match command.status() {
                Ok(status) => scrawl_log(format!("recover: finished ({status})")),
                Err(error) => scrawl_log(format!("recover: could not start: {error}")),
            }
        });
}

/// `scrawl recover`: rebuilds each pending bundle once, in place.
pub fn run(captures: &Path) -> Vec<(PathBuf, Result<String>)> {
    pending(captures, SystemTime::now())
        .into_iter()
        .map(|dir| {
            let result = rebuild(&dir, &Media::SYSTEM);
            (dir, result)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("scrawl-recover-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn unfinished() -> Unfinished {
        serde_json::from_value(serde_json::json!({
            "target": {
                "mode": "display",
                "displayId": 1,
                "frame": { "x": 0.0, "y": 0.0, "width": 1440.0, "height": 900.0, "scale": 2.0 },
            },
            "durationMs": 4200,
            "video": "recording.mp4",
        }))
        .unwrap()
    }

    #[test]
    fn a_bundle_without_its_manifest_is_rebuilt_once_after_it_settles() {
        let captures = temp_dir("pending");
        let bundle = |name: &str| {
            let dir = captures.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            write(&dir, &unfinished());
            dir
        };
        let crashed = bundle("a.scrawl");
        let built = bundle("b.scrawl");
        std::fs::write(built.join("scrawl.json"), "{}").unwrap();
        let tried = bundle("c.scrawl");
        std::fs::write(tried.join(RECOVERING), "").unwrap();
        std::fs::create_dir_all(captures.join("d.scrawl")).unwrap();

        let now = SystemTime::now();
        assert!(pending(&captures, now).is_empty(), "still settling");
        let later = now + SETTLE + Duration::from_secs(1);
        assert_eq!(pending(&captures, later), vec![crashed.clone()]);
        assert_eq!(read(&crashed).unwrap(), unfinished());

        finished(&crashed);
        assert!(pending(&captures, later).is_empty());
    }

    const W: u32 = 320;
    const H: u32 = 192;
    const MOVIE_MS: u64 = 3_000;

    /// Grey for the first half, blue for the second: one scene change at 1.5 s.
    fn colour_at(ms: u64) -> [u8; 3] {
        if ms < MOVIE_MS / 2 {
            [200, 200, 200]
        } else {
            [30, 60, 220]
        }
    }

    #[test]
    fn an_iphone_movie_left_without_its_bundle_is_owed_a_build_once_it_settles() {
        let captures = temp_dir("phone");
        let dir = captures.join("p.scrawl");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(PHONE_MOVIE), b"movie").unwrap();
        assert!(owed(&dir));
        let now = SystemTime::now();
        assert!(pending(&captures, now).is_empty(), "still settling");
        let later = now + ORPHAN_SETTLE + Duration::from_secs(1);
        assert_eq!(pending(&captures, later), vec![dir.clone()]);
        // A ScrawlKit import is the phone's to send again; a built bundle owes nothing.
        std::fs::write(dir.join("timeline.json"), b"{}").unwrap();
        assert!(!owed(&dir));
        std::fs::remove_file(dir.join("timeline.json")).unwrap();
        std::fs::write(dir.join("scrawl.json"), b"{}").unwrap();
        assert!(!owed(&dir));
    }

    /// What a 0.3.10 capture left: its video and audio, nothing else.
    fn orphan(captures: &Path, name: &str) -> PathBuf {
        let dir = captures.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(VIDEO), b"movie").unwrap();
        let tone: Vec<f32> = (0..16_000 * 3 + 1_600)
            .map(|i| (i as f32 * 0.05).sin() * 0.2)
            .collect();
        let wav = crate::audio::encode_wav_16k(&tone).unwrap();
        std::fs::write(dir.join(AUDIO), wav).unwrap();
        dir
    }

    fn fake_probe(_: &Path) -> Result<crate::helper::Probe> {
        Ok(serde_json::from_value(serde_json::json!({
            "durationMs": MOVIE_MS, "width": W, "height": H,
        }))?)
    }

    fn fake_frames(
        _: &Path,
        times: crate::helper::FrameTimes,
        max_edge: u32,
    ) -> Result<Vec<RgbaFrame>> {
        let times: Vec<u64> = match times {
            crate::helper::FrameTimes::Every(step) => {
                (0..MOVIE_MS).step_by(step as usize).collect()
            }
            crate::helper::FrameTimes::At(at) => at.to_vec(),
        };
        let (w, h) = if max_edge == 0 || max_edge >= W {
            (W, H)
        } else {
            (max_edge, H * max_edge / W)
        };
        Ok(times
            .into_iter()
            .map(|t| {
                let [r, g, b] = colour_at(t.min(MOVIE_MS - 1));
                RgbaFrame::new(t, w, h, [r, g, b, 255].repeat((w * h) as usize))
            })
            .collect())
    }

    fn fake_transcript(
        _: Option<&Path>,
        _: Option<&crate::audio::RecordedAudio>,
    ) -> TranscriptData {
        TranscriptData {
            source: "test".into(),
            text: "The login page. Now the settings are blue.".into(),
            segments: vec![
                crate::model::TranscriptSegment {
                    t0: 100,
                    t1: 1_200,
                    text: "The login page.".into(),
                },
                crate::model::TranscriptSegment {
                    t0: 1_600,
                    t1: 2_900,
                    text: "Now the settings are blue.".into(),
                },
            ],
            ..Default::default()
        }
    }

    const FAKE: Media = Media {
        probe: fake_probe,
        frames: fake_frames,
        transcribe: fake_transcript,
    };

    fn assert_rebuilt(dir: &Path) -> crate::model::ScrawlBundle {
        let bundle: crate::model::ScrawlBundle =
            serde_json::from_slice(&std::fs::read(dir.join("scrawl.json")).unwrap()).unwrap();
        assert!(!bundle.keyframes.is_empty());
        for keyframe in &bundle.keyframes {
            assert!(dir.join(&keyframe.file).is_file(), "{}", keyframe.file);
        }
        assert!(dir.join(&bundle.contact_sheet).is_file());
        assert!(dir.join("summary.md").is_file());
        assert_eq!(bundle.video.as_deref(), Some(VIDEO));
        assert_eq!(bundle.audio.as_deref(), Some(AUDIO));
        assert_eq!(bundle.target.mode, CaptureMode::Display);
        assert_eq!(
            (bundle.target.frame.width, bundle.target.frame.height),
            (f64::from(W), f64::from(H))
        );
        assert!(bundle.autocrop.is_none(), "the whole frame, not a crop");
        assert!(bundle.strokes.is_empty() && bundle.events.is_empty());
        assert!(!dir.join(RECOVERING).exists() && !dir.join(UNFINISHED).exists());
        assert!(!owed(dir));
        bundle
    }

    #[test]
    fn recover_picks_up_old_video_and_audio_without_a_journal_but_never_a_live_capture() {
        let captures = temp_dir("orphans");
        let lost = orphan(&captures, "a.scrawl");
        // Recording now: the movie grows, the audio is still in memory.
        let live = captures.join("b.scrawl");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::write(live.join(VIDEO), b"movie").unwrap();
        let built = orphan(&captures, "c.scrawl");
        std::fs::write(built.join("scrawl.json"), "{}").unwrap();
        let tried = orphan(&captures, "d.scrawl");
        std::fs::write(tried.join(RECOVERING), "").unwrap();
        // Since 0.3.11 the journal follows the audio, and the journal decides.
        let journaled = orphan(&captures, "e.scrawl");
        write(&journaled, &unfinished());
        let phone = orphan(&captures, "f.scrawl");
        std::fs::write(phone.join("timeline.json"), "{}").unwrap();

        let now = SystemTime::now();
        assert_eq!(
            pending(&captures, now + SETTLE * 2),
            vec![journaled.clone()]
        );
        let later = now + ORPHAN_SETTLE + Duration::from_secs(1);
        assert_eq!(
            pending(&captures, later),
            vec![lost.clone(), journaled.clone()]
        );
        assert!(owed(&lost) && !owed(&live) && !owed(&built) && !owed(&tried) && !owed(&phone));
        // One another process still records or builds is left to it, however long it has sat.
        let held = |dir: &Path| dir == lost;
        assert_eq!(pending_unless(&captures, later, held), vec![journaled]);
    }

    #[test]
    fn recover_rebuilds_a_bundle_from_its_video_and_audio_alone() {
        let captures = temp_dir("rebuild");
        let dir = orphan(&captures, "lost.scrawl");
        rebuild(&dir, &FAKE).unwrap();
        let bundle = assert_rebuilt(&dir);
        assert!(
            bundle.keyframes.iter().any(|k| k.t >= MOVIE_MS / 2),
            "the scene change gets a keyframe: {:?}",
            bundle.keyframes.iter().map(|k| k.t).collect::<Vec<_>>()
        );
        assert!(bundle.transcript.text.contains("settings are blue"));
        // The audio is 3.1 s, the movie 3 s: it started 100 ms in.
        assert_eq!((bundle.duration_ms, bundle.video_offset_ms), (3_100, 100));
        assert!(
            rebuild(&dir, &FAKE).is_err(),
            "built bundles are left alone"
        );
    }

    #[test]
    fn recover_tries_an_orphan_once_and_retries_only_when_asked() {
        let captures = temp_dir("once");
        let dir = orphan(&captures, "broken.scrawl");
        fn no_probe(_: &Path) -> Result<crate::helper::Probe> {
            anyhow::bail!("unreadable movie")
        }
        let broken = Media {
            probe: no_probe,
            ..FAKE
        };
        assert!(rebuild(&dir, &broken).is_err());
        assert!(dir.join(RECOVERING).exists() && !owed(&dir));
        let later = SystemTime::now() + ORPHAN_SETTLE * 2;
        assert!(pending(&captures, later).is_empty());
        rebuild(&dir, &FAKE).unwrap();
        assert_rebuilt(&dir);
    }

    /// A real movie through the platform's decoder: Media Foundation on Windows, AVFoundation
    /// via `scrawl-helper` on a Mac (with ffmpeg on the PATH to make the movie).
    #[test]
    fn recover_rebuilds_a_real_movie() {
        let captures = temp_dir("real");
        let dir = orphan(&captures, "real.scrawl");
        let frames: Vec<(u64, [u8; 3])> = (0..MOVIE_MS)
            .step_by(100)
            .map(|t| (t, colour_at(t)))
            .collect();
        let video = dir.join(VIDEO);
        let _ = std::fs::remove_file(&video);
        #[cfg(target_os = "windows")]
        crate::win::media::write_test_movie(&video, W, H, &frames).unwrap();
        #[cfg(not(target_os = "windows"))]
        {
            let _ = &frames;
            let made = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i"])
                .arg(format!(
                    "color=c=0xc8c8c8:s={W}x{H}:d=1.5:r=10[a];color=c=0x1e3cdc:s={W}x{H}:d=1.5:r=10[b];[a][b]concat=n=2:v=1"
                ))
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
                .arg(&video)
                .status()
                .is_ok_and(|status| status.success());
            if !made || crate::helper::path().is_err() {
                eprintln!("skipped: needs ffmpeg and scrawl-helper");
                return;
            }
        }
        let media = Media {
            transcribe: fake_transcript,
            ..Media::SYSTEM
        };
        rebuild(&dir, &media).unwrap();
        let bundle = assert_rebuilt(&dir);
        let png = std::fs::read(dir.join(&bundle.keyframes.last().unwrap().file)).unwrap();
        let last = crate::render::decode_png(std::io::Cursor::new(png)).unwrap();
        let i = ((last.height - 4) * last.width + last.width / 2) as usize * 4;
        let (r, b) = (last.rgba[i], last.rgba[i + 2]);
        assert!(
            b > r + 80,
            "the last keyframe shows the blue scene: {r} {b}"
        );
    }
}
