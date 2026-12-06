//! Studio: a capture as a polished video.
//!
//! A recording is a stack of tracks. The raw ones are what happened: the screen (recorded
//! without the pointer when the `studio` experiment is on), the pointer's path and shape
//! (`cursor`), clicks, scrolls, keys, ink and voice. The derived ones are computed from those
//! with the settings: the camera (zooms toward activity, follows the pointer, eases out), the
//! pointer as drawn (smoothed, pinned onto clicks, hidden while resting), and the frame around the
//! picture (padding, rounded corners, shadow, wallpaper).
//!
//! The settings regenerate everything; what the user changes by hand (a zoom moved, resized,
//! deleted or added, the trim) is kept in `studio.json` beside the bundle and survives a change of
//! settings. Rust decides the whole picture (`export::build`), and the helper renders the same
//! plan for the editor's live preview (`scrawl studio`) and for the export.
//!
//! The environment (`environment`) is one more layer: the picture on a device in a lit 3D world
//! with its own camera, in place of the flat frame while it's on. Presets name whole
//! environments, and a description in words changes one (`describe`, else the on-device model).

pub mod cursor;
pub mod describe;
pub mod director;
pub mod editor;
pub mod environment;
pub mod film;
pub mod looks;
pub mod music;
pub mod record;
pub mod sound;
pub mod story;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::export::camera::{Follow, Params, Zoom};

pub const FILE: &str = "studio.json";

const STUDIO_APP_NAME: &str = "Scrawl Studio.app";

/// Where Scrawl Studio is installed: `~/Applications`, else `/Applications`.
pub fn studio_app() -> Option<PathBuf> {
    let home = dirs::home_dir().map(|h| h.join("Applications").join(STUDIO_APP_NAME));
    home.into_iter()
        .chain(std::iter::once(
            PathBuf::from("/Applications").join(STUDIO_APP_NAME),
        ))
        .find(|p| p.join("Contents/Info.plist").is_file())
}

/// Opens Scrawl Studio with `paths` (recordings, clips, pictures, songs, text) in a new film, or
/// on its desk when there are none. From an agent's shell (no terminal) it opens behind the
/// window in front (`helper::windows_behind`).
pub fn open_studio_app(paths: &[PathBuf]) -> anyhow::Result<()> {
    use anyhow::Context;
    let app =
        studio_app().context("Scrawl Studio isn't installed: run ./scripts/install-app.sh")?;
    let mut command = std::process::Command::new("/usr/bin/open");
    if crate::helper::windows_behind() {
        command.arg("-g");
    }
    command.arg("-a").arg(&app).args(paths);
    let status = command.status().context("Could not run open")?;
    anyhow::ensure!(status.success(), "Scrawl Studio did not open ({status})");
    Ok(())
}

/// Whether Scrawl offers to open a capture in Studio: Scrawl Studio is installed, or the `studio`
/// experiment is on (the editor inside Scrawl).
pub fn offered() -> bool {
    recording_for_studio() || studio_app().is_some()
}

/// Whether captures record for Studio: the pointer left out of the video and tracked instead.
pub fn recording_for_studio() -> bool {
    crate::handoff::experiment("studio")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wallpaper {
    #[default]
    Dusk,
    Ocean,
    Mint,
    Graphite,
    Paper,
}

impl Wallpaper {
    pub const ALL: [Self; 5] = [
        Self::Dusk,
        Self::Ocean,
        Self::Mint,
        Self::Graphite,
        Self::Paper,
    ];

    /// The gradient from the top-left corner to the bottom-right one.
    pub fn colors(self) -> [[f32; 3]; 2] {
        let rgb = |hex: u32| {
            [
                ((hex >> 16) & 0xff) as f32 / 255.0,
                ((hex >> 8) & 0xff) as f32 / 255.0,
                (hex & 0xff) as f32 / 255.0,
            ]
        };
        match self {
            Self::Dusk => [rgb(0x2b1b5a), rgb(0xe0705c)],
            Self::Ocean => [rgb(0x0f2f57), rgb(0x2ba6a1)],
            Self::Mint => [rgb(0xbfeedd), rgb(0x5fb6d2)],
            Self::Graphite => [rgb(0x1c1d21), rgb(0x45484f)],
            Self::Paper => [rgb(0xf1ede6), rgb(0xd6d0c4)],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Background {
    /// Space around the picture, as a fraction of the video's short edge; 0 fills the video.
    pub padding: f32,
    /// Corner radius, as a fraction of the short edge.
    pub radius: f32,
    pub shadow: bool,
    pub wallpaper: Wallpaper,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            padding: 0.06,
            radius: 0.014,
            shadow: true,
            wallpaper: Wallpaper::Dusk,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Aspect {
    /// The recording's own shape.
    #[default]
    Source,
    /// 16:9
    Wide,
    /// 9:16
    Vertical,
    /// 1:1
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Output {
    pub aspect: Aspect,
    /// The short edge in pixels: 1080 or 2160.
    pub short_edge: u32,
    pub fps: u32,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            aspect: Aspect::Source,
            short_edge: 1080,
            fps: 60,
        }
    }
}

impl Output {
    /// Output size for a crop of `crop_w × crop_h` pixels with `padding` (a fraction of the
    /// short edge) around the picture: in the recording's own shape, the picture inside the
    /// padding keeps that shape.
    pub fn size_padded(&self, crop_w: f32, crop_h: f32, padding: f32) -> (u32, u32) {
        if self.aspect != Aspect::Source || padding <= 0.001 {
            return self.size(crop_w, crop_h);
        }
        let short = f64::from(self.short_edge.clamp(360, 4320));
        let pad = (f64::from(padding.clamp(0.0, 0.3)) * short).round();
        let even = |v: f64| ((v / 2.0).round() as u32).max(1) * 2;
        let ratio = f64::from(crop_w.max(1.0)) / f64::from(crop_h.max(1.0));
        if ratio >= 1.0 {
            (even((short - 2.0 * pad) * ratio + 2.0 * pad), even(short))
        } else {
            (even(short), even((short - 2.0 * pad) / ratio + 2.0 * pad))
        }
    }

    /// Output size for a 3D scene: the recording's own shape leaves no room for the world
    /// around a device (a phone's would be a tall strip), so "the original" is 16:9 there.
    pub fn scene_size(&self, crop_w: f32, crop_h: f32) -> (u32, u32) {
        let mut wide = *self;
        if wide.aspect == Aspect::Source {
            wide.aspect = Aspect::Wide;
        }
        wide.size(crop_w, crop_h)
    }

    /// Output size for a crop of `crop_w × crop_h` pixels; both even.
    pub fn size(&self, crop_w: f32, crop_h: f32) -> (u32, u32) {
        let short = f64::from(self.short_edge.clamp(360, 4320));
        let even = |v: f64| ((v / 2.0).round() as u32).max(1) * 2;
        let ratio = match self.aspect {
            Aspect::Source => f64::from(crop_w.max(1.0)) / f64::from(crop_h.max(1.0)),
            Aspect::Wide => 16.0 / 9.0,
            Aspect::Vertical => 9.0 / 16.0,
            Aspect::Square => 1.0,
        };
        if ratio >= 1.0 {
            (even(short * ratio), even(short))
        } else {
            (even(short), even(short / ratio))
        }
    }
}

/// Every default Studio applies; the editor's sliders.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Zoom for a click.
    pub zoom: f32,
    /// How long a camera move takes, in seconds.
    pub smoothness: f32,
    pub follow: Follow,
    /// Follow dead zone, as a fraction of the view.
    pub dead_zone: f32,
    /// Seconds the camera moves before the pointer leaves for where it's going, and a zoom
    /// starts before its activity.
    pub anticipation: f32,
    /// Seconds a zoom holds after the last activity.
    pub hold: f32,
    /// Zoom toward clicks, drags and marks on its own.
    pub auto_zoom: bool,
    pub zoom_out_on_scroll: bool,
    pub cursor: cursor::Style,
    pub background: Background,
    /// The world around the picture, in place of `background` while on.
    pub environment: environment::Environment,
    /// Music, sound effects and the voice, mixed into the video's audio while on.
    pub sound: sound::Sound,
    pub output: Output,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            zoom: 1.8,
            smoothness: 0.9,
            follow: Follow::Ahead,
            dead_zone: 0.22,
            anticipation: 0.3,
            hold: 2.5,
            auto_zoom: true,
            zoom_out_on_scroll: true,
            cursor: cursor::Style::default(),
            background: Background::default(),
            environment: environment::Environment::default(),
            sound: sound::Sound::default(),
            output: Output::default(),
        }
    }
}

impl Settings {
    pub fn camera(&self) -> Params {
        Params {
            zoom: self.zoom.clamp(1.0, 5.0),
            hold_ms: (f64::from(self.hold.clamp(0.0, 30.0)) * 1_000.0) as u64,
            duration_s: f64::from(self.smoothness.clamp(0.1, 4.0)),
            follow: self.follow,
            safe: self.dead_zone.clamp(0.0, 0.45),
            lead_ms: (f64::from(self.anticipation.clamp(0.0, 2.0)) * 1_000.0) as u64,
            zoom_out_on_scroll: self.zoom_out_on_scroll,
        }
    }
}

/// A capture's Studio edit, `studio.json` in its bundle.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Doc {
    pub settings: Settings,
    /// Zooms added or changed by hand.
    pub zooms: Vec<Zoom>,
    /// Automatic zooms taken out or replaced by hand, by anchor.
    pub removed: Vec<u64>,
    /// The part of the video kept, video-clock ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim: Option<[u64; 2]>,
    /// Audio files laid on the timeline.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<music::SoundClip>,
    /// A song the music is made like.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<music::Reference>,
    /// The story cut from the recording (Create story); the video plays it in place of the trim.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story: Option<story::Story>,
    /// The person's own sky: an equirectangular .hdr or .exr, used when the world's sky is "own".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_file: Option<PathBuf>,
}

/// A zoom as the timeline shows it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    #[serde(flatten)]
    pub zoom: Zoom,
    /// Added or changed by hand.
    pub manual: bool,
}

fn overlaps(a: &Zoom, b: &Zoom) -> bool {
    a.start < b.end && b.start < a.end
}

/// What the editor asks for.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
    Settings {
        settings: Settings,
    },
    /// Zoom `index` of the timeline as last sent, moved, resized or rescaled.
    Zoom {
        index: usize,
        start: u64,
        end: u64,
        scale: f32,
        #[serde(default)]
        center: Option<[f32; 2]>,
    },
    AddZoom {
        t: u64,
    },
    RemoveZoom {
        index: usize,
    },
    /// Back to what the settings make of it.
    ResetZoom {
        index: usize,
    },
    Trim {
        start: u64,
        end: u64,
    },
    /// A preset's environment (`Flat`: the environment off).
    Preset {
        name: String,
    },
    /// The environment as it is, saved as the person's preset `name`.
    SavePreset {
        name: String,
    },
    DeletePreset {
        name: String,
    },
    /// The environment changed as `text` says.
    Describe {
        text: String,
    },
    /// A sound preset (a style, or the person's; `None`: the recording's own audio).
    SoundPreset {
        name: String,
    },
    SaveSoundPreset {
        name: String,
    },
    DeleteSoundPreset {
        name: String,
    },
    /// The sound changed as `text` says.
    DescribeSound {
        text: String,
    },
    /// A song to make the music like (read on its own thread); none: forget it.
    Reference {
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// The take (of the next few) closest to the reference.
    MatchReference,
    /// A sky of the person's own to light the world with (baked on its own thread); none:
    /// forget it, and paint the sky.
    Sky {
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// An audio file laid on the timeline at `t`.
    AddSound {
        path: PathBuf,
        t: u64,
        #[serde(default)]
        file_ms: u64,
    },
    EditSound {
        index: usize,
        clip: music::SoundClip,
    },
    RemoveSound {
        index: usize,
    },
    /// A story cut from everything recorded (made on its own thread: it reads the video).
    MakeStory,
    /// Back to the whole recording.
    ClearStory,
    ResetAll,
    Undo,
    Redo,
    Export,
}

impl Doc {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::write(dir.join(FILE), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    /// The zooms the video uses: the automatic ones (unless removed or covered by a hand-made
    /// one) and the hand-made ones, by start.
    pub fn timeline(&self, auto: &[Zoom]) -> Vec<Placed> {
        let mut out: Vec<Placed> = self
            .zooms
            .iter()
            .map(|&zoom| Placed { zoom, manual: true })
            .collect();
        if self.settings.auto_zoom {
            out.extend(
                auto.iter()
                    .filter(|z| z.anchor.is_none_or(|a| !self.removed.contains(&a)))
                    .filter(|z| !self.zooms.iter().any(|m| overlaps(m, z)))
                    .map(|&zoom| Placed {
                        zoom,
                        manual: false,
                    }),
            );
        }
        out.sort_by_key(|p| (p.zoom.start, p.zoom.end));
        // A zoom ends where the next begins (the camera moves on to it), so none overlap.
        for i in 1..out.len() {
            let next = out[i].zoom.start;
            let previous = &mut out[i - 1].zoom;
            if previous.end > next {
                previous.end = next.max(previous.start + 1);
            }
        }
        out
    }

    /// Applies an edit made on `timeline` (what the editor was shown). `pointer` says where the
    /// pointer was at a time, for a new zoom. Returns whether anything changed.
    pub fn apply(
        &mut self,
        op: &Op,
        timeline: &[Placed],
        duration_ms: u64,
        pointer: impl Fn(u64) -> Option<[f32; 2]>,
    ) -> bool {
        let before = self.clone();
        match *op {
            Op::Settings { mut settings } => {
                // A new kind of device comes with its own shape (bezel, depth, corners, gloss).
                let kind = settings.environment.device.kind;
                if kind != self.settings.environment.device.kind {
                    settings.environment.set_device(kind);
                }
                self.settings = settings;
            }
            // The editor resolves these into settings (`studio::editor`).
            Op::Preset { .. }
            | Op::SavePreset { .. }
            | Op::DeletePreset { .. }
            | Op::Describe { .. }
            | Op::SoundPreset { .. }
            | Op::SaveSoundPreset { .. }
            | Op::DeleteSoundPreset { .. }
            | Op::DescribeSound { .. }
            | Op::Reference { .. }
            | Op::MatchReference
            | Op::Sky { .. }
            | Op::MakeStory => return false,
            Op::ClearStory => self.story = None,
            Op::AddSound {
                ref path,
                t,
                file_ms,
            } => {
                let name = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.sounds.push(
                    music::SoundClip {
                        path: path.clone(),
                        name,
                        at_ms: t,
                        file_ms,
                        ..Default::default()
                    }
                    .clamped(duration_ms),
                );
            }
            Op::EditSound { index, ref clip } => {
                let Some(slot) = self.sounds.get_mut(index) else {
                    return false;
                };
                let mut clip = music::SoundClip {
                    path: slot.path.clone(),
                    file_ms: slot.file_ms,
                    ..clip.clone()
                };
                // A new speed: as long as the file now plays (unless it loops to a set length).
                if !clip.looped && (clip.rate - slot.rate).abs() > 1e-3 {
                    clip.length_ms = 0;
                }
                *slot = clip.clamped(duration_ms);
            }
            Op::RemoveSound { index } => {
                if index >= self.sounds.len() {
                    return false;
                }
                self.sounds.remove(index);
            }
            Op::Zoom {
                index,
                start,
                end,
                scale,
                center,
            } => {
                let Some(placed) = timeline.get(index) else {
                    return false;
                };
                let end = end.min(duration_ms).max(start + 100);
                let edited = Zoom {
                    start: start.min(duration_ms.saturating_sub(100)),
                    end,
                    scale: scale.clamp(1.0, 5.0),
                    center: center.unwrap_or(placed.zoom.center),
                    anchor: placed.zoom.anchor,
                };
                self.take(placed);
                self.zooms.push(edited);
            }
            Op::AddZoom { t } => {
                let t = t.min(duration_ms.saturating_sub(500));
                self.zooms.push(Zoom {
                    start: t,
                    end: (t + 2_500).min(duration_ms),
                    scale: if self.settings.zoom > 1.05 {
                        self.settings.zoom
                    } else {
                        1.8
                    },
                    center: pointer(t + 300).unwrap_or([0.5, 0.5]),
                    anchor: None,
                });
            }
            Op::RemoveZoom { index } => {
                let Some(placed) = timeline.get(index) else {
                    return false;
                };
                self.take(placed);
            }
            Op::ResetZoom { index } => {
                let Some(placed) = timeline.get(index).filter(|p| p.manual) else {
                    return false;
                };
                if let Some(anchor) = placed.zoom.anchor {
                    self.zooms.retain(|z| z != &placed.zoom);
                    self.removed.retain(|&a| a != anchor);
                }
            }
            Op::Trim { start, end } => {
                let end = end.min(duration_ms);
                let start = start.min(end.saturating_sub(500));
                self.trim = (start > 0 || end < duration_ms).then_some([start, end]);
            }
            Op::ResetAll => *self = Self::default(),
            Op::Undo | Op::Redo | Op::Export => return false,
        }
        self.zooms.sort_by_key(|z| (z.start, z.end));
        *self != before
    }

    /// Takes a zoom off the timeline: a hand-made one is dropped, an automatic one is
    /// remembered as removed.
    fn take(&mut self, placed: &Placed) {
        if placed.manual {
            self.zooms.retain(|z| z != &placed.zoom);
        }
        if let Some(anchor) = placed.zoom.anchor
            && !self.removed.contains(&anchor)
        {
            self.removed.push(anchor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_kind_of_device_comes_with_its_shape() {
        use environment::{DeviceKind, Environment};
        let mut doc = Doc::default();
        let mut settings = doc.settings;
        settings.environment.on = true;
        settings.environment.device.kind = DeviceKind::Phone;
        assert!(doc.apply(&Op::Settings { settings }, &[], 10_000, |_| None));
        let mut phone = Environment::default();
        phone.set_device(DeviceKind::Phone);
        assert_eq!(doc.settings.environment.device, phone.device);
        // The same kind keeps a bezel set by hand.
        let mut settings = doc.settings;
        settings.environment.device.bezel = 0.1;
        doc.apply(&Op::Settings { settings }, &[], 10_000, |_| None);
        assert_eq!(doc.settings.environment.device.bezel, 0.1);
    }

    fn auto(start: u64, anchor: u64) -> Zoom {
        Zoom {
            start,
            end: start + 3_000,
            scale: 1.8,
            center: [0.5, 0.5],
            anchor: Some(anchor),
        }
    }

    #[test]
    fn hand_edits_survive_new_settings() {
        let generated = [auto(1_000, 1_350), auto(8_000, 8_350)];
        let mut doc = Doc::default();
        let timeline = doc.timeline(&generated);
        assert_eq!(timeline.len(), 2);
        assert!(!timeline[0].manual);

        // Move and enlarge the first.
        assert!(doc.apply(
            &Op::Zoom {
                index: 0,
                start: 1_500,
                end: 5_000,
                scale: 2.5,
                center: None
            },
            &timeline,
            20_000,
            |_| None
        ));
        let timeline = doc.timeline(&generated);
        assert_eq!(timeline.len(), 2, "the edit replaces the automatic one");
        assert!(
            timeline
                .windows(2)
                .all(|w| w[0].zoom.end <= w[1].zoom.start)
        );
        assert!(timeline[0].manual && timeline[0].zoom.scale == 2.5);

        // New settings regenerate the automatic zooms; the edit stays.
        let mut settings = doc.settings;
        settings.zoom = 1.4;
        doc.apply(&Op::Settings { settings }, &timeline, 20_000, |_| None);
        let regenerated = [
            Zoom {
                scale: 1.4,
                ..auto(1_000, 1_350)
            },
            Zoom {
                scale: 1.4,
                ..auto(8_000, 8_350)
            },
        ];
        let timeline = doc.timeline(&regenerated);
        assert_eq!(timeline.len(), 2);
        assert_eq!(timeline[0].zoom.scale, 2.5, "hand-made zoom kept");
        assert_eq!(
            timeline[1].zoom.scale, 1.4,
            "automatic one follows the setting"
        );

        // Back to automatic.
        doc.apply(&Op::ResetZoom { index: 0 }, &timeline, 20_000, |_| None);
        let timeline = doc.timeline(&regenerated);
        assert!(timeline.iter().all(|p| !p.manual && p.zoom.scale == 1.4));
    }

    #[test]
    fn removing_and_adding_zooms() {
        let generated = [auto(1_000, 1_350), auto(8_000, 8_350)];
        let mut doc = Doc::default();
        let timeline = doc.timeline(&generated);
        doc.apply(&Op::RemoveZoom { index: 1 }, &timeline, 20_000, |_| None);
        let timeline = doc.timeline(&generated);
        assert_eq!(timeline.len(), 1);
        doc.apply(&Op::AddZoom { t: 12_000 }, &timeline, 20_000, |_| {
            Some([0.3, 0.7])
        });
        let timeline = doc.timeline(&generated);
        assert_eq!(timeline.len(), 2);
        assert!(timeline[1].manual);
        assert_eq!(
            timeline[1].zoom.center,
            [0.3, 0.7],
            "centred on the pointer"
        );
        // A hand-made zoom over an automatic one replaces it.
        doc.apply(&Op::AddZoom { t: 2_000 }, &timeline, 20_000, |_| None);
        let timeline = doc.timeline(&generated);
        assert_eq!(
            timeline.iter().filter(|p| !p.manual).count(),
            0,
            "{timeline:?}"
        );
        // Automatic zooms can be turned off altogether.
        let mut settings = doc.settings;
        settings.auto_zoom = false;
        doc.apply(&Op::Settings { settings }, &timeline, 20_000, |_| None);
        assert!(doc.timeline(&generated).iter().all(|p| p.manual));
    }

    #[test]
    fn trimming_the_whole_video_is_no_trim() {
        let mut doc = Doc::default();
        doc.apply(
            &Op::Trim {
                start: 0,
                end: 9_000,
            },
            &[],
            9_000,
            |_| None,
        );
        assert_eq!(doc.trim, None);
        doc.apply(
            &Op::Trim {
                start: 1_000,
                end: 7_000,
            },
            &[],
            9_000,
            |_| None,
        );
        assert_eq!(doc.trim, Some([1_000, 7_000]));
    }

    #[test]
    fn sounds_laid_on_the_timeline_fit_the_video_and_their_file() {
        let mut doc = Doc::default();
        let add = Op::AddSound {
            path: "/tmp/w.wav".into(),
            t: 8_000,
            file_ms: 3_000,
        };
        assert!(doc.apply(&add, &[], 10_000, |_| None));
        assert_eq!(doc.sounds[0].length_ms, 2_000, "cut at the video's end");
        assert_eq!(doc.sounds[0].name, "w");
        let mut clip = doc.sounds[0].clone();
        clip.at_ms = 1_000;
        clip.rate = 2.0;
        clip.path = "/elsewhere.wav".into();
        assert!(doc.apply(&Op::EditSound { index: 0, clip }, &[], 10_000, |_| None));
        assert_eq!(
            doc.sounds[0].length_ms, 1_500,
            "twice as fast, half as long"
        );
        assert_eq!(doc.sounds[0].path, std::path::PathBuf::from("/tmp/w.wav"));
        let mut clip = doc.sounds[0].clone();
        clip.looped = true;
        clip.length_ms = 6_000;
        doc.apply(&Op::EditSound { index: 0, clip }, &[], 10_000, |_| None);
        assert_eq!(doc.sounds[0].length_ms, 6_000, "looped to fill");
        assert!(!doc.apply(&Op::RemoveSound { index: 3 }, &[], 10_000, |_| None));
        assert!(doc.apply(&Op::RemoveSound { index: 0 }, &[], 10_000, |_| None));
        assert!(doc.sounds.is_empty());
    }

    #[test]
    fn output_sizes_are_even_and_shaped() {
        let mut out = Output::default();
        assert_eq!(out.size(2560.0, 1600.0), (1728, 1080));
        // 65 px of padding at 1080: the 950 px tall picture keeps 16:10.
        assert_eq!(out.size_padded(2560.0, 1600.0, 0.06), (1650, 1080));
        out.aspect = Aspect::Vertical;
        assert_eq!(out.size(2560.0, 1600.0), (1080, 1920));
        out.aspect = Aspect::Wide;
        out.short_edge = 2160;
        assert_eq!(out.size(100.0, 100.0), (3840, 2160));
    }

    #[test]
    fn a_doc_reads_back_with_defaults_for_what_it_lacks() {
        let doc: Doc = serde_json::from_str(r#"{"settings":{"zoom":2.2}}"#).unwrap();
        assert_eq!(doc.settings.zoom, 2.2);
        assert_eq!(doc.settings.hold, 2.5);
        assert!(doc.settings.cursor.show);
    }
}
