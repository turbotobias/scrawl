//! `scrawl export`: a bundle's recording as one shareable `.mp4` (H.264 or HEVC, AAC audio).
//!
//! Rust decides everything about the picture and the helper (`helper/Export.swift`) renders it:
//!
//! - `crop`: the part of the recording kept (`--crop`, default the activity region);
//! - `camera`: with `--zoom`, a camera rectangle per frame from the bundle's events, so the
//!   helper only interpolates and draws;
//! - `ink`: the bundle's strokes, pins, laser and click ripples as a time-stamped vector plan,
//!   drawn in the recording's own clock;
//! - audio: `audio.wav` (or an iPhone movie's own track) trimmed to start where the video does.
//!
//! The helper reads the video with AVAssetReader, composites with Core Image, draws the
//! annotations with Core Graphics into the same pixel buffers, and hardware-encodes with
//! AVAssetWriter. Nothing is decoded into Rust.

pub mod camera;
pub mod crop;
pub mod ink;
pub mod layout;

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::autocrop::Rect;
use crate::model::{InteractionEvent, ScrawlBundle};

#[cfg(test)]
use self::camera::CameraKey;
use self::camera::Focus;
use self::crop::CropArg;

#[derive(Clone, Debug)]
pub struct Options {
    pub out: Option<PathBuf>,
    pub crop: CropArg,
    /// Long edge cap in pixels.
    pub size: u32,
    pub zoom: bool,
    pub ink: bool,
    pub clicks: bool,
    pub hevc: bool,
    pub fps: Option<u32>,
    /// Run the encode at utility priority (the app, so a recording in progress isn't hurt).
    pub background: bool,
    /// A Studio edit: its settings decide the size, camera, pointer, frame and trim instead of
    /// `size`, `zoom` and `fps`.
    pub studio: Option<crate::studio::Doc>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            out: None,
            crop: CropArg::Auto,
            size: crop::DEFAULT_LONG_EDGE,
            zoom: false,
            ink: true,
            clicks: true,
            hevc: false,
            fps: None,
            background: false,
            studio: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_ms: u64,
    pub crop: Rect,
    pub audio: bool,
    pub camera_moves: bool,
    pub bytes: u64,
}

/// Where `~/Movies/Scrawl/<bundle>.mp4` goes for a bundle.
pub fn default_output(bundle_dir: &Path) -> PathBuf {
    let name = bundle_dir
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("scrawl");
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Movies/Scrawl")
        .join(format!("{name}.mp4"))
}

/// What the helper renders: the same for an export and for the Studio editor's preview.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub video: PathBuf,
    pub out: PathBuf,
    pub audio: Option<PathBuf>,
    pub audio_start_ms: u64,
    pub audio_length_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: &'static str,
    pub duration_ms: u64,
    /// The part of the video kept, video-clock ms (`0..duration_ms` untrimmed).
    pub start_ms: u64,
    pub end_ms: u64,
    pub crop: Rect,
    pub camera: Option<Vec<[f64; 5]>>,
    pub ink: ink::InkPlan,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<CursorPlan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<FramePlan>,
    /// The 3D world around the picture (Studio's environment), in place of `frame`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<crate::studio::environment::EnvironmentPlan>,
    /// The story cut (Studio's Create story): the output runs on its clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story: Option<StoryPlan>,
}

/// A story's cut for the helper.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryPlan {
    /// The video's pieces in order, `[from, to, length]` (`studio::story::Segment`).
    pub cut: Vec<[u64; 3]>,
    pub length_ms: u64,
    /// The audio file is the recording's own, so only the pieces played in real time sound,
    /// each at its place in the story. Otherwise it is on the story's clock already (the mix).
    pub audio_cut: bool,
}

/// The drawn pointer (`studio::cursor::frames`).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorPlan {
    pub shapes: Vec<CursorShape>,
    /// `[t, x, y, shape, alpha, scale]`, video clock.
    pub frames: Vec<[f64; 6]>,
    /// Recording pixels per point, to size the shapes.
    pub pt_px: f64,
    /// Times the size it was on screen.
    pub size: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorShape {
    pub file: PathBuf,
    pub size: [f32; 2],
    pub hotspot: [f32; 2],
}

/// The picture inset on a wallpaper, in output pixels.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FramePlan {
    /// `[x, y, w, h]`, top-left origin.
    pub inset: [f64; 4],
    pub radius: f64,
    pub shadow: bool,
    pub colors: [[f32; 3]; 2],
}

/// What the helper's `export` reports when it is done.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Done {
    duration_ms: u64,
    bytes: u64,
}

/// Camera focuses for a bundle, on the video's clock: clicks, drags, drawn marks and laser
/// points. Activity before the video began is dropped.
pub fn focuses(bundle: &ScrawlBundle) -> Vec<Focus> {
    let offset = bundle.video_offset_ms;
    let mut out = Vec::new();
    let mut push = |t0: u64, t1: u64, rect: Rect| {
        if t1 >= offset {
            out.push(Focus {
                t0: t0.saturating_sub(offset),
                t1: t1.saturating_sub(offset),
                rect,
            });
        }
    };
    let bbox = |points: &mut dyn Iterator<Item = [f32; 2]>| -> Option<Rect> {
        points.fold(None, |acc: Option<Rect>, p| {
            Some(acc.map_or([p[0], p[1], p[0], p[1]], |r| {
                [
                    r[0].min(p[0]),
                    r[1].min(p[1]),
                    r[2].max(p[0]),
                    r[3].max(p[1]),
                ]
            }))
        })
    };
    for event in &bundle.events {
        match event {
            InteractionEvent::Click { t, x, y, .. } | InteractionEvent::Point { t, x, y, .. } => {
                push(*t, *t, [*x, *y, *x, *y]);
            }
            InteractionEvent::Drag {
                t,
                t1,
                x0,
                y0,
                x1,
                y1,
                path,
                ..
            } => {
                let mut points = [[*x0, *y0], [*x1, *y1]]
                    .into_iter()
                    .chain(path.iter().copied());
                if let Some(rect) = bbox(&mut points) {
                    push(*t, *t1, rect);
                }
            }
            _ => {}
        }
    }
    for stroke in &bundle.strokes {
        let mut points = stroke.normalized_points().into_iter();
        if let Some(rect) = bbox(&mut points) {
            push(stroke.t0, stroke.t1, rect);
        }
    }
    out
}

/// The cursor path on the video's clock: the Studio track when there is one (60 Hz), else the
/// bundle's log.
fn cursor_path(
    bundle: &ScrawlBundle,
    track: Option<&crate::studio::cursor::Track>,
) -> Vec<(u64, f32, f32)> {
    let offset = bundle.video_offset_ms;
    match track {
        Some(track) => track
            .samples
            .iter()
            .filter(|s| s.0 >= offset)
            .map(|s| (s.0 - offset, s.1, s.2))
            .collect(),
        None => bundle
            .cursor
            .iter()
            .filter(|c| c.0 >= offset)
            .map(|c| (c.0 - offset, c.1, c.2))
            .collect(),
    }
}

/// Clicks on the video's clock.
fn clicks(bundle: &ScrawlBundle) -> Vec<(u64, f32, f32)> {
    let offset = bundle.video_offset_ms;
    bundle
        .events
        .iter()
        .filter_map(|e| match e {
            InteractionEvent::Click { t, x, y, .. } if *t >= offset => Some((*t - offset, *x, *y)),
            _ => None,
        })
        .collect()
}

/// Scrolls on the video's clock.
fn scrolls(bundle: &ScrawlBundle) -> Vec<u64> {
    let offset = bundle.video_offset_ms;
    bundle
        .events
        .iter()
        .filter_map(|e| match e {
            InteractionEvent::Scroll { t, .. } if *t >= offset => Some(*t - offset),
            _ => None,
        })
        .collect()
}

/// The camera path for `bundle` inside `crop`, as `[t, x0, y0, x1, y1]` rows.
#[cfg(test)]
pub fn camera_rows(
    bundle: &ScrawlBundle,
    crop: Rect,
    video_px: (u32, u32),
    duration_ms: u64,
) -> Vec<CameraKey> {
    let focuses = focuses(bundle);
    let cursor = cursor_path(bundle, None);
    camera::plan(&camera::Input {
        duration_ms,
        crop,
        aspect: video_px.0 as f32 / video_px.1.max(1) as f32,
        out_aspect: None,
        focuses: &focuses,
        cursor: &cursor,
        scrolls: &[],
        layout: None,
    })
}

/// A bundle's recording, read once: what every plan for it starts from.
pub struct Source {
    pub dir: PathBuf,
    pub video: PathBuf,
    pub probe: crate::helper::Probe,
    pub video_px: (u32, u32),
    /// The audio file, where in it the video starts, and how much of it lines up.
    audio: Option<(PathBuf, u64, u64)>,
    pub track: Option<crate::studio::cursor::Track>,
    /// What's on screen, read on first use (`layout.json`).
    layout: std::sync::OnceLock<Option<layout::Layout>>,
    /// The layout is being read elsewhere (`settle_layout`): plans go without it until then.
    pub defer_layout: bool,
}

impl Source {
    /// The recording's layout: saved in the bundle, or read from the video now and saved.
    pub fn layout(&self) -> Option<&layout::Layout> {
        if self.defer_layout {
            return self.layout.get().and_then(Option::as_ref);
        }
        self.layout
            .get_or_init(|| {
                layout::Layout::load(&self.dir).or_else(|| {
                    layout::Layout::read(&self.dir, &self.video, self.probe.duration_ms)
                        .map_err(|error| {
                            crate::capture::scrawl_log(format!(
                                "Studio layout: could not read the video: {error:#}"
                            ));
                        })
                        .ok()
                })
            })
            .as_ref()
    }

    /// The layout read elsewhere, for a source that deferred it.
    pub fn settle_layout(&self, layout: Option<layout::Layout>) {
        let _ = self.layout.set(layout);
    }

    /// Whether plans are still going without a layout that's being read.
    pub fn reading_layout(&self) -> bool {
        self.defer_layout && self.layout.get().is_none()
    }

    pub fn open(dir: &Path, bundle: &ScrawlBundle) -> Result<Self> {
        let video = match &bundle.video {
            Some(name) => dir.join(name),
            None => dir.join("recording.mp4"),
        };
        if !video.is_file() {
            bail!(
                "{}",
                crate::retention::missing_media_reason(dir)
                    .unwrap_or_else(|| format!("This bundle has no video ({})", video.display()))
            );
        }
        let probe = crate::helper::probe(&video).context("Could not read the recording's video")?;
        ensure!(
            probe.width > 0 && probe.height > 0 && probe.duration_ms > 0,
            "The recording has no video"
        );
        // The audio: an iPhone movie's own track (full quality, on the movie's clock), else
        // `audio.wav`, which Scrawl records from the bundle's start, `video_offset_ms` before
        // the video's.
        let wav = bundle
            .audio
            .as_ref()
            .map(|name| dir.join(name))
            .filter(|p| p.is_file());
        let audio = if bundle.source.as_deref() == Some("iphone") && probe.audio_tracks > 0 {
            Some((video.clone(), 0, probe.duration_ms))
        } else if let Some(wav) = wav {
            let wav_ms = wav_duration_ms(&wav)?;
            crop::audio_window(bundle.video_offset_ms, probe.duration_ms, wav_ms)
                .map(|(start, length)| (wav, start, length))
        } else {
            None
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            video_px: (probe.width, probe.height),
            video,
            probe,
            audio,
            track: crate::studio::cursor::Track::load(dir),
            layout: std::sync::OnceLock::new(),
            defer_layout: false,
        })
    }
}

/// A plan and what it was built from.
pub struct Built {
    pub plan: Plan,
    pub crop: Rect,
    pub camera_moves: bool,
    /// The zooms a Studio plan uses, as its timeline shows them.
    pub zooms: Vec<crate::studio::Placed>,
    /// Studio's sound, when on: the plan's audio is its render (`render_sound`).
    pub sound: Option<crate::studio::music::SoundPlan>,
}

/// The music and sounds Studio writes for this video, when its sound is on (or a sound was
/// laid on the timeline).
fn sound_plan(
    source: &Source,
    bundle: &ScrawlBundle,
    doc: &crate::studio::Doc,
    zooms: &[crate::studio::Placed],
    (start_ms, end_ms): (u64, u64),
) -> Option<crate::studio::music::SoundPlan> {
    use crate::studio::music::{Event, Input, compose};
    let sound = &doc.settings.sound;
    if !sound.on && doc.sounds.is_empty() {
        return None;
    }
    let offset = bundle.video_offset_ms;
    let video = |t: u64| t.checked_sub(offset);
    // With a story everything is on its clock; what it leaves out makes no sound.
    let story = doc.story.as_ref().filter(|s| !s.segments.is_empty());
    let at = |t: u64| match story {
        Some(story) => story.to_story(t as f64).map(|s| s.round() as u64),
        None => Some(t),
    };
    let span = |(a, b): (u64, u64)| match story {
        Some(story) => {
            let (a, b) = (
                story.to_story_near(a as f64).round() as u64,
                story.to_story_near(b as f64).round() as u64,
            );
            (b > a).then_some((a, b))
        }
        None => Some((a, b)),
    };
    let events = bundle
        .events
        .iter()
        .filter_map(|e| match e {
            InteractionEvent::Click { t, .. } => Some((*t, Event::Click)),
            InteractionEvent::Key { t, .. } => Some((*t, Event::Key)),
            InteractionEvent::Drag { t, .. } => Some((*t, Event::Drag)),
            InteractionEvent::Scroll { t, .. } => Some((*t, Event::Scroll)),
            _ => None,
        })
        .filter_map(|(t, e)| at(video(t)?).map(|t| (t, e)))
        .collect();
    let strokes = bundle
        .strokes
        .iter()
        .filter_map(|s| span((video(s.t0)?, video(s.t1.max(s.t0))?)))
        .collect();
    let speech = bundle
        .transcript
        .segments
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .filter_map(|s| span((s.t0.saturating_sub(offset), video(s.t1)?)))
        .collect();
    let (length_ms, start_ms, end_ms) = match story {
        Some(story) => (story.length_ms(), 0, story.length_ms()),
        None => (source.probe.duration_ms, start_ms, end_ms),
    };
    let input = Input {
        sound,
        length_ms,
        start_ms,
        end_ms,
        zooms: zooms
            .iter()
            .filter_map(|p| span((p.zoom.start, p.zoom.end)))
            .collect(),
        events,
        strokes,
        speech,
        move_ms: (f64::from(doc.settings.smoothness.clamp(0.1, 4.0)) * 1_000.0) as u64,
        reference: doc.reference.as_ref().map(|r| &r.analysis),
        clips: &doc.sounds,
        voice: source.audio.clone(),
        voice_cut: story.map(crate::studio::story::Story::voiced),
        accent: story
            .and_then(|s| s.beat(crate::studio::story::BeatKind::Break))
            .map(|b| b.from_ms),
    };
    Some(compose(&input))
}

/// Renders `plan` to its mix (`SoundPlan::mix_path`) unless it already is; returns the analysis
/// of its music when `analyze`.
pub fn render_sound(
    plan: &crate::studio::music::SoundPlan,
    analyze: bool,
) -> Result<Option<crate::studio::music::Analysis>> {
    let out = plan.mix_path();
    if out.is_file() && !analyze {
        return Ok(None);
    }
    let dir = out.parent().context("No folder for the sound")?;
    std::fs::create_dir_all(dir)?;
    // Its own partial file: the editor and an export may render the same plan at once.
    let partial = out.with_extension(format!("{}.partial", crate::make_bundle_id()));
    let analysis = crate::helper::render_sound(plan, &partial, analyze)?;
    std::fs::rename(&partial, &out)?;
    // Keep the last few renders (the preview's and the export's), not every slider step's.
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .filter(|(_, p)| p.extension().is_some_and(|x| x == "wav"))
            .collect();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        // Partial files a render left when it was stopped.
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let stale = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 900));
                if stale && e.file_name().to_string_lossy().contains(".partial") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        for (_, path) in files.into_iter().skip(24) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(analysis)
}

/// Decides the whole picture for `source` with `options`, writing to `out`.
pub fn build(
    source: &Source,
    bundle: &ScrawlBundle,
    options: &Options,
    out: &Path,
) -> Result<Built> {
    let video_px = source.video_px;
    let duration_ms = source.probe.duration_ms;
    let crop = crop::resolve(options.crop, bundle, video_px)?;
    let crop_px = (
        (crop[2] - crop[0]) * video_px.0 as f32,
        (crop[3] - crop[1]) * video_px.1 as f32,
    );
    let nominal = if source.probe.fps > 0.0 {
        source.probe.fps
    } else {
        30.0
    };
    let studio = options.studio.as_ref();
    let story = studio
        .and_then(|doc| doc.story.as_ref())
        .filter(|s| !s.segments.is_empty());
    let environment = studio
        .map(|doc| doc.settings.environment)
        .filter(|env| env.on);
    let (width, height) = match studio {
        Some(doc) if environment.is_some() => doc.settings.output.scene_size(crop_px.0, crop_px.1),
        Some(doc) => {
            doc.settings
                .output
                .size_padded(crop_px.0, crop_px.1, doc.settings.background.padding)
        }
        None => crop::output_size(crop_px, options.size)?,
    };
    let fps = match (studio, options.fps) {
        (_, Some(fps)) => crop::validate_fps(fps)?,
        (Some(doc), None) => crop::validate_fps(if doc.settings.output.fps >= 45 {
            60
        } else {
            30
        })?,
        (None, None) if nominal >= 45.0 => 60,
        (None, None) => 30,
    };
    let (start_ms, end_ms) = studio
        .and_then(|doc| doc.trim)
        .map_or((0, duration_ms), |[a, b]| {
            let b = b.min(duration_ms);
            (a.min(b.saturating_sub(100)), b)
        });

    // The picture inset on its wallpaper (unless it's in an environment).
    let frame = studio
        .filter(|_| environment.is_none())
        .map(|doc| doc.settings.background)
        .filter(|b| b.padding > 0.001)
        .map(|b| {
            let short = f64::from(width.min(height));
            let pad = (f64::from(b.padding.clamp(0.0, 0.3)) * short).round();
            FramePlan {
                inset: [
                    pad,
                    pad,
                    f64::from(width) - 2.0 * pad,
                    f64::from(height) - 2.0 * pad,
                ],
                radius: (f64::from(b.radius.clamp(0.0, 0.1)) * short).round(),
                shadow: b.shadow,
                colors: b.wallpaper.colors(),
            }
        });
    // In an environment the picture is the screen's texture: the crop's shape.
    let environment_picture = environment.map(|env| {
        crate::studio::environment::picture_size(crop_px, (width, height), env.camera.zooms)
    });
    let picture = match (environment_picture, frame.as_ref()) {
        (Some([w, h]), _) => (f64::from(w), f64::from(h)),
        (None, Some(f)) => (f.inset[2], f.inset[3]),
        (None, None) => (f64::from(width), f64::from(height)),
    };

    let track = studio.and(source.track.as_ref());
    let focuses = focuses(bundle);
    let cursor = cursor_path(bundle, source.track.as_ref());
    let scrolls = scrolls(bundle);
    let input = camera::Input {
        duration_ms,
        crop,
        aspect: video_px.0 as f32 / video_px.1.max(1) as f32,
        out_aspect: studio.map(|_| (picture.0 / picture.1.max(1.0)) as f32),
        focuses: &focuses,
        cursor: &cursor,
        scrolls: &scrolls,
        layout: studio
            .filter(|doc| doc.settings.follow == camera::Follow::Ahead)
            .and_then(|_| source.layout()),
    };
    let (keys, zooms) = match studio {
        Some(doc) => {
            let params = doc.settings.camera();
            let auto = camera::auto_zooms(&input, &params);
            let mut placed = doc.timeline(&auto);
            // A story keeps its zooms for the break: the line stays steady.
            if let Some(story) = story {
                let [a, b] = story.break_video;
                placed.retain(|p| p.zoom.start < b && p.zoom.end > a);
            }
            let zooms: Vec<camera::Zoom> = placed.iter().map(|p| p.zoom).collect();
            (Some(camera::plan_with(&input, &params, &zooms)), placed)
        }
        None if options.zoom => (Some(camera::plan(&input)), Vec::new()),
        None => (None, Vec::new()),
    };
    // Each zoom shared with the 3D camera, which flies in for its part.
    let mut keys = keys;
    let deep_zooms = match (environment, keys.as_mut()) {
        (Some(env), Some(keys)) => {
            crate::studio::environment::split_zooms(keys, crop, env.camera.zooms)
        }
        _ => Vec::new(),
    };
    let camera_moves = keys
        .as_ref()
        .is_some_and(|keys| keys.iter().any(|k| k.rect != crop));
    let camera = keys
        .filter(|_| camera_moves || studio.is_some())
        .map(|keys| {
            keys.iter()
                .map(|k| {
                    [
                        (k.t_ms * 10.0).round() / 10.0,
                        k.rect[0] as f64,
                        k.rect[1] as f64,
                        k.rect[2] as f64,
                        k.rect[3] as f64,
                    ]
                })
                .collect()
        });

    let cursor = studio.zip(track).and_then(|(doc, track)| {
        let style = doc.settings.cursor;
        let frames = crate::studio::cursor::frames(
            track,
            &clicks(bundle),
            &style,
            bundle.video_offset_ms,
            duration_ms,
        );
        (!frames.is_empty() && track.frame[0] > 0.0).then(|| CursorPlan {
            shapes: track
                .shapes
                .iter()
                .map(|s| CursorShape {
                    file: source.dir.join(&s.file),
                    size: s.size,
                    hotspot: s.hotspot,
                })
                .collect(),
            frames,
            pt_px: f64::from(video_px.0) / f64::from(track.frame[0]),
            size: f64::from(style.size.clamp(0.3, 4.0)),
        })
    });

    let layers = ink::Layers {
        ink: options.ink,
        clicks: options.clicks,
    };
    let ink = ink::plan(bundle, video_px, layers);
    let sound = studio.and_then(|doc| sound_plan(source, bundle, doc, &zooms, (start_ms, end_ms)));
    let (audio, audio_start, audio_length) = match (&sound, &source.audio) {
        (Some(sound), _) if story.is_some() => (
            Some(sound.mix_path()),
            0,
            story.map_or(0, |s| s.length_ms()),
        ),
        (Some(sound), _) => (Some(sound.mix_path()), start_ms, end_ms - start_ms),
        // Cut by the helper: from where video 0 is in the file, as long as it lasts.
        (None, Some((path, start, length))) if story.is_some() => {
            (Some(path.clone()), *start, *length)
        }
        (None, Some((path, start, length))) => {
            let kept = (*length).min(end_ms).saturating_sub(start_ms);
            if kept > 0 {
                (Some(path.clone()), start + start_ms, kept)
            } else {
                (None, 0, 0)
            }
        }
        (None, None) => (None, 0, 0),
    };
    // The photographed sky and scanned surface it names: fetched first for an export (a
    // preview never waits on the network: it paints them until they are here).
    let looks = match (environment, studio) {
        (Some(env), Some(doc)) => {
            if !out.as_os_str().is_empty() {
                for warning in crate::studio::looks::ensure(&env.world) {
                    crate::capture::scrawl_log(warning);
                }
            }
            crate::studio::looks::find(&env.world, doc.sky_file.as_deref())
        }
        _ => crate::studio::environment::Looks::default(),
    };
    let environment = environment.zip(environment_picture).map(|(env, picture)| {
        let aspect = width as f32 / height.max(1) as f32;
        match story {
            // On the story's clock, moved by its shape.
            Some(story) => crate::studio::environment::plan(
                &env,
                picture,
                aspect,
                0,
                story.length_ms(),
                &|t| crate::studio::environment::zoom_between(&deep_zooms, story.to_video(t)),
                Some(&|t| story.camera_shape(t)),
                &looks,
            ),
            None => crate::studio::environment::plan(
                &env,
                picture,
                aspect,
                start_ms,
                end_ms,
                &|t| crate::studio::environment::zoom_between(&deep_zooms, t),
                None,
                &looks,
            ),
        }
    });
    let story_plan = story.map(|story| StoryPlan {
        cut: story.rows(),
        length_ms: story.length_ms(),
        audio_cut: sound.is_none(),
    });
    Ok(Built {
        plan: Plan {
            video: source.video.clone(),
            out: out.to_path_buf(),
            audio,
            audio_start_ms: audio_start,
            audio_length_ms: audio_length,
            width,
            height,
            fps,
            codec: if options.hevc { "hevc" } else { "h264" },
            duration_ms,
            start_ms,
            end_ms,
            crop,
            camera,
            ink,
            cursor,
            frame,
            environment,
            story: story_plan,
        },
        crop,
        camera_moves,
        zooms,
        sound,
    })
}

/// Exports `bundle` (in `dir`), reporting progress `0.0..=1.0`.
pub fn export(
    dir: &Path,
    bundle: &ScrawlBundle,
    options: &Options,
    progress: &mut dyn FnMut(f32),
) -> Result<Exported> {
    let source = Source::open(dir, bundle)?;
    let out = options.out.clone().unwrap_or_else(|| default_output(dir));
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Could not create {}", parent.display()))?;
    }
    let partial = out.with_extension("partial.mp4");
    let built = build(&source, bundle, options, &partial)?;
    if let Some(sound) = &built.sound {
        progress(0.0);
        render_sound(sound, false).context("Could not render the sound")?;
    }
    let plan_path =
        std::env::temp_dir().join(format!("scrawl-export-{}.json", crate::make_bundle_id()));
    std::fs::write(&plan_path, serde_json::to_vec(&built.plan)?)?;
    let result = run_helper(&plan_path, options.background, progress);
    let _ = std::fs::remove_file(&plan_path);
    let done = match result {
        Ok(done) => done,
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
    };
    std::fs::rename(&partial, &out)
        .with_context(|| format!("Could not write {}", out.display()))?;
    progress(1.0);
    Ok(Exported {
        path: out,
        width: built.plan.width,
        height: built.plan.height,
        fps: built.plan.fps,
        duration_ms: done.duration_ms,
        crop: built.crop,
        audio: built.plan.audio.is_some(),
        camera_moves: built.camera_moves,
        bytes: done.bytes,
    })
}

/// The finished frame at `at_ms` (video clock, or story time with a story; the start when
/// absent) as a PNG: what the export shows then, environment and all.
pub fn still(
    dir: &Path,
    bundle: &ScrawlBundle,
    options: &Options,
    at_ms: Option<u64>,
    png: &Path,
) -> Result<()> {
    let source = Source::open(dir, bundle)?;
    let built = build(&source, bundle, options, png)?;
    // A story's still is at story time.
    let at = at_ms.unwrap_or(if built.plan.story.is_some() {
        0
    } else {
        built.plan.start_ms
    });
    let plan_path =
        std::env::temp_dir().join(format!("scrawl-still-{}.json", crate::make_bundle_id()));
    std::fs::write(&plan_path, serde_json::to_vec(&built.plan)?)?;
    let at = at.to_string();
    let result: Result<serde_json::Value> = crate::helper::run_json(
        &[
            std::ffi::OsStr::new("still"),
            plan_path.as_os_str(),
            std::ffi::OsStr::new("--at"),
            std::ffi::OsStr::new(&at),
            std::ffi::OsStr::new("--out"),
            png.as_os_str(),
        ],
        std::time::Duration::from_secs(90),
    );
    let _ = std::fs::remove_file(&plan_path);
    result.map(|_| ())
}

fn wav_duration_ms(path: &Path) -> Result<u64> {
    let reader = hound::WavReader::open(path)
        .with_context(|| format!("Could not read {}", path.display()))?;
    let spec = reader.spec();
    ensure!(
        spec.sample_rate > 0 && spec.channels > 0,
        "Invalid audio file"
    );
    Ok(u64::from(reader.duration()) * 1_000 / u64::from(spec.sample_rate))
}

/// Runs `scrawl-helper export PLAN`, reading its JSON lines: `{"progress": f}` and a final
/// `{"done": {...}}`.
/// Runs a helper render (`export`, `film`) of `plan`, reporting its progress.
pub fn run_render(command: &str, plan: &Path, background: bool, progress: &mut dyn FnMut(f32)) -> Result<()> {
    run_helper_command(command, plan, background, progress).map(|_| ())
}

fn run_helper(plan: &Path, background: bool, progress: &mut dyn FnMut(f32)) -> Result<Done> {
    run_helper_command("export", plan, background, progress)
}

fn run_helper_command(
    name: &str,
    plan: &Path,
    background: bool,
    progress: &mut dyn FnMut(f32),
) -> Result<Done> {
    let helper = crate::helper::path()?;
    let mut command = if background {
        let mut c = Command::new("/usr/sbin/taskpolicy");
        c.args(["-c", "utility"]).arg(&helper);
        c
    } else {
        Command::new(&helper)
    };
    let mut child = command
        .arg(name)
        .arg(plan)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start scrawl-helper")?;
    let stdout = child.stdout.take().context("No helper stdout")?;
    let mut stderr = child.stderr.take().context("No helper stderr")?;
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut done = None;
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if let Some(fraction) = value.get("progress").and_then(serde_json::Value::as_f64) {
            progress(fraction as f32);
        } else if let Some(summary) = value.get("done") {
            done = serde_json::from_value::<Done>(summary.clone()).ok();
        }
    }
    let status = child.wait()?;
    let message = errors.join().unwrap_or_default();
    if !status.success() {
        bail!("{}", message.trim());
    }
    done.context("scrawl-helper finished without a result")
}

/// What `scrawl export` prints.
pub fn describe(exported: &Exported) -> String {
    format!(
        "{} · {}×{} @ {} fps · {} · {:.1} MB{}{}",
        exported.path.display(),
        exported.width,
        exported.height,
        exported.fps,
        crate::model::format_clock(exported.duration_ms),
        exported.bytes as f64 / 1_048_576.0,
        if exported.audio {
            " · audio"
        } else {
            " · no audio"
        },
        if exported.camera_moves {
            " · auto-zoom"
        } else {
            ""
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> ScrawlBundle {
        serde_json::from_value(serde_json::json!({
            "version": 1, "id": "t", "createdAtMs": 0, "durationMs": 20_000,
            "target": {"mode": "display", "displayId": 0,
                "frame": {"x": 0.0, "y": 0.0, "width": 2560.0, "height": 1440.0, "scale": 2.0}},
            "transcript": {"source": "test", "text": "", "segments": []},
            "strokes": [{"t0": 4000, "t1": 4300, "fw": 2560, "fh": 1440,
                "pts": [2000, 3000, 0, 2600, 3400, 300]}],
            "marks": [], "keyframes": [], "contactSheet": "c.png", "videoOffsetMs": 100,
            "events": [
                {"kind": "click", "t": 50, "x": 0.1, "y": 0.1},
                {"kind": "click", "t": 2100, "x": 0.5, "y": 0.5},
                {"kind": "drag", "t": 8000, "t1": 8500, "x0": 0.7, "y0": 0.6, "x1": 0.75, "y1": 0.65},
                {"kind": "scroll", "t": 9000, "x": 0.1, "y": 0.1, "dx": 0.0, "dy": 3.0}
            ],
            "cursor": [[50, 0.1, 0.1], [2100, 0.5, 0.5]]
        }))
        .unwrap()
    }

    #[test]
    fn camera_focuses_are_on_the_video_clock_and_skip_what_came_before_it() {
        let f = focuses(&bundle());
        assert_eq!(
            f.len(),
            3,
            "click, drag, stroke; the early click and scroll don't count"
        );
        assert_eq!((f[0].t0, f[0].rect), (2_000, [0.5, 0.5, 0.5, 0.5]));
        assert_eq!((f[1].t0, f[1].t1), (7_900, 8_400));
        assert_eq!(f[1].rect, [0.7, 0.6, 0.75, 0.65]);
        assert_eq!(f[2].t0, 3_900);
        assert!((f[2].rect[0] - 0.2).abs() < 1e-6 && (f[2].rect[3] - 0.34).abs() < 1e-6);
    }

    #[test]
    fn the_camera_path_for_a_bundle_zooms_toward_its_activity() {
        let b = bundle();
        let keys = camera_rows(&b, [0.0, 0.0, 1.0, 1.0], (2560, 1440), 15_000);
        assert!(keys.iter().any(|k| k.rect[2] - k.rect[0] < 0.6), "zooms in");
        assert_eq!(keys.last().unwrap().rect, [0.0, 0.0, 1.0, 1.0], "ends wide");
    }

    #[test]
    fn default_output_lands_in_movies_scrawl() {
        let path = default_output(Path::new("/x/scrawl-17-9.scrawl"));
        assert!(
            path.ends_with("Movies/Scrawl/scrawl-17-9.mp4"),
            "{}",
            path.display()
        );
    }
}
