//! The composer: music written for one video.
//!
//! `compose` lays bars over the kept part of the video, groups them into phrases and gives each
//! a level (how many parts play), so that the music builds into the video's big moments (a zoom,
//! a drawing) and drops on them, eases off where nothing happens, and yields its melody to the
//! voice. Harmony comes from the style's progressions (or a reference song's), voiced so chords
//! move smoothly; bass, comping, arpeggios, pads and drums come from the style's patterns (or
//! the reference's groove). The result, a `SoundPlan`, is every note, drum hit, sound effect and
//! mix setting with times on the video clock: `scrawl-helper sound` renders it to one WAV.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::sound::{
    ArpPatch, BassPatch, ChordsPatch, Ending, Key, Kit, LeadPatch, Mode, PadPatch, Sound, Style,
};

// MARK: - Randomness

/// splitmix64: the same seed, the same music.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64, stream: u64) -> Self {
        let mut r = Self(
            seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ stream.wrapping_mul(0xD1B5_4A32_D192_ED03),
        );
        r.next();
        r
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0..1.
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }

    pub fn index(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.index(items.len())]
    }
}

// MARK: - A reference song, as `scrawl-helper analyze-song` reads it

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Chord {
    /// Pitch class of the root, C = 0.
    pub root: u8,
    pub minor: bool,
}

impl Chord {
    pub fn name(self) -> String {
        format!(
            "{}{}",
            Key::from_pitch(self.root).name(),
            if self.minor { "m" } else { "" }
        )
    }
}

/// What a song is like: tempo, key, harmony, groove, energy and tone. Never its melody.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Analysis {
    pub duration_ms: f64,
    pub tempo: f32,
    pub tempo_confidence: f32,
    /// Where the first downbeat is, ms.
    pub first_beat_ms: f64,
    pub key: u8,
    pub minor: bool,
    pub key_confidence: f32,
    /// One per bar.
    pub chords: Vec<Chord>,
    /// The progression the song comes back to most (2 to 8 bars).
    pub progression: Vec<Chord>,
    /// How likely each 16th of a bar has a kick, a snare, a hi-hat, a bass note (0..1).
    pub kick: Vec<f32>,
    pub snare: Vec<f32>,
    pub hat: Vec<f32>,
    pub bass: Vec<f32>,
    /// 0 straight .. 1 triplet.
    pub swing: f32,
    /// Loudness per bar, 0..1 of the loudest.
    pub energy: Vec<f32>,
    /// Spectral centroid, Hz.
    pub brightness: f32,
    pub loudness: f32,
    /// Onsets per beat.
    pub density: f32,
}

impl Analysis {
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{:.0} BPM", self.tempo)];
        parts.push(format!(
            "{} {}",
            Key::from_pitch(self.key).name(),
            if self.minor { "minor" } else { "major" }
        ));
        if !self.progression.is_empty() {
            parts.push(
                self.progression
                    .iter()
                    .map(|c| c.name())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        parts.join(" · ")
    }

    fn has_groove(&self) -> bool {
        self.kick.len() == 16 && self.snare.len() == 16 && self.hat.len() == 16
    }
}

/// A song chosen to make music like.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reference {
    pub path: PathBuf,
    pub name: String,
    pub analysis: Analysis,
}

/// How close one analysis is to another, 0..1 overall and by part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Match {
    pub score: f32,
    pub tempo: f32,
    pub key: f32,
    pub harmony: f32,
    pub groove: f32,
    pub tone: f32,
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na < 1e-6 || nb < 1e-6 {
        return if na < 1e-6 && nb < 1e-6 { 1.0 } else { 0.0 };
    }
    (dot / (na * nb)).clamp(0.0, 1.0)
}

/// How much `made` (the rendered music, analysed) is like `wanted` (the reference).
pub fn compare(made: &Analysis, wanted: &Analysis) -> Match {
    let tempo = if made.tempo > 0.0 && wanted.tempo > 0.0 {
        [1.0_f32, 2.0, 0.5]
            .iter()
            .map(|k| {
                let ratio = (made.tempo * k / wanted.tempo).ln().abs();
                (1.0 - ratio / 0.08).max(0.0) * if *k == 1.0 { 1.0 } else { 0.8 }
            })
            .fold(0.0, f32::max)
    } else {
        0.0
    };
    let key = {
        let distance = (i32::from(made.key) - i32::from(wanted.key)).rem_euclid(12);
        if distance == 0 && made.minor == wanted.minor {
            1.0
        } else if made.minor != wanted.minor
            && ((made.minor && distance == 9) || (!made.minor && distance == 3))
        {
            0.8
        } else if distance == 7 || distance == 5 {
            0.4
        } else {
            0.0
        }
    };
    let harmony = if wanted.progression.is_empty() || made.chords.is_empty() {
        0.5
    } else {
        // Each bar's root against the reference's progression, transposed to the made key,
        // at the best alignment.
        let shift = (i32::from(made.key) - i32::from(wanted.key)).rem_euclid(12) as u8;
        let wanted: Vec<Chord> = wanted
            .progression
            .iter()
            .map(|c| Chord {
                root: (c.root + shift) % 12,
                minor: c.minor,
            })
            .collect();
        (0..wanted.len())
            .map(|offset| {
                let hits = made
                    .chords
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| {
                        let w = wanted[(i + offset) % wanted.len()];
                        c.root == w.root
                    })
                    .count();
                hits as f32 / made.chords.len() as f32
            })
            .fold(0.0, f32::max)
    };
    let groove = if made.has_groove() && wanted.has_groove() {
        (cosine(&made.kick, &wanted.kick)
            + cosine(&made.snare, &wanted.snare)
            + cosine(&made.hat, &wanted.hat))
            / 3.0
    } else {
        0.5
    };
    let tone = if made.brightness > 0.0 && wanted.brightness > 0.0 {
        let b = (1.0 - (made.brightness / wanted.brightness).ln().abs() / 0.7).max(0.0);
        let s = 1.0 - (made.swing - wanted.swing).abs().min(1.0);
        0.6 * b + 0.4 * s
    } else {
        0.5
    };
    let score = 0.25 * tempo + 0.2 * key + 0.25 * harmony + 0.2 * groove + 0.1 * tone;
    Match {
        score,
        tempo,
        key,
        harmony,
        groove,
        tone,
    }
}

// MARK: - Sounds added by hand

/// An audio file laid on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SoundClip {
    pub path: PathBuf,
    pub name: String,
    /// Where it starts, video clock.
    pub at_ms: u64,
    /// Where in the file it starts.
    pub from_ms: u64,
    /// How long it plays (looped to fill when `looped`).
    pub length_ms: u64,
    /// The file's own length.
    pub file_ms: u64,
    pub gain_db: f32,
    /// Semitones.
    pub pitch: f32,
    /// Speed, 0.25..4 (time stretched, the pitch kept).
    pub rate: f32,
    pub reverse: bool,
    pub looped: bool,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    /// Hz, 0: none.
    pub low_cut: f32,
    pub high_cut: f32,
    pub reverb: f32,
    /// In time with the music: its start snaps to the nearest beat.
    pub on_beat: bool,
}

impl Default for SoundClip {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            name: String::new(),
            at_ms: 0,
            from_ms: 0,
            length_ms: 0,
            file_ms: 0,
            gain_db: 0.0,
            pitch: 0.0,
            rate: 1.0,
            reverse: false,
            looped: false,
            fade_in_ms: 10,
            fade_out_ms: 30,
            low_cut: 0.0,
            high_cut: 0.0,
            reverb: 0.0,
            on_beat: false,
        }
    }
}

impl SoundClip {
    pub fn clamped(mut self, length_ms: u64) -> Self {
        self.rate = if self.rate.is_finite() {
            self.rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.pitch = self.pitch.clamp(-24.0, 24.0);
        self.gain_db = self.gain_db.clamp(-60.0, 12.0);
        self.reverb = self.reverb.clamp(0.0, 1.0);
        self.low_cut = self.low_cut.clamp(0.0, 2_000.0);
        self.high_cut = if self.high_cut > 0.0 {
            self.high_cut.clamp(500.0, 20_000.0)
        } else {
            0.0
        };
        if self.file_ms > 0 {
            self.from_ms = self.from_ms.min(self.file_ms.saturating_sub(10));
        }
        let available = if self.file_ms > 0 && !self.looped {
            ((self.file_ms - self.from_ms) as f32 / self.rate) as u64
        } else {
            u64::MAX
        };
        self.at_ms = self.at_ms.min(length_ms.saturating_sub(10));
        let room = length_ms - self.at_ms;
        let wanted = if self.length_ms == 0 {
            available
        } else {
            self.length_ms
        };
        self.length_ms = wanted.min(available).min(room).max(10);
        self.fade_in_ms = self.fade_in_ms.min(self.length_ms / 2);
        self.fade_out_ms = self.fade_out_ms.min(self.length_ms / 2);
        self
    }
}

// MARK: - What gets rendered

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub name: &'static str,
    /// `synth` (made here) or `gm` (the Mac's General MIDI instruments).
    pub kind: &'static str,
    pub patch: &'static str,
    pub program: u8,
    pub gain: f32,
    pub pan: f32,
    pub width: f32,
    pub reverb: f32,
    pub delay: f32,
    /// How much the kick pushes it down (sidechain).
    pub pump: f32,
    pub low_cut: f32,
    pub high_cut: f32,
    /// `[t_ms, length_ms, midi pitch, velocity 0..1]`.
    pub notes: Vec<[f64; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drums {
    pub kit: Kit,
    pub gain: f32,
    pub reverb: f32,
    /// `[t_ms, voice, velocity]`; voices: kick snare clap hat open perc tom crash ride.
    pub hits: Vec<(f64, &'static str, f32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fx {
    /// Where it lands (a riser ends here, an impact starts here).
    pub t: f64,
    /// riser, impact, fall, whoosh, whooshOut, tick, key, scribble.
    pub kind: &'static str,
    pub length: f64,
    pub gain: f32,
    pub pan: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoicePlan {
    pub path: PathBuf,
    /// Where video time 0 is in the file, ms.
    pub start_ms: u64,
    pub length_ms: u64,
    pub chain: &'static str,
    pub denoise: f32,
    pub tune: f32,
    pub tune_speed: f32,
    pub pitch: f32,
    pub gain: f32,
    /// The scale auto-tune corrects to, pitch classes.
    pub scale: Vec<u8>,
    /// With a story: `[from, to, at]`, each real-time piece of the voice and where it goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<Vec<[u64; 3]>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixPlan {
    pub music: f32,
    pub voice: f32,
    pub ducking: f32,
    pub reverb: f32,
    /// Seconds.
    pub reverb_decay: f32,
    pub delay: f32,
    /// The echo's time, ms (a dotted eighth).
    pub delay_ms: f64,
    pub delay_feedback: f32,
    pub width: f32,
    pub brightness: f32,
    pub warmth: f32,
    pub punch: f32,
    pub loudness: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub start_ms: f64,
    pub end_ms: f64,
    /// intro, verse, chorus, drop, build, break, outro.
    pub kind: &'static str,
    pub level: u8,
}

/// Everything `scrawl-helper sound` renders, times on the video clock.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundPlan {
    pub sample_rate: u32,
    /// The whole video, ms: the WAV is this long, so it lines up with the video at 0.
    pub length_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub style: Style,
    pub tempo: f32,
    pub key: u8,
    pub mode: Mode,
    /// Bar lines, ms.
    pub bars: Vec<f64>,
    /// The chord of each bar, by name.
    pub chords: Vec<String>,
    pub sections: Vec<Section>,
    pub tracks: Vec<Track>,
    pub drums: Option<Drums>,
    pub fx: Vec<Fx>,
    pub clips: Vec<SoundClip>,
    pub voice: Option<VoicePlan>,
    /// The music bus's low-pass, `[t_ms, Hz]` (filtered breakdowns, opening builds).
    pub filter: Vec<[f64; 2]>,
    /// The music's own gain, `[t_ms, gain]` (fades and endings).
    pub gain: Vec<[f64; 2]>,
    /// Where someone speaks, for ducking when the voice itself isn't in the mix.
    pub speech: Vec<[u64; 2]>,
    pub mix: MixPlan,
}

impl SoundPlan {
    /// A name for its render: the same plan, the same file.
    /// The plan and the helper build that renders it: a new engine renders again.
    pub fn hash(&self) -> String {
        static ENGINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let engine = ENGINE.get_or_init(|| {
            crate::helper::path()
                .ok()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| format!("{}:{:?}", m.len(), m.modified().ok()))
                .unwrap_or_default()
        });
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_vec(self)
            .unwrap_or_default()
            .hash(&mut hasher);
        engine.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// Where its render goes.
    pub fn mix_path(&self) -> PathBuf {
        std::env::temp_dir()
            .join("scrawl-sound")
            .join(format!("{}.wav", self.hash()))
    }

    pub fn has_music(&self) -> bool {
        !self.tracks.is_empty() || self.drums.is_some()
    }

    /// What the timeline's sound lane shows.
    pub fn lane(&self) -> serde_json::Value {
        serde_json::json!({
            "tempo": self.tempo,
            "key": format!("{} {}", Key::from_pitch(self.key).name(), self.mode.name()),
            "style": self.style,
            "bars": self.bars,
            "chords": self.chords,
            "sections": self.sections,
            "hits": self.fx.iter().map(|f| serde_json::json!([f.t, f.kind])).collect::<Vec<_>>(),
        })
    }
}

// MARK: - Styles

enum Comp {
    /// The chord struck at these steps: `(step, length in steps, velocity)`.
    Block(&'static [(u8, u8, f32)]),
    /// A piano's left hand and broken chords in the right.
    Broken,
    /// The chord as a very fast arpeggio (8-bit).
    Chip,
}

/// Bass interval meaning: the next chord's root, approached from a semitone away.
const APPROACH: i8 = 99;

struct Def {
    tempo: f32,
    modes: &'static [Mode],
    keys: &'static [u8],
    /// 3 triads, 4 sevenths, 5 ninths.
    ext: u8,
    comp: Comp,
    /// `(step, length, interval from the root, velocity)`.
    bass: &'static [(u8, u8, i8, f32)],
    /// Per level 1..=3: kick, snare, clap, hat, open hat, percussion; 16 steps a bar.
    /// `X` accent, `x` hit, `o` ghost, `?` sometimes, `.` rest.
    drums: [[&'static str; 6]; 3],
    /// Arpeggio step, in 16ths.
    arp_rate: u8,
    lead_density: f32,
    pump: f32,
    humanize_ms: f32,
    reverb_decay: f32,
    bars_per_chord: usize,
    hat_rolls: bool,
    /// Parts that play from level 1 rather than 2.
    early_arp: bool,
    early_lead: bool,
    /// Minor keys take a major V (classical and film harmony).
    harmonic_minor: bool,
    /// Electronic: filtered intros and breakdowns, swept builds.
    filters: bool,
}

const NONE6: [&str; 6] = ["", "", "", "", "", ""];

fn def(style: Style) -> Def {
    match style {
        Style::Lofi => Def {
            tempo: 84.0,
            modes: &[Mode::Dorian, Mode::Minor],
            keys: &[2, 9, 5, 0, 4],
            ext: 4,
            comp: Comp::Block(&[(0, 6, 0.85), (6, 10, 0.6)]),
            bass: &[
                (0, 5, 0, 0.9),
                (6, 3, 0, 0.65),
                (10, 3, 7, 0.75),
                (14, 2, APPROACH, 0.6),
            ],
            drums: [
                [
                    "X.........x.....",
                    "....x.......x...",
                    "",
                    "x.o.x.o.x.o.x.o.",
                    "",
                    "",
                ],
                [
                    "X.....?...x..?..",
                    "....X.......X...",
                    "",
                    "x.o.x.o.x.o.x.o?",
                    "",
                    "",
                ],
                [
                    "X.....x...x..?..",
                    "....X.......X..o",
                    "",
                    "x.oxx.o.x.oxx.o.",
                    "..............x.",
                    "",
                ],
            ],
            arp_rate: 2,
            lead_density: 0.45,
            pump: 0.15,
            humanize_ms: 9.0,
            reverb_decay: 2.2,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::Upbeat => Def {
            tempo: 112.0,
            modes: &[Mode::Major],
            keys: &[0, 7, 2, 9, 5],
            ext: 3,
            comp: Comp::Block(&[
                (0, 2, 0.9),
                (2, 2, 0.55),
                (4, 2, 0.8),
                (6, 2, 0.55),
                (8, 2, 0.9),
                (10, 2, 0.55),
                (12, 2, 0.8),
                (14, 2, 0.55),
            ]),
            bass: &[
                (0, 2, 0, 0.95),
                (3, 1, 0, 0.6),
                (6, 2, 0, 0.8),
                (8, 2, 0, 0.9),
                (11, 1, 12, 0.6),
                (14, 2, 7, 0.75),
            ],
            drums: [
                [
                    "X.......X.x.....",
                    "",
                    "....x.......x...",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X.....x.X.x.....",
                    "",
                    "....X.......X...",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "....x.......x...",
                ],
                [
                    "X...x...X...x...",
                    "",
                    "....X.......X...",
                    "xoxoxoxoxoxoxoxo",
                    "..x...x...x...x.",
                    "....x.......x...",
                ],
            ],
            arp_rate: 2,
            lead_density: 0.55,
            pump: 0.3,
            humanize_ms: 4.0,
            reverb_decay: 1.6,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::House => Def {
            tempo: 122.0,
            modes: &[Mode::Minor, Mode::Dorian],
            keys: &[9, 5, 7, 0],
            ext: 4,
            comp: Comp::Block(&[(2, 2, 0.85), (6, 1, 0.65), (10, 2, 0.85), (14, 1, 0.65)]),
            bass: &[
                (2, 2, 0, 0.9),
                (6, 2, 0, 0.8),
                (10, 2, 0, 0.9),
                (14, 1, 12, 0.7),
                (15, 1, 0, 0.5),
            ],
            drums: [
                ["X...X...X...X...", "", "", "..x...x...x...x.", "", ""],
                [
                    "X...X...X...X...",
                    "",
                    "....X.......X...",
                    "..x...x...x...x.",
                    "",
                    "oooooooooooooooo",
                ],
                [
                    "X...X...X...X...",
                    "",
                    "....X.......X...",
                    "..x...x...x...x.",
                    "..X...X...X...X.",
                    "oooooooooooooooo",
                ],
            ],
            arp_rate: 1,
            lead_density: 0.35,
            pump: 0.75,
            humanize_ms: 2.0,
            reverb_decay: 1.8,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::Synthwave => Def {
            tempo: 100.0,
            modes: &[Mode::Minor],
            keys: &[9, 4, 2, 7],
            ext: 3,
            comp: Comp::Block(&[
                (0, 2, 0.8),
                (2, 2, 0.6),
                (4, 2, 0.7),
                (6, 2, 0.6),
                (8, 2, 0.8),
                (10, 2, 0.6),
                (12, 2, 0.7),
                (14, 2, 0.6),
            ]),
            bass: &[
                (0, 2, 0, 0.9),
                (2, 2, 12, 0.7),
                (4, 2, 0, 0.85),
                (6, 2, 12, 0.7),
                (8, 2, 0, 0.9),
                (10, 2, 12, 0.7),
                (12, 2, 0, 0.85),
                (14, 2, 12, 0.7),
            ],
            drums: [
                [
                    "X.......X.......",
                    "....X.......X...",
                    "",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X.......X.x.....",
                    "....X.......X...",
                    "",
                    "xoxoxoxoxoxoxoxo",
                    "",
                    "",
                ],
                [
                    "X...X...X...X...",
                    "....X.......X...",
                    "",
                    "xoxoxoxoxoxoxoxo",
                    "..............x.",
                    "",
                ],
            ],
            arp_rate: 1,
            lead_density: 0.5,
            pump: 0.4,
            humanize_ms: 2.0,
            reverb_decay: 2.8,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: true,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::Cinematic => Def {
            tempo: 90.0,
            modes: &[Mode::Minor],
            keys: &[2, 9, 0, 4],
            ext: 3,
            comp: Comp::Block(&[(0, 16, 0.75)]),
            bass: &[(0, 16, 0, 0.8)],
            drums: [
                ["", "", "", "", "", "o.......o......."],
                ["X.......X.......", "", "", "", "", "x..x..x...x..x.."],
                [
                    "X..x..X.X..x..x.",
                    "....X.......X...",
                    "",
                    "",
                    "",
                    "x..x..x.x.xxx.xx",
                ],
            ],
            arp_rate: 2,
            lead_density: 0.4,
            pump: 0.0,
            humanize_ms: 6.0,
            reverb_decay: 3.5,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: false,
            harmonic_minor: true,
            filters: false,
        },
        Style::Trap => Def {
            tempo: 140.0,
            modes: &[Mode::Minor, Mode::Phrygian],
            keys: &[1, 4, 6, 9],
            ext: 3,
            comp: Comp::Block(&[(0, 16, 0.7)]),
            bass: &[(0, 7, 0, 1.0), (7, 3, 0, 0.85), (10, 6, 0, 0.9)],
            drums: [
                [
                    "X.........x.....",
                    "........X.......",
                    "",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X......x..x.....",
                    "........X.......",
                    "",
                    "xxxxxxxxxxxxxxxx",
                    "",
                    "",
                ],
                [
                    "X......x..x..x..",
                    "........X.......",
                    "........X.......",
                    "xxxxxxxxxxxxxxxx",
                    "......x.........",
                    "",
                ],
            ],
            arp_rate: 2,
            lead_density: 0.4,
            pump: 0.2,
            humanize_ms: 1.0,
            reverb_decay: 2.0,
            bars_per_chord: 1,
            hat_rolls: true,
            early_arp: false,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::Dnb => Def {
            tempo: 172.0,
            modes: &[Mode::Minor],
            keys: &[5, 4, 7, 9],
            ext: 4,
            comp: Comp::Block(&[(0, 8, 0.7), (10, 6, 0.6)]),
            bass: &[(0, 10, 0, 0.95), (10, 6, 0, 0.85)],
            drums: [
                [
                    "X.........x.....",
                    "....X.......X...",
                    "",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X.........x.....",
                    "....X..o....X..o",
                    "",
                    "x.xox.xox.xox.xo",
                    "",
                    "",
                ],
                [
                    "X.........x..x..",
                    "....X..o.o..X..o",
                    "",
                    "xoxoxoxoxoxoxoxo",
                    "",
                    "..x...x...x...x.",
                ],
            ],
            arp_rate: 1,
            lead_density: 0.35,
            pump: 0.3,
            humanize_ms: 2.0,
            reverb_decay: 2.2,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: false,
            harmonic_minor: false,
            filters: true,
        },
        Style::Piano => Def {
            tempo: 76.0,
            modes: &[Mode::Major, Mode::Minor],
            keys: &[0, 7, 5, 2, 9],
            ext: 4,
            comp: Comp::Broken,
            bass: &[],
            drums: [NONE6, NONE6, NONE6],
            arp_rate: 2,
            lead_density: 0.45,
            pump: 0.0,
            humanize_ms: 12.0,
            reverb_decay: 2.6,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: false,
            early_lead: true,
            harmonic_minor: true,
            filters: false,
        },
        Style::Chiptune => Def {
            tempo: 140.0,
            modes: &[Mode::Major, Mode::Minor],
            keys: &[0, 7, 9, 2],
            ext: 3,
            comp: Comp::Chip,
            bass: &[
                (0, 2, 0, 0.9),
                (2, 2, 12, 0.7),
                (4, 2, 0, 0.9),
                (6, 2, 12, 0.7),
                (8, 2, 0, 0.9),
                (10, 2, 12, 0.7),
                (12, 2, 7, 0.8),
                (14, 2, 12, 0.7),
            ],
            drums: [
                [
                    "X.......X.......",
                    "....X.......X...",
                    "",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X.....X.X.......",
                    "....X.......X...",
                    "",
                    "x.x.x.x.x.x.x.x.",
                    "",
                    "",
                ],
                [
                    "X.....X.X.....X.",
                    "....X.......X.x.",
                    "",
                    "xxxxxxxxxxxxxxxx",
                    "",
                    "",
                ],
            ],
            arp_rate: 1,
            lead_density: 0.6,
            pump: 0.0,
            humanize_ms: 0.0,
            reverb_decay: 0.8,
            bars_per_chord: 1,
            hat_rolls: false,
            early_arp: true,
            early_lead: false,
            harmonic_minor: false,
            filters: false,
        },
        Style::Ambient => Def {
            tempo: 70.0,
            modes: &[Mode::Lydian, Mode::Major],
            keys: &[4, 2, 0, 7],
            ext: 5,
            comp: Comp::Block(&[(0, 16, 0.55)]),
            bass: &[(0, 16, 0, 0.7)],
            drums: [
                NONE6,
                ["", "", "", "", "", "....o.......o..."],
                ["X...............", "", "", "", "", "..o...o...o...o."],
            ],
            arp_rate: 2,
            lead_density: 0.25,
            pump: 0.0,
            humanize_ms: 10.0,
            reverb_decay: 5.0,
            bars_per_chord: 2,
            hat_rolls: false,
            early_arp: true,
            early_lead: true,
            harmonic_minor: false,
            filters: false,
        },
    }
}

// MARK: - Harmony

pub fn scale(mode: Mode) -> [u8; 7] {
    match mode {
        Mode::Major | Mode::Auto => [0, 2, 4, 5, 7, 9, 11],
        Mode::Minor => [0, 2, 3, 5, 7, 8, 10],
        Mode::Dorian => [0, 2, 3, 5, 7, 9, 10],
        Mode::Mixolydian => [0, 2, 4, 5, 7, 9, 10],
        Mode::Lydian => [0, 2, 4, 6, 7, 9, 11],
        Mode::Phrygian => [0, 1, 3, 5, 7, 8, 10],
    }
}

fn progressions(mode: Mode) -> &'static [&'static [u8]] {
    match mode {
        Mode::Major | Mode::Auto => &[
            &[0, 4, 5, 3],
            &[5, 3, 0, 4],
            &[0, 5, 3, 4],
            &[3, 0, 4, 5],
            &[0, 3, 5, 4],
            &[1, 4, 0, 0],
            &[3, 4, 2, 5],
        ],
        Mode::Minor => &[
            &[0, 5, 2, 6],
            &[0, 3, 5, 4],
            &[0, 6, 5, 6],
            &[5, 6, 0, 0],
            &[0, 3, 4, 0],
            &[0, 5, 3, 4],
            &[3, 0, 5, 6],
        ],
        Mode::Dorian => &[&[0, 3, 0, 3], &[0, 6, 3, 0], &[0, 3, 6, 0], &[0, 1, 3, 0]],
        Mode::Mixolydian => &[&[0, 6, 3, 0], &[0, 6, 3, 3], &[0, 3, 6, 0]],
        Mode::Lydian => &[&[0, 1, 0, 1], &[0, 1, 4, 0], &[0, 4, 1, 0]],
        Mode::Phrygian => &[&[0, 1, 0, 6], &[0, 1, 6, 0], &[0, 6, 5, 1]],
    }
}

/// A chord as pitch classes from its root up (3rd, 5th, then 7th and 9th as asked).
#[derive(Clone, Debug, PartialEq)]
struct Harmony {
    root: u8,
    tones: Vec<u8>,
    minor: bool,
}

impl Harmony {
    fn diatonic(key: u8, mode: Mode, degree: u8, ext: u8, harmonic_minor: bool) -> Self {
        let s = scale(mode);
        let at = |d: u8| -> u8 {
            let octave = d / 7;
            (s[(d % 7) as usize] + 12 * octave) % 12
        };
        let mut tones: Vec<u8> = (0..ext.clamp(3, 5)).map(|i| at(degree + 2 * i)).collect();
        let root = tones[0];
        let mut third = (tones[1] + 12 - root) % 12;
        if harmonic_minor && matches!(mode, Mode::Minor) && degree == 4 && third == 3 {
            tones[1] = (tones[1] + 1) % 12;
            third = 4;
        }
        Self {
            root: (root + key) % 12,
            tones: tones.iter().map(|t| (t + key) % 12).collect(),
            minor: third == 3,
        }
    }

    fn from_chord(chord: Chord, ext: u8) -> Self {
        let third = if chord.minor { 3 } else { 4 };
        let mut intervals = vec![0, third, 7];
        if ext >= 4 {
            intervals.push(if chord.minor { 10 } else { 11 });
        }
        if ext >= 5 {
            intervals.push(2);
        }
        Self {
            root: chord.root,
            tones: intervals.iter().map(|i| (chord.root + i) % 12).collect(),
            minor: chord.minor,
        }
    }

    fn name(&self) -> String {
        let seventh = self.tones.get(3).map(|t| (t + 12 - self.root) % 12);
        let suffix = match (self.minor, seventh) {
            (true, Some(10)) => "m7",
            (true, _) => "m",
            (false, Some(11)) => "maj7",
            (false, Some(10)) => "7",
            _ => "",
        };
        format!("{}{suffix}", Key::from_pitch(self.root).name())
    }
}

/// `tones` voiced between `low` and `high`, moving as little as it can from `previous`.
fn voice(tones: &[u8], low: u8, high: u8, previous: Option<&[u8]>) -> Vec<u8> {
    let target = previous.map_or(f32::from(low + high) / 2.0, |p| {
        p.iter().map(|&n| f32::from(n)).sum::<f32>() / p.len().max(1) as f32
    });
    let mut best: Option<(f32, Vec<u8>)> = None;
    for inversion in 0..tones.len() {
        for base in (low.saturating_sub(12)..=high).step_by(1) {
            let mut notes = Vec::with_capacity(tones.len());
            let mut last = base;
            for k in 0..tones.len() {
                let pc = tones[(inversion + k) % tones.len()];
                let mut n = last - last % 12 + pc;
                while n < last || (k == 0 && n < base) {
                    n += 12;
                }
                if k == 0 && n > base + 11 {
                    n -= 12;
                }
                notes.push(n);
                last = n + 1;
            }
            if notes[0] < low || *notes.last().unwrap_or(&0) > high {
                continue;
            }
            let mean = notes.iter().map(|&n| f32::from(n)).sum::<f32>() / notes.len() as f32;
            let spread = f32::from(notes.last().unwrap_or(&0) - notes[0]);
            let cost = (mean - target).abs() + spread * 0.05;
            if best.as_ref().is_none_or(|(c, _)| cost < *c) {
                best = Some((cost, notes));
            }
        }
    }
    best.map(|(_, n)| n)
        .unwrap_or_else(|| tones.iter().map(|t| low + t).collect())
}

/// The note of pitch class `pc` at or above `low`.
fn at_or_above(pc: u8, low: u8) -> u8 {
    let mut n = low - low % 12 + pc % 12;
    if n < low {
        n += 12;
    }
    n
}

// MARK: - Instruments

fn bass_instrument(patch: BassPatch) -> (&'static str, &'static str, u8) {
    match patch {
        BassPatch::Sub => ("synth", "sub", 0),
        BassPatch::Reese => ("synth", "reese", 0),
        BassPatch::Pluck => ("synth", "pluckBass", 0),
        BassPatch::Acid => ("synth", "acid", 0),
        BassPatch::Fm => ("synth", "fmBass", 0),
        BassPatch::Finger => ("gm", "finger", 33),
        BassPatch::Moog => ("synth", "moog", 0),
        BassPatch::Chip => ("synth", "chipBass", 0),
    }
}

fn chords_instrument(patch: ChordsPatch) -> (&'static str, &'static str, u8) {
    match patch {
        ChordsPatch::Piano => ("gm", "piano", 0),
        ChordsPatch::Epiano => ("gm", "epiano", 4),
        ChordsPatch::Organ => ("gm", "organ", 16),
        ChordsPatch::Strings => ("gm", "strings", 48),
        ChordsPatch::Guitar => ("gm", "guitar", 25),
        ChordsPatch::Stab => ("synth", "stab", 0),
        ChordsPatch::Pluck => ("synth", "pluck", 0),
        ChordsPatch::Keys => ("synth", "keys", 0),
        ChordsPatch::Chip => ("synth", "chipSquare", 0),
    }
}

fn pad_instrument(patch: PadPatch) -> (&'static str, &'static str, u8) {
    match patch {
        PadPatch::Warm => ("synth", "warmPad", 0),
        PadPatch::Glass => ("synth", "glassPad", 0),
        PadPatch::Choir => ("gm", "choir", 52),
        PadPatch::Strings => ("gm", "slowStrings", 49),
        PadPatch::Air => ("synth", "airPad", 0),
        PadPatch::Dark => ("synth", "darkPad", 0),
    }
}

fn arp_instrument(patch: ArpPatch) -> (&'static str, &'static str, u8) {
    match patch {
        ArpPatch::Pluck => ("synth", "pluck", 0),
        ArpPatch::Bell => ("synth", "bell", 0),
        ArpPatch::Saw => ("synth", "sawArp", 0),
        ArpPatch::Square => ("synth", "chipSquare", 0),
        ArpPatch::Marimba => ("gm", "marimba", 12),
        ArpPatch::Harp => ("gm", "harp", 46),
    }
}

fn lead_instrument(patch: LeadPatch) -> (&'static str, &'static str, u8) {
    match patch {
        LeadPatch::Saw => ("synth", "sawLead", 0),
        LeadPatch::Square => ("synth", "squareLead", 0),
        LeadPatch::Soft => ("synth", "softLead", 0),
        LeadPatch::Flute => ("gm", "flute", 73),
        LeadPatch::Brass => ("gm", "horn", 60),
        LeadPatch::Bell => ("synth", "bell", 0),
        LeadPatch::Guitar => ("gm", "cleanGuitar", 27),
        LeadPatch::Piano => ("gm", "piano", 0),
    }
}

// MARK: - The video, as the composer sees it

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Click,
    Key,
    Drag,
    Scroll,
}

/// The video's moments and the sound's settings: what `compose` writes music for.
pub struct Input<'a> {
    pub sound: &'a Sound,
    /// The whole video, and the part kept.
    pub length_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Each zoom on the timeline: start, end.
    pub zooms: Vec<(u64, u64)>,
    pub events: Vec<(u64, Event)>,
    /// Drawing: start, end.
    pub strokes: Vec<(u64, u64)>,
    /// Speech: start, end.
    pub speech: Vec<(u64, u64)>,
    /// How long a camera move takes.
    pub move_ms: u64,
    pub reference: Option<&'a Analysis>,
    pub clips: &'a [SoundClip],
    /// The recording's voice: file, where video 0 is in it, how long.
    pub voice: Option<(PathBuf, u64, u64)>,
    /// With a story, the voice's pieces played in real time: `[from, to]` on the video clock,
    /// laid at story time `at` (`story::Story::voiced`); the times above are then story time.
    pub voice_cut: Option<Vec<[u64; 3]>>,
    /// The story's break (story time): the music's biggest moment lands there.
    pub accent: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Intro,
    Verse,
    Chorus,
    Drop,
    Break,
    Outro,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Intro => "intro",
            Kind::Verse => "verse",
            Kind::Chorus => "chorus",
            Kind::Drop => "drop",
            Kind::Break => "break",
            Kind::Outro => "outro",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Bar {
    start: f64,
    level: u8,
    kind: Kind,
    /// 0..1 through a build into the next phrase; none outside one.
    build: Option<f32>,
    /// The first bar of its phrase.
    phrase_start: bool,
    /// Its phrase's index and first bar.
    phrase: usize,
    first: usize,
    /// The last bar of its phrase.
    phrase_end: bool,
}

fn steps_in(pattern: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    pattern.chars().enumerate().filter(|(_, c)| *c != '.')
}

/// Writes the music for `input`.
pub fn compose(input: &Input) -> SoundPlan {
    let sound = input.sound;
    let music = &sound.music;
    let style = music.style;
    let d = def(style);
    let seed = music.seed.max(1.0) as u64;
    let reference = input.reference.filter(|r| r.tempo > 0.0);
    let follow = music.follow.clamp(0.0, 1.0);
    let start = input.start_ms as f64;
    let end = (input.end_ms.max(input.start_ms + 500)) as f64;

    // Tempo: set, else the reference's (at the octave nearest the style), else the style's,
    // nudged so the biggest moment lands on a bar line.
    let auto_tempo = music.tempo <= 0.0;
    let mut tempo = if !auto_tempo {
        music.tempo
    } else if let Some(r) = reference {
        let own = r.tempo;
        let far = (own / d.tempo).ln().abs() > 1.6_f32.ln();
        [own * 2.0, own / 2.0]
            .into_iter()
            .filter(|t| far && (t / d.tempo).ln().abs() < 1.3_f32.ln())
            .next()
            .unwrap_or(own)
    } else {
        d.tempo
    };
    tempo = tempo.clamp(50.0, 190.0);

    let mut moments: Vec<(f64, f32)> = input
        .zooms
        .iter()
        .map(|z| (z.0 as f64, 1.0))
        .chain(input.strokes.iter().map(|s| (s.0 as f64, 0.6)))
        .chain(
            input
                .events
                .iter()
                .filter(|e| e.1 == Event::Drag)
                .map(|e| (e.0 as f64, 0.5)),
        )
        .chain(input.accent.map(|t| (t as f64, 1.0)))
        .filter(|(t, _)| *t >= start && *t < end)
        .collect();
    moments.sort_by(|a, b| a.0.total_cmp(&b.0));
    if auto_tempo && follow > 0.2 {
        let bar = 240_000.0 / f64::from(tempo);
        if let Some(&(t, _)) = moments
            .iter()
            .filter(|(t, _)| *t - start >= 2.0 * bar)
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.total_cmp(&a.0)))
        {
            let bars = ((t - start) / bar).round().max(1.0);
            let fitted = 240_000.0 * bars / (t - start);
            if (fitted / f64::from(tempo) - 1.0).abs() <= 0.04 {
                tempo = fitted as f32;
            }
        }
    }
    let bar_ms = 240_000.0 / f64::from(tempo);
    let step_ms = bar_ms / 16.0;
    let n_bars = (((end - start) / bar_ms).ceil() as usize).max(1);

    // Key and mode.
    let mode = match (music.mode, reference) {
        (Mode::Auto, Some(r)) => {
            if r.minor {
                Mode::Minor
            } else {
                Mode::Major
            }
        }
        (Mode::Auto, None) => Rng::new(seed, 1).pick(d.modes),
        (m, _) => m,
    };
    let key = match (music.key.pitch(), reference) {
        (Some(k), _) => k,
        (None, Some(r)) => r.key,
        (None, None) => Rng::new(seed, 2).pick(d.keys),
    };
    let ext = if style == Style::Lofi && music.complexity > 0.55 {
        5
    } else {
        d.ext
    };

    // Arrangement: intro, phrases, outro; each phrase a level.
    let energy = music.energy.clamp(0.0, 1.0);
    let max_level: u8 = if energy < 0.2 {
        1
    } else if energy < 0.45 {
        2
    } else {
        3
    };
    let base = 0.6 + energy * 1.6;
    let intro_len = if n_bars >= 10 {
        2
    } else if n_bars >= 5 {
        1
    } else {
        0
    };
    let outro_len = if n_bars >= 12 {
        2
    } else if n_bars >= 6 {
        1
    } else {
        0
    };
    let body = intro_len..n_bars.saturating_sub(outro_len).max(intro_len);
    let bar_of = |t: f64| ((t - start) / bar_ms).round() as isize;
    let near_bar = |t: f64| ((t - start) / bar_ms - ((t - start) / bar_ms).round()).abs() < 0.35;
    let big: Vec<usize> = moments
        .iter()
        .filter(|(t, w)| *w >= 0.6 && near_bar(*t))
        .map(|(t, _)| bar_of(*t))
        .filter(|b| *b >= 0)
        .map(|b| b as usize)
        .collect();
    let mut boundaries: Vec<usize> = Vec::new();
    if !body.is_empty() {
        let mut b = body.start;
        while b < body.end {
            boundaries.push(b);
            b += 4;
        }
        if follow >= 0.4 {
            for &m in &big {
                if body.contains(&m) && !boundaries.contains(&m) {
                    boundaries.retain(|x| x.abs_diff(m) >= 2 || *x == body.start);
                    boundaries.push(m);
                }
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
    }
    let phrases: Vec<(usize, usize)> = boundaries
        .iter()
        .enumerate()
        .map(|(i, &b)| (b, boundaries.get(i + 1).copied().unwrap_or(body.end)))
        .filter(|(a, b)| b > a)
        .collect();
    let activity: Vec<f32> = phrases
        .iter()
        .map(|&(a, b)| {
            let (t0, t1) = (start + a as f64 * bar_ms, start + b as f64 * bar_ms);
            let inside = |t: u64| (t as f64) >= t0 && (t as f64) < t1;
            let events: f32 = input
                .events
                .iter()
                .filter(|e| inside(e.0))
                .map(|e| match e.1 {
                    Event::Click | Event::Drag => 1.0,
                    Event::Key => 0.15,
                    Event::Scroll => 0.3,
                })
                .sum();
            let marks = moments
                .iter()
                .filter(|m| inside(m.0 as u64))
                .map(|m| m.1 * 2.0)
                .sum::<f32>();
            (events + marks) / (b - a) as f32
        })
        .collect();
    let most = activity.iter().copied().fold(0.0_f32, f32::max).max(1e-3);
    let mut levels: Vec<(u8, Kind)> = Vec::with_capacity(phrases.len());
    let mut high_run = 0;
    for (i, &(a, b)) in phrases.iter().enumerate() {
        let act = activity[i] / most;
        let alternation = if i % 2 == 1 { 0.6 } else { 0.0 };
        let f = base + (1.0 - follow) * alternation + follow * (act - 0.4) * 1.2;
        let mut level = (f.round() as i32).clamp(1, i32::from(max_level)) as u8;
        let mut kind = if level >= 2 {
            Kind::Chorus
        } else {
            Kind::Verse
        };
        let dropped = follow >= 0.4 && max_level >= 2 && big.iter().any(|&m| m == a);
        if dropped {
            level = max_level;
            kind = Kind::Drop;
        } else if follow > 0.3 && high_run >= 2 && act < 0.15 && b < body.end && b - a >= 2 {
            level = 0;
            kind = Kind::Break;
        }
        if level >= 3 && kind == Kind::Chorus {
            kind = Kind::Drop;
        }
        high_run = if level >= 2 { high_run + 1 } else { 0 };
        levels.push((level, kind));
    }

    let mut bars: Vec<Bar> = (0..n_bars)
        .map(|i| Bar {
            start: start + i as f64 * bar_ms,
            level: 0,
            kind: if i < intro_len {
                Kind::Intro
            } else {
                Kind::Outro
            },
            build: None,
            phrase_start: i == 0 || i == intro_len || i == body.end,
            phrase: 0,
            first: if i < intro_len { 0 } else { body.end },
            phrase_end: i + 1 == intro_len || i + 1 == n_bars,
        })
        .collect();
    for (p, (&(a, b), &(level, kind))) in phrases.iter().zip(&levels).enumerate() {
        for (i, bar) in bars.iter_mut().enumerate().take(b).skip(a) {
            bar.level = level;
            bar.kind = kind;
            bar.phrase = p + 1;
            bar.first = a;
            bar.phrase_start = i == a;
            bar.phrase_end = i + 1 == b;
        }
    }
    let outro_phrase = phrases.len() + 1;
    for bar in bars.iter_mut().skip(body.end) {
        bar.phrase = outro_phrase;
    }
    // Builds: the end of a phrase rising into a bigger one.
    let builds_on = sound.parts.drums > 0.0 || sound.hits.transitions > 0.0;
    let mut drops: Vec<usize> = Vec::new();
    for i in 1..phrases.len() {
        let (a, _) = phrases[i];
        let (prev_a, _) = phrases[i - 1];
        let (level, kind) = levels[i];
        let (prev_level, _) = levels[i - 1];
        if level >= 2 && (level > prev_level || kind == Kind::Drop) {
            drops.push(a);
            if builds_on && a - prev_a >= 2 {
                let len = if a - prev_a >= 8 || (tempo > 150.0 && a - prev_a >= 4) {
                    2
                } else {
                    1
                };
                for k in 0..len {
                    let bar = &mut bars[a - len + k];
                    bar.build = Some(k as f32 / len as f32);
                }
            }
        }
    }
    if let Some(&(a, _)) = phrases.first()
        && intro_len > 0
        && levels[0].0 >= 2
    {
        drops.push(a);
    }

    // The ending.
    let ending = music.ending;
    let last_hit = if ending == Ending::Fade {
        None
    } else {
        let room = if ending == Ending::Hit {
            1_200.0
        } else {
            2_500.0
        };
        (0..n_bars)
            .rev()
            .find(|&i| bars[i].start <= end - room)
            .or(Some(0))
    };

    // Harmony per bar.
    let mut rng = Rng::new(seed, 3);
    let pool = progressions(mode);
    let prog_a: Vec<Harmony>;
    let prog_b: Vec<Harmony>;
    if let Some(r) = reference.filter(|r| r.progression.len() >= 2) {
        let shift = (key + 12 - r.key) % 12;
        prog_a = r
            .progression
            .iter()
            .map(|c| {
                Harmony::from_chord(
                    Chord {
                        root: (c.root + shift) % 12,
                        minor: c.minor,
                    },
                    ext,
                )
            })
            .collect();
        prog_b = prog_a.clone();
    } else {
        let a = rng.index(pool.len());
        let b = (a + 1 + rng.index(pool.len().saturating_sub(1).max(1))) % pool.len();
        let make = |p: &[u8]| -> Vec<Harmony> {
            p.iter()
                .map(|&deg| Harmony::diatonic(key, mode, deg, ext, d.harmonic_minor))
                .collect()
        };
        prog_a = make(pool[a]);
        prog_b = make(pool[b]);
    }
    let tonic = Harmony::diatonic(key, mode, 0, ext, false);
    let harmony: Vec<Harmony> = (0..n_bars)
        .map(|i| {
            let bar = &bars[i];
            if Some(i) == last_hit
                || (ending == Ending::Fade && i + 1 == n_bars && n_bars > 2 && reference.is_none())
            {
                return tonic.clone();
            }
            let prog = match bar.kind {
                Kind::Chorus | Kind::Drop => &prog_b,
                _ => &prog_a,
            };
            let within = (i - bar.first.min(i)) / d.bars_per_chord;
            prog[within % prog.len()].clone()
        })
        .collect();

    let swing = if music.swing > 0.0 {
        music.swing
    } else {
        reference.map_or(0.0, |r| r.swing.clamp(0.0, 1.0) * 0.8)
    };
    let time_of = |bar: usize, step: f64, rng: &mut Rng| -> f64 {
        let s = step.floor() as i64;
        let swung = if s % 2 == 1 {
            f64::from(swing) * step_ms / 3.0
        } else if s % 4 == 2 {
            f64::from(swing) * step_ms / 6.0
        } else {
            0.0
        };
        let jitter = if d.humanize_ms > 0.0 {
            f64::from(rng.range(-d.humanize_ms, d.humanize_ms))
        } else {
            0.0
        };
        bars[bar].start + step * step_ms + swung + jitter
    };
    let audible = |bar: usize| -> bool { last_hit.is_none_or(|h| bar <= h) };
    let speech: Vec<(f64, f64)> = input
        .speech
        .iter()
        .map(|s| (s.0 as f64 - 150.0, s.1 as f64 + 150.0))
        .collect();
    let in_speech = |t: f64, len: f64| speech.iter().any(|s| t < s.1 && t + len > s.0);
    let parts = &sound.parts;

    let mut tracks: Vec<Track> = Vec::new();
    let track = |name: &'static str,
                 (kind, patch, program): (&'static str, &'static str, u8),
                 gain: f32,
                 notes: Vec<[f64; 4]>| Track {
        name,
        kind,
        patch,
        program,
        gain,
        pan: 0.0,
        width: 0.5,
        reverb: 0.0,
        delay: 0.0,
        pump: 0.0,
        low_cut: 0.0,
        high_cut: 0.0,
        notes,
    };
    let velocity = |v: f32, level: u8, rng: &mut Rng| -> f64 {
        f64::from((v * (0.75 + 0.08 * f32::from(level)) + rng.range(-0.06, 0.06)).clamp(0.05, 1.0))
    };

    // Chords.
    let mut voicings: Vec<Vec<u8>> = Vec::with_capacity(n_bars);
    let mut previous: Option<Vec<u8>> = None;
    for h in &harmony {
        let v = voice(&h.tones, 53, 76, previous.as_deref());
        previous = Some(v.clone());
        voicings.push(v);
    }
    if parts.chords > 0.0 {
        let mut rng = Rng::new(seed, 10);
        let mut notes = Vec::new();
        let strum = if parts.chords_patch == ChordsPatch::Guitar {
            14.0
        } else {
            3.0
        };
        for i in 0..n_bars {
            if !audible(i) {
                break;
            }
            let bar = bars[i];
            let v = &voicings[i];
            let h = &harmony[i];
            if Some(i) == last_hit {
                for (k, &n) in v.iter().enumerate() {
                    notes.push([
                        bar.start + k as f64 * strum,
                        bar_ms * 1.5,
                        f64::from(n),
                        0.8,
                    ]);
                }
                continue;
            }
            match d.comp {
                _ if bar.level == 0
                    || bar.kind == Kind::Intro
                    || bar.kind == Kind::Outro
                        && d.bars_per_chord == 1
                        && !matches!(d.comp, Comp::Broken) =>
                {
                    let len = if matches!(d.comp, Comp::Chip) {
                        bar_ms * 0.5
                    } else {
                        bar_ms * 0.98
                    };
                    for (k, &n) in v.iter().enumerate() {
                        let t = time_of(i, 0.0, &mut rng) + k as f64 * strum;
                        notes.push([t, len, f64::from(n), velocity(0.6, bar.level, &mut rng)]);
                    }
                }
                Comp::Block(pattern) => {
                    for &(step, len, vel) in pattern {
                        if bar.build.is_some_and(|b| b > 0.5) && step >= 12 {
                            continue;
                        }
                        let t = time_of(i, f64::from(step), &mut rng);
                        let dur = f64::from(len) * step_ms * 0.92;
                        let vel = velocity(vel, bar.level, &mut rng);
                        for (k, &n) in v.iter().enumerate() {
                            notes.push([t + k as f64 * strum, dur, f64::from(n), vel]);
                        }
                    }
                }
                Comp::Broken => {
                    let low = at_or_above(h.root, 36);
                    let fifth = at_or_above((h.root + 7) % 12, low + 1);
                    notes.push([
                        time_of(i, 0.0, &mut rng),
                        bar_ms * 0.5,
                        f64::from(low),
                        velocity(0.75, bar.level, &mut rng),
                    ]);
                    notes.push([
                        time_of(i, 8.0, &mut rng),
                        bar_ms * 0.5,
                        f64::from(fifth),
                        velocity(0.6, bar.level, &mut rng),
                    ]);
                    let upper: Vec<u8> = v.iter().map(|n| n + 5).collect();
                    let steps: &[u8] = if music.complexity > 0.6 {
                        &[2, 4, 6, 7, 10, 12, 14, 15]
                    } else {
                        &[2, 4, 6, 10, 12, 14]
                    };
                    for (k, &s) in steps.iter().enumerate() {
                        let n = upper[k % upper.len()];
                        notes.push([
                            time_of(i, f64::from(s), &mut rng),
                            step_ms * 3.0,
                            f64::from(n),
                            velocity(0.5, bar.level, &mut rng),
                        ]);
                    }
                }
                Comp::Chip => {
                    for s in 0..32 {
                        let n = v[s % v.len()] + if (s / v.len()) % 2 == 1 { 12 } else { 0 };
                        let t = bar.start + s as f64 * step_ms / 2.0;
                        notes.push([t, step_ms * 0.45, f64::from(n), 0.55]);
                    }
                }
            }
        }
        let mut t = track(
            "chords",
            chords_instrument(parts.chords_patch),
            parts.chords,
            notes,
        );
        t.width = 0.6;
        t.reverb = 0.35;
        t.delay = 0.08;
        t.pump = d.pump * 0.6;
        t.low_cut = 140.0;
        tracks.push(t);
    }

    // Pad: each chord held until it changes.
    let pad_on = parts.pad > 0.0;
    if pad_on {
        let mut notes = Vec::new();
        let mut i = 0;
        while i < n_bars && audible(i) {
            let mut j = i + 1;
            while j < n_bars
                && audible(j)
                && harmony[j] == harmony[i]
                && bars[j].phrase == bars[i].phrase
                && Some(j) != last_hit
            {
                j += 1;
            }
            let v = voice(
                &harmony[i].tones[..3.min(harmony[i].tones.len())],
                57,
                79,
                Some(&voicings[i]),
            );
            let len = if Some(i) == last_hit {
                bar_ms * 2.0
            } else {
                (j - i) as f64 * bar_ms
            };
            let vel = 0.45 + 0.1 * f64::from(bars[i].level);
            for &n in &v {
                notes.push([bars[i].start, len, f64::from(n), vel]);
            }
            notes.push([
                bars[i].start,
                len,
                f64::from(at_or_above(harmony[i].root, 48)),
                vel * 0.8,
            ]);
            i = j;
        }
        let mut t = track("pad", pad_instrument(parts.pad_patch), parts.pad, notes);
        t.width = 1.0;
        t.reverb = 0.55;
        t.pump = d.pump;
        t.low_cut = 180.0;
        tracks.push(t);
    }

    // Bass.
    let reference_bass: Option<Vec<(u8, u8, i8, f32)>> =
        reference.filter(|r| r.bass.len() == 16).map(|r| {
            let most = r.bass.iter().copied().fold(0.0_f32, f32::max).max(1e-3);
            let onsets: Vec<usize> = (0..16)
                .filter(|&s| r.bass[s] / most > 0.45 || s == 0)
                .collect();
            onsets
                .iter()
                .enumerate()
                .map(|(k, &s)| {
                    let next = onsets.get(k + 1).copied().unwrap_or(16);
                    let interval = if s % 2 == 1 && music.complexity > 0.5 {
                        12
                    } else {
                        0
                    };
                    (
                        s as u8,
                        (next - s) as u8,
                        interval,
                        0.6 + 0.4 * r.bass[s] / most,
                    )
                })
                .collect()
        });
    if parts.bass > 0.0 && (!d.bass.is_empty() || reference_bass.is_some()) {
        let pattern: &[(u8, u8, i8, f32)] = reference_bass.as_deref().unwrap_or(d.bass);
        let mut rng = Rng::new(seed, 11);
        let mut notes = Vec::new();
        let low = if parts.bass_patch == BassPatch::Chip {
            40
        } else {
            28
        };
        for i in 0..n_bars {
            if !audible(i) {
                break;
            }
            let bar = bars[i];
            let root = at_or_above(harmony[i].root, low);
            if Some(i) == last_hit {
                notes.push([bar.start, bar_ms, f64::from(root), 0.9]);
                continue;
            }
            if bar.level == 0 || bar.kind == Kind::Intro {
                continue;
            }
            let next_root = harmony.get(i + 1).map_or(harmony[i].root, |h| h.root);
            for &(step, len, interval, vel) in pattern {
                if bar.build.is_some_and(|b| b > 0.5) && step >= 12 {
                    continue;
                }
                let pitch = if interval == APPROACH {
                    let target = at_or_above(next_root, low);
                    if target > root {
                        target - 1
                    } else {
                        target + 1
                    }
                } else {
                    (i16::from(root) + i16::from(interval)) as u8
                };
                let t = time_of(i, f64::from(step), &mut rng);
                notes.push([
                    t,
                    f64::from(len) * step_ms * 0.95,
                    f64::from(pitch),
                    velocity(vel, bar.level, &mut rng),
                ]);
            }
        }
        let mut t = track("bass", bass_instrument(parts.bass_patch), parts.bass, notes);
        t.width = 0.0;
        t.pump = d.pump;
        t.low_cut = 25.0;
        tracks.push(t);
    }

    // Arpeggio.
    if parts.arp > 0.0 {
        let mut rng = Rng::new(seed, 12);
        let shapes: &[&[usize]] = &[
            &[0, 1, 2, 3, 4, 5],
            &[0, 1, 2, 3, 2, 1],
            &[0, 2, 1, 3, 2, 4],
            &[0, 1, 2, 4, 3, 5],
        ];
        let shape = rng.pick(shapes);
        let rate = if music.complexity > 0.7 {
            1
        } else {
            d.arp_rate
        };
        let min_level = if d.early_arp { 1 } else { 2 };
        let mut notes = Vec::new();
        for i in 0..n_bars {
            if !audible(i) || Some(i) == last_hit {
                break;
            }
            let bar = bars[i];
            if bar.level < min_level {
                continue;
            }
            let pcs: Vec<u8> = harmony[i].tones.iter().take(4).copied().collect();
            let mut ladder: Vec<u8> = Vec::new();
            let mut n = at_or_above(pcs[0], 60);
            for k in 0..8 {
                let pc = pcs[k % pcs.len()];
                n = if k == 0 { n } else { at_or_above(pc, n + 1) };
                ladder.push(n);
            }
            let mut s = 0;
            let mut k = 0;
            while s < 16 {
                let n = ladder[shape[k % shape.len()] % ladder.len()];
                let accent = if s % 4 == 0 { 0.75 } else { 0.55 };
                notes.push([
                    time_of(i, f64::from(s), &mut rng),
                    f64::from(rate) * step_ms * 0.8,
                    f64::from(n),
                    velocity(accent, bar.level, &mut rng),
                ]);
                s += rate;
                k += 1;
            }
        }
        let mut t = track("arp", arp_instrument(parts.arp_patch), parts.arp, notes);
        t.width = 0.8;
        t.reverb = 0.35;
        t.delay = 0.35;
        t.pump = d.pump * 0.5;
        t.low_cut = 220.0;
        tracks.push(t);
    }

    // Melody: a motif per kind of phrase, repeated and varied, out of the voice's way.
    if parts.lead > 0.0 {
        let scale_pcs: Vec<u8> = scale(mode).iter().map(|s| (s + key) % 12).collect();
        let min_level = if d.early_lead { 1 } else { 2 };
        let mut notes = Vec::new();
        let low = if parts.lead_patch == LeadPatch::Piano {
            64
        } else {
            67
        };
        let high = low + 17;
        // Scale steps on a ladder from `low` to `high`.
        let ladder: Vec<u8> = (low..=high)
            .filter(|n| scale_pcs.contains(&(n % 12)))
            .collect();
        let motif = |kind: Kind| -> Vec<(u8, u8, i32)> {
            let mut rng = Rng::new(seed, 20 + kind as u64);
            let density = (d.lead_density + (music.complexity - 0.5) * 0.4).clamp(0.15, 0.9);
            let mut onsets: Vec<u8> = Vec::new();
            for s in (0..32).step_by(2) {
                let strong = s % 8 == 0;
                if rng.chance(if strong { density + 0.3 } else { density * 0.7 }) {
                    onsets.push(s);
                }
                if music.complexity > 0.6 && rng.chance(density * 0.25) {
                    onsets.push(s + 1);
                }
            }
            if onsets.is_empty() {
                onsets.push(0);
            }
            onsets.sort_unstable();
            onsets.dedup();
            let mut out = Vec::new();
            let mut pos: i32 = (ladder.len() / 3) as i32;
            for (k, &s) in onsets.iter().enumerate() {
                let next = onsets.get(k + 1).copied().unwrap_or(32);
                let len = (next - s).min(6);
                let step = rng.pick(&[0, 1, -1, 1, -1, 2, -2, 1, -1, 3, -3, 4]);
                pos = (pos + step).clamp(0, ladder.len() as i32 - 1);
                out.push((s, len, pos));
            }
            out
        };
        let mut rng = Rng::new(seed, 13);
        for (p, &(a, b)) in phrases.iter().enumerate() {
            let (level, kind) = levels[p];
            if level < min_level {
                continue;
            }
            let m = motif(kind);
            for i in (a..b).step_by(2) {
                if !audible(i) || bars[i].build.is_some() {
                    continue;
                }
                let variation = (i - a) / 2 % 2 == 1;
                for (k, &(s, len, pos)) in m.iter().enumerate() {
                    let bar = i + usize::from(s / 16);
                    if bar >= b || !audible(bar) || bars[bar].build.is_some() {
                        continue;
                    }
                    let step = f64::from(s % 16);
                    let mut idx = pos;
                    if variation && k + 3 >= m.len() {
                        idx += rng.pick(&[-2, -1, 1, 2]);
                    }
                    let idx = idx.clamp(0, ladder.len() as i32 - 1) as usize;
                    let mut n = ladder[idx];
                    // On the beat, a chord tone.
                    if s % 4 == 0 {
                        let tones = &harmony[bar].tones;
                        n = (0..=3)
                            .flat_map(|d| [n.saturating_sub(d), n + d])
                            .find(|c| tones.contains(&(c % 12)) && (low..=high).contains(c))
                            .unwrap_or(n);
                    }
                    let t = time_of(bar, step, &mut rng);
                    let dur = f64::from(len) * step_ms * 0.9;
                    if follow > 0.3 && in_speech(t, dur) {
                        continue;
                    }
                    notes.push([
                        t,
                        dur,
                        f64::from(n),
                        velocity(if s % 8 == 0 { 0.8 } else { 0.65 }, level, &mut rng),
                    ]);
                }
            }
        }
        let mut t = track("lead", lead_instrument(parts.lead_patch), parts.lead, notes);
        t.width = 0.3;
        t.reverb = 0.35;
        t.delay = 0.3;
        t.low_cut = 180.0;
        tracks.push(t);
    }

    // Drums.
    let mut fx: Vec<Fx> = Vec::new();
    let drums = (parts.drums > 0.0).then(|| {
        let mut rng = Rng::new(seed, 14);
        let mut hits: Vec<(f64, &'static str, f32)> = Vec::new();
        let voices = ["kick", "snare", "clap", "hat", "open", "perc"];
        let chance = 0.25 + 0.5 * music.complexity;
        let reference_drums: Option<[[String; 6]; 3]> =
            reference.filter(|r| r.has_groove()).map(|r| {
                let lane = |p: &[f32], cut: f32| -> String {
                    let most = p.iter().copied().fold(0.0_f32, f32::max).max(1e-3);
                    p.iter()
                        .map(|v| {
                            let v = v / most;
                            if v > cut + 0.3 {
                                'X'
                            } else if v > cut {
                                'x'
                            } else {
                                '.'
                            }
                        })
                        .collect()
                };
                [0.65_f32, 0.5, 0.35].map(|cut| {
                    [
                        lane(&r.kick, cut),
                        lane(&r.snare, cut),
                        String::new(),
                        lane(&r.hat, cut - 0.1),
                        String::new(),
                        String::new(),
                    ]
                })
            });
        for i in 0..n_bars {
            if !audible(i) {
                break;
            }
            let bar = bars[i];
            if Some(i) == last_hit {
                if ending == Ending::Hit {
                    hits.push((bar.start, "kick", 1.0));
                    hits.push((bar.start, "crash", 0.9));
                }
                continue;
            }
            if bar.level == 0 || bar.kind == Kind::Intro {
                continue;
            }
            let level = (bar.level.clamp(1, 3) - 1) as usize;
            let lanes: [&str; 6] = match &reference_drums {
                Some(r) => {
                    let mut l = [""; 6];
                    for (k, s) in r[level].iter().enumerate() {
                        l[k] = s.as_str();
                    }
                    // The style's own percussion over the reference's groove.
                    l[5] = d.drums[level][5];
                    l
                }
                None => d.drums[level],
            };
            for (lane, pattern) in lanes.iter().enumerate() {
                for (step, c) in steps_in(pattern) {
                    let voice = voices[lane];
                    let vel = match c {
                        'X' => 1.0,
                        'x' => 0.8,
                        'o' if music.complexity > 0.25 => 0.4,
                        '?' if rng.chance(chance) => 0.55,
                        _ => continue,
                    };
                    if let Some(b) = bar.build {
                        // Through a build: the kick drops out at the end, the snare rolls.
                        if voice == "kick" && (b > 0.4 || step >= 12) && step >= 8 {
                            continue;
                        }
                        if voice == "snare" || voice == "clap" {
                            continue;
                        }
                    }
                    // A trap hat sometimes rolls.
                    if voice == "hat"
                        && d.hat_rolls
                        && bar.level >= 2
                        && (step == 6 || step == 14)
                        && rng.chance(0.2 + 0.5 * music.complexity)
                    {
                        let n = if rng.chance(0.5) { 3 } else { 4 };
                        for k in 0..n * 2 {
                            let t = time_of(i, step as f64 + k as f64 / n as f64, &mut rng);
                            hits.push((t, "hat", 0.45 + 0.4 * k as f32 / (n * 2) as f32));
                        }
                        continue;
                    }
                    let t = time_of(i, step as f64, &mut rng);
                    hits.push((t, voice, (vel * rng.range(0.9, 1.05)).min(1.0)));
                }
            }
            if let Some(b) = bar.build {
                // A snare roll: eighths, then sixteenths, then thirty-seconds.
                let (from, per_step) = if b < 0.4 { (0.0, 0.5) } else { (0.0, 1.0) };
                let mut s = from;
                while s < 16.0 {
                    let progress = (b + s as f32 / 16.0 / if b < 0.4 { 2.0 } else { 1.0 }).min(1.0);
                    let rate = if b >= 0.4 && s >= 12.0 { 2.0 } else { per_step };
                    hits.push((time_of(i, s, &mut rng), "snare", 0.35 + 0.6 * progress));
                    s += 1.0 / rate;
                }
            } else if bar.phrase_end
                && bar.level >= 2
                && music.complexity > 0.3
                && bars.get(i + 1).is_some_and(|n| n.build.is_none())
                && rng.chance(music.complexity)
            {
                for (s, v) in [(12.0, 0.6), (13.0, 0.7), (14.0, 0.8), (15.0, 0.9)] {
                    hits.push((
                        time_of(i, s, &mut rng),
                        if d.drums[2][5].is_empty() {
                            "snare"
                        } else {
                            "tom"
                        },
                        v,
                    ));
                }
            }
            if bar.phrase_start && bar.level >= 2 && (drops.contains(&i) || bar.kind == Kind::Drop)
            {
                hits.push((bar.start, "crash", 0.85));
            }
        }
        hits.retain(|h| h.0 < end + 50.0);
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        Drums {
            kit: parts.kit,
            gain: parts.drums,
            reverb: 0.12,
            hits,
        }
    });

    // Sound effects.
    let hits_on = &sound.hits;
    if hits_on.transitions > 0.0 {
        for &a in &drops {
            let t = bars[a].start;
            let build_bars = bars[..a]
                .iter()
                .rev()
                .take_while(|b| b.build.is_some())
                .count()
                .max(1);
            let length = (build_bars as f64 * bar_ms).clamp(1_500.0, 6_000.0);
            fx.push(Fx {
                t,
                kind: "riser",
                length,
                gain: hits_on.transitions,
                pan: 0.0,
            });
            fx.push(Fx {
                t,
                kind: "impact",
                length: 2_500.0,
                gain: hits_on.transitions,
                pan: 0.0,
            });
        }
        for (p, &(a, _)) in phrases.iter().enumerate() {
            if levels[p].1 == Kind::Break {
                fx.push(Fx {
                    t: bars[a].start,
                    kind: "fall",
                    length: bar_ms.min(3_000.0),
                    gain: hits_on.transitions * 0.8,
                    pan: 0.0,
                });
            }
        }
        if let Some(h) = last_hit
            && ending == Ending::Hit
        {
            fx.push(Fx {
                t: bars[h].start,
                kind: "impact",
                length: 2_500.0,
                gain: hits_on.transitions,
                pan: 0.0,
            });
        }
    }
    if hits_on.zooms > 0.0 {
        let length = input.move_ms.clamp(300, 1_500) as f64;
        for &(a, b) in &input.zooms {
            if (a as f64) >= start && (a as f64) < end {
                fx.push(Fx {
                    t: a as f64,
                    kind: "whoosh",
                    length,
                    gain: hits_on.zooms,
                    pan: 0.0,
                });
            }
            if (b as f64) > start && (b as f64) < end - 200.0 {
                fx.push(Fx {
                    t: b as f64,
                    kind: "whooshOut",
                    length,
                    gain: hits_on.zooms * 0.6,
                    pan: 0.0,
                });
            }
        }
    }
    let mut last_tick = f64::MIN;
    let mut last_key = f64::MIN;
    let mut rng = Rng::new(seed, 15);
    for &(t, e) in &input.events {
        let t = t as f64;
        if t < start || t >= end {
            continue;
        }
        match e {
            Event::Click if hits_on.clicks > 0.0 && t - last_tick > 60.0 => {
                fx.push(Fx {
                    t,
                    kind: "tick",
                    length: 40.0,
                    gain: hits_on.clicks,
                    pan: rng.range(-0.15, 0.15),
                });
                last_tick = t;
            }
            Event::Key if hits_on.keys > 0.0 && t - last_key > 45.0 => {
                fx.push(Fx {
                    t,
                    kind: "key",
                    length: 30.0,
                    gain: hits_on.keys * rng.range(0.7, 1.0),
                    pan: rng.range(-0.3, 0.3),
                });
                last_key = t;
            }
            _ => {}
        }
    }
    if hits_on.ink > 0.0 {
        for &(a, b) in &input.strokes {
            if (a as f64) >= start && (a as f64) < end {
                let length = (b.saturating_sub(a)).clamp(80, 8_000) as f64;
                fx.push(Fx {
                    t: a as f64,
                    kind: "scribble",
                    length,
                    gain: hits_on.ink,
                    pan: rng.range(-0.2, 0.2),
                });
            }
        }
    }
    fx.sort_by(|a, b| a.t.total_cmp(&b.t));

    // The music bus: filtered intro and breakdowns, builds opening up.
    let mut filter: Vec<[f64; 2]> = vec![[0.0, 20_000.0]];
    if d.filters {
        if intro_len > 0 {
            filter = vec![[start, 1_800.0], [bars[intro_len].start - 1.0, 20_000.0]];
        }
        for i in 0..n_bars {
            let bar = bars[i];
            if bar.kind == Kind::Break && bar.phrase_start {
                filter.push([bar.start - 30.0, 20_000.0]);
                filter.push([bar.start + 30.0, 900.0]);
            }
            if bar.build == Some(0.0) {
                let from = if bar.kind == Kind::Break {
                    900.0
                } else {
                    2_500.0
                };
                let len = bars[i..].iter().take_while(|b| b.build.is_some()).count() as f64;
                filter.push([bar.start, from]);
                filter.push([bar.start + len * bar_ms - 1.0, 20_000.0]);
            } else if bar.phrase_start
                && i > 0
                && bars[i - 1].kind == Kind::Break
                && bars[i - 1].build.is_none()
            {
                filter.push([bar.start - 1.0, 900.0]);
                filter.push([bar.start, 20_000.0]);
            }
        }
    }
    filter.sort_by(|a, b| a[0].total_cmp(&b[0]));

    // The music's gain: in, and out as the ending asks.
    let mut gain = vec![[start, 0.0], [start + 30.0, 1.0]];
    match last_hit {
        None => {
            let fade = (2.0 * bar_ms).max(3_000.0).min((end - start) / 3.0);
            gain.push([end - fade, 1.0]);
            gain.push([end, 0.0]);
        }
        Some(_) => {
            gain.push([end - 250.0, 1.0]);
            gain.push([end, 0.0]);
        }
    }

    let clips: Vec<SoundClip> = input
        .clips
        .iter()
        .map(|c| {
            let mut c = c.clone();
            if c.on_beat && c.at_ms as f64 >= start {
                let beat = bar_ms / 4.0;
                c.at_ms =
                    (start + ((c.at_ms as f64 - start) / beat).round() * beat).max(0.0) as u64;
            }
            c.clamped(input.length_ms)
        })
        .collect();

    let voice = input.voice.clone().map(|(path, start_ms, length_ms)| {
        let v = &sound.voice;
        VoicePlan {
            path,
            start_ms,
            length_ms,
            chain: if sound.on { v.chain.name() } else { "off" },
            denoise: if sound.on { v.denoise } else { 0.0 },
            tune: if sound.on { v.tune } else { 0.0 },
            tune_speed: v.tune_speed,
            pitch: if sound.on { v.pitch } else { 0.0 },
            gain: if sound.on { sound.mix.voice } else { 1.0 },
            scale: scale(mode).iter().map(|s| (s + key) % 12).collect(),
            cut: input.voice_cut.clone(),
        }
    });

    let mix = &sound.mix;
    let (tracks, drums, fx, filter) = if sound.on {
        (tracks, drums, fx, filter)
    } else {
        (Vec::new(), None, Vec::new(), vec![[0.0, 20_000.0]])
    };
    let sections = section_list(&bars, bar_ms, end, last_hit);
    SoundPlan {
        sample_rate: 48_000,
        length_ms: input.length_ms,
        start_ms: input.start_ms,
        end_ms: input.end_ms,
        style,
        tempo,
        key,
        mode,
        bars: bars
            .iter()
            .map(|b| (b.start * 10.0).round() / 10.0)
            .collect(),
        chords: harmony.iter().map(Harmony::name).collect(),
        sections: if sound.on { sections } else { Vec::new() },
        tracks,
        drums,
        fx,
        clips,
        voice,
        filter,
        gain,
        speech: input.speech.iter().map(|s| [s.0, s.1]).collect(),
        mix: MixPlan {
            music: mix.music,
            voice: mix.voice,
            ducking: mix.ducking,
            reverb: mix.reverb,
            reverb_decay: d.reverb_decay * (0.6 + 0.8 * mix.reverb),
            delay: mix.delay,
            delay_ms: bar_ms / 16.0 * 3.0,
            delay_feedback: 0.25 + 0.35 * mix.delay,
            width: mix.width,
            brightness: mix.brightness,
            warmth: mix.warmth,
            punch: mix.punch,
            loudness: mix.loudness,
        },
    }
}

fn section_list(bars: &[Bar], bar_ms: f64, end: f64, last_hit: Option<usize>) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for (i, bar) in bars.iter().enumerate() {
        if last_hit.is_some_and(|h| i > h) {
            break;
        }
        let kind = if bar.build.is_some() {
            "build"
        } else {
            bar.kind.name()
        };
        let bar_end = (bar.start + bar_ms).min(end);
        match out.last_mut() {
            Some(s) if s.kind == kind && !(bar.phrase_start && kind != "build") => {
                s.end_ms = bar_end
            }
            _ => out.push(Section {
                start_ms: bar.start,
                end_ms: bar_end,
                kind,
                level: bar.level,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::sound::{Sound, style_sound};

    fn input(sound: &Sound) -> Input<'_> {
        Input {
            sound,
            length_ms: 60_000,
            start_ms: 0,
            end_ms: 60_000,
            zooms: vec![(20_100, 24_000), (41_000, 45_000)],
            events: (0..40).map(|i| (5_000 + i * 900, Event::Click)).collect(),
            strokes: vec![(30_000, 32_000)],
            speech: vec![(2_000, 9_000), (12_000, 18_000)],
            move_ms: 900,
            reference: None,
            clips: &[],
            voice: None,
            voice_cut: None,
            accent: None,
        }
    }

    #[test]
    fn the_same_settings_make_the_same_music_and_a_new_take_another() {
        let sound = style_sound(Style::Lofi);
        let a = compose(&input(&sound));
        assert_eq!(a, compose(&input(&sound)));
        let mut other = sound;
        other.music.seed = 2.0;
        let b = compose(&input(&other));
        assert_ne!(a.tracks, b.tracks);
        assert_ne!(a.hash(), b.hash());
    }

    #[test]
    fn every_style_writes_every_part_it_has_in_range() {
        for &style in Style::ALL {
            let sound = style_sound(style);
            let plan = compose(&input(&sound));
            assert!(!plan.tracks.is_empty(), "{style:?}");
            for track in &plan.tracks {
                assert!(!track.notes.is_empty(), "{style:?} {}", track.name);
                for n in &track.notes {
                    assert!(
                        (20.0..=100.0).contains(&n[2]),
                        "{style:?} {} pitch {}",
                        track.name,
                        n[2]
                    );
                    assert!((0.0..=1.0).contains(&n[3]), "{style:?} velocity");
                    assert!(
                        n[1] > 0.0 && n[0] > -50.0 && n[0] < 60_050.0,
                        "{style:?} {} time {n:?}",
                        track.name
                    );
                }
            }
            if sound.parts.drums > 0.0 {
                assert!(
                    plan.drums.as_ref().is_some_and(|d| !d.hits.is_empty()),
                    "{style:?}"
                );
            }
            assert!(
                plan.sections.first().is_some_and(|s| s.kind == "intro"),
                "{style:?}"
            );
        }
    }

    #[test]
    fn the_big_moment_lands_on_a_bar_and_drops() {
        let sound = style_sound(Style::House);
        let plan = compose(&input(&sound));
        let bar = 240_000.0 / f64::from(plan.tempo);
        assert!((plan.tempo - 122.0).abs() <= 122.0 * 0.04 + 0.01);
        let on_bar = plan.bars.iter().any(|b| (b - 20_100.0).abs() < 1.0)
            || plan.bars.iter().any(|b| (b - 41_000.0).abs() < 1.0);
        assert!(on_bar, "bars {:?}", &plan.bars[..12]);
        assert!(
            plan.sections.iter().any(|s| s.kind == "drop"),
            "{:?}",
            plan.sections
        );
        assert!(plan.sections.iter().any(|s| s.kind == "build"));
        assert!(plan.fx.iter().any(|f| f.kind == "riser"));
        assert!(
            plan.fx
                .iter()
                .any(|f| f.kind == "whoosh" && f.t == 20_100.0)
        );
        assert!(bar > 1_000.0);
    }

    #[test]
    fn the_melody_keeps_out_of_speech() {
        let sound = style_sound(Style::Upbeat);
        let plan = compose(&input(&sound));
        let lead = plan.tracks.iter().find(|t| t.name == "lead").unwrap();
        for n in &lead.notes {
            for s in &[(2_000.0, 9_000.0), (12_000.0, 18_000.0)] {
                assert!(
                    n[0] + n[1] <= s.0 - 150.0 || n[0] >= s.1 + 150.0,
                    "{n:?} in speech"
                );
            }
        }
    }

    #[test]
    fn endings() {
        let mut sound = style_sound(Style::Cinematic);
        sound.music.ending = Ending::Hit;
        let plan = compose(&input(&sound));
        let last = plan.sections.last().unwrap();
        assert!(last.end_ms <= 60_000.0);
        assert!(plan.fx.iter().any(|f| f.kind == "impact" && f.t > 55_000.0));
        let fade = compose(&input(&style_sound(Style::Lofi)));
        assert_eq!(fade.gain.last(), Some(&[60_000.0, 0.0]));
    }

    #[test]
    fn a_reference_sets_tempo_key_and_progression() {
        let reference = Analysis {
            tempo: 96.0,
            key: 9,
            minor: true,
            progression: vec![
                Chord {
                    root: 9,
                    minor: true,
                },
                Chord {
                    root: 5,
                    minor: false,
                },
                Chord {
                    root: 0,
                    minor: false,
                },
                Chord {
                    root: 7,
                    minor: false,
                },
            ],
            kick: vec![
                1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.8, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
            snare: vec![
                0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
            ],
            hat: vec![0.6; 16],
            bass: vec![
                1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.7, 0.0, 0.0, 0.0, 0.8, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
            ..Default::default()
        };
        let mut sound = style_sound(Style::Synthwave);
        sound.music.follow = 0.0;
        let mut i = input(&sound);
        i.reference = Some(&reference);
        let plan = compose(&i);
        assert_eq!(plan.tempo, 96.0);
        assert_eq!(plan.key, 9);
        assert_eq!(plan.mode, Mode::Minor);
        assert!(
            plan.chords
                .iter()
                .skip(2)
                .take(4)
                .any(|c| c.starts_with("Am")),
            "{:?}",
            plan.chords
        );
        assert!(plan.chords.iter().any(|c| c.starts_with('F')));
        let made = Analysis {
            chords: reference.progression.repeat(3),
            brightness: 2_000.0,
            ..reference.clone()
        };
        let reference = Analysis {
            brightness: 2_100.0,
            ..reference
        };
        let m = compare(&made, &reference);
        assert!(m.score > 0.9, "{m:?}");
        let off = Analysis {
            tempo: 140.0,
            key: 2,
            minor: false,
            ..Default::default()
        };
        assert!(compare(&off, &reference).score < 0.5);
    }

    #[test]
    fn voicings_move_little() {
        let c = voice(&[0, 4, 7], 53, 76, None);
        let f = voice(&[5, 9, 0], 53, 76, Some(&c));
        let moved: i32 = c
            .iter()
            .zip(&f)
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
            .sum();
        assert!(moved <= 6, "{c:?} → {f:?}");
        assert!(f.iter().all(|n| (53..=76).contains(n)));
    }

    #[test]
    fn clips_stay_inside_the_video() {
        let clip = SoundClip {
            at_ms: 59_000,
            file_ms: 5_000,
            length_ms: 0,
            ..Default::default()
        }
        .clamped(60_000);
        assert_eq!(clip.length_ms, 1_000);
        let looped = SoundClip {
            looped: true,
            file_ms: 500,
            length_ms: 4_000,
            ..Default::default()
        }
        .clamped(60_000);
        assert_eq!(looped.length_ms, 4_000);
    }
}
