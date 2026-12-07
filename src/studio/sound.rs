//! Studio's sound: music composed for the video, sound effects on what happens in it, and the
//! voice cleaned up, mixed into the one audio track the preview and the export play.
//!
//! `Sound` is the settings (inside `studio::Settings`, so undo and saving come free); every
//! property is listed once in `PROPS` with its range, for the inspector, the word reader
//! (`describe`) and the on-device model. `music::compose` turns them, the video's moments and an
//! optional reference song into a `SoundPlan`, which `scrawl-helper sound` renders.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::describe::{Clause, FILLER, How, Unit};
use super::environment::{Kind, Prop, merge_props, schema_of};

/// A setting with a few named values, serialized by name.
macro_rules! choices {
    ($(#[$m:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? } default $default:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }
        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }
        #[allow(dead_code)]
        impl $name {
            pub const NAMES: &'static [&'static str] = &[$($text),+];
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }
    };
}

choices!(
    /// The kind of music: its tempo, grooves, chords and sounds.
    Style {
        Ambient = "ambient",
        Lofi = "lofi",
        Upbeat = "upbeat",
        House = "house",
        Synthwave = "synthwave",
        Cinematic = "cinematic",
        Trap = "trap",
        Dnb = "dnb",
        Piano = "piano",
        Chiptune = "chiptune",
    } default Lofi
);

choices!(
    Key {
        Auto = "auto", C = "C", Cs = "C#", D = "D", Eb = "Eb", E = "E", F = "F",
        Fs = "F#", G = "G", Ab = "Ab", A = "A", Bb = "Bb", B = "B",
    } default Auto
);

impl Key {
    /// Its pitch class (C = 0), or none for `auto`.
    pub fn pitch(self) -> Option<u8> {
        Self::ALL
            .iter()
            .position(|k| *k == self)
            .and_then(|i| i.checked_sub(1))
            .map(|i| i as u8)
    }

    pub fn from_pitch(pitch: u8) -> Self {
        Self::ALL[1 + (pitch % 12) as usize]
    }
}

choices!(
    Mode {
        Auto = "auto", Major = "major", Minor = "minor", Dorian = "dorian",
        Mixolydian = "mixolydian", Lydian = "lydian", Phrygian = "phrygian",
    } default Auto
);

choices!(Ending { Fade = "fade", Hit = "hit", Ring = "ring" } default Fade);

choices!(
    Kit {
        Studio = "studio", Punchy = "punchy", Boom = "boom", Dusty = "dusty",
        Electro = "electro", Epic = "epic", Chip = "chip",
    } default Punchy
);

choices!(
    BassPatch {
        Sub = "sub", Reese = "reese", Pluck = "pluck", Acid = "acid", Fm = "fm",
        Finger = "finger", Moog = "moog", Chip = "chip",
    } default Sub
);

choices!(
    ChordsPatch {
        Piano = "piano", Epiano = "epiano", Organ = "organ", Strings = "strings",
        Guitar = "guitar", Stab = "stab", Pluck = "pluck", Keys = "keys", Chip = "chip",
    } default Epiano
);

choices!(
    PadPatch {
        Warm = "warm", Glass = "glass", Choir = "choir", Strings = "strings", Air = "air",
        Dark = "dark",
    } default Warm
);

choices!(
    ArpPatch {
        Pluck = "pluck", Bell = "bell", Saw = "saw", Square = "square", Marimba = "marimba",
        Harp = "harp",
    } default Pluck
);

choices!(
    LeadPatch {
        Saw = "saw", Square = "square", Soft = "soft", Flute = "flute", Brass = "brass",
        Bell = "bell", Guitar = "guitar", Piano = "piano",
    } default Soft
);

choices!(
    VoiceChain {
        Off = "off", Clean = "clean", Broadcast = "broadcast", Warm = "warm", Radio = "radio",
        Telephone = "telephone", Robot = "robot",
    } default Clean
);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Music {
    pub style: Style,
    /// Beats a minute; 0: the style's (or the reference song's).
    pub tempo: f32,
    pub key: Key,
    pub mode: Mode,
    pub energy: f32,
    pub complexity: f32,
    pub swing: f32,
    /// Another take of the same settings.
    pub seed: f32,
    /// How much the arrangement follows the video: sections, builds and drops on its moments.
    pub follow: f32,
    pub ending: Ending,
}

impl Default for Music {
    fn default() -> Self {
        Self {
            style: Style::Lofi,
            tempo: 0.0,
            key: Key::Auto,
            mode: Mode::Auto,
            energy: 0.55,
            complexity: 0.5,
            swing: 0.0,
            seed: 1.0,
            follow: 0.7,
            ending: Ending::Fade,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parts {
    pub drums: f32,
    pub kit: Kit,
    pub bass: f32,
    pub bass_patch: BassPatch,
    pub chords: f32,
    pub chords_patch: ChordsPatch,
    pub pad: f32,
    pub pad_patch: PadPatch,
    pub arp: f32,
    pub arp_patch: ArpPatch,
    pub lead: f32,
    pub lead_patch: LeadPatch,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            drums: 0.75,
            kit: Kit::Dusty,
            bass: 0.7,
            bass_patch: BassPatch::Finger,
            chords: 0.8,
            chords_patch: ChordsPatch::Epiano,
            pad: 0.3,
            pad_patch: PadPatch::Warm,
            arp: 0.0,
            arp_patch: ArpPatch::Pluck,
            lead: 0.3,
            lead_patch: LeadPatch::Soft,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hits {
    pub clicks: f32,
    pub keys: f32,
    pub zooms: f32,
    pub transitions: f32,
    pub ink: f32,
}

impl Default for Hits {
    fn default() -> Self {
        Self {
            clicks: 0.25,
            keys: 0.0,
            zooms: 0.35,
            transitions: 0.5,
            ink: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mix {
    pub music: f32,
    pub voice: f32,
    pub ducking: f32,
    pub reverb: f32,
    pub delay: f32,
    pub width: f32,
    pub brightness: f32,
    pub warmth: f32,
    pub punch: f32,
    /// The whole mix's loudness, LUFS.
    pub loudness: f32,
}

impl Default for Mix {
    fn default() -> Self {
        Self {
            music: 0.6,
            voice: 0.9,
            ducking: 0.6,
            reverb: 0.3,
            delay: 0.15,
            width: 0.6,
            brightness: -0.2,
            warmth: 0.6,
            punch: 0.4,
            loudness: -16.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Voice {
    pub chain: VoiceChain,
    pub denoise: f32,
    /// Pitch correction to the music's key: 0 none, 1 hard.
    pub tune: f32,
    pub tune_speed: f32,
    /// Semitones.
    pub pitch: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            chain: VoiceChain::Clean,
            denoise: 0.4,
            tune: 0.0,
            tune_speed: 0.5,
            pitch: 0.0,
        }
    }
}

/// Studio's sound settings. Off: the recording's own audio, as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sound {
    pub on: bool,
    pub music: Music,
    pub parts: Parts,
    pub hits: Hits,
    pub mix: Mix,
    pub voice: Voice,
}

const fn num(path: &'static str, min: f32, max: f32, about: &'static str) -> Prop {
    Prop {
        path,
        kind: Kind::Number { min, max },
        about,
    }
}

const fn choice(path: &'static str, names: &'static [&'static str], about: &'static str) -> Prop {
    Prop {
        path,
        kind: Kind::Choice(names),
        about,
    }
}

/// Every adjustable sound property.
pub const PROPS: &[Prop] = &[
    Prop {
        path: "on",
        kind: Kind::Toggle,
        about: "music, sound effects and the voice mixed for the video (off: the recording's own audio)",
    },
    choice(
        "music.style",
        Style::NAMES,
        "the kind of music: its grooves, chords and sounds",
    ),
    num(
        "music.tempo",
        0.0,
        180.0,
        "beats per minute (0: the style's or the reference song's)",
    ),
    choice(
        "music.key",
        Key::NAMES,
        "the key's root note (auto: the style's or the reference's)",
    ),
    choice(
        "music.mode",
        Mode::NAMES,
        "major (bright), minor (dark) or another mode",
    ),
    num(
        "music.energy",
        0.0,
        1.0,
        "how busy and loud the music is overall",
    ),
    num(
        "music.complexity",
        0.0,
        1.0,
        "how many notes, fills and variations",
    ),
    num(
        "music.swing",
        0.0,
        1.0,
        "how much the off-beats lag, for a shuffled groove",
    ),
    num(
        "music.seed",
        1.0,
        999.0,
        "which take of the same settings (a new number: new melody and patterns)",
    ),
    num(
        "music.follow",
        0.0,
        1.0,
        "how much sections, builds and drops land on the video's moments",
    ),
    choice(
        "music.ending",
        Ending::NAMES,
        "how the music ends: fade out, a final hit, or ring out",
    ),
    num("parts.drums", 0.0, 1.0, "drums level (0: none)"),
    choice("parts.kit", Kit::NAMES, "the drum sounds"),
    num("parts.bass", 0.0, 1.0, "bass level (0: none)"),
    choice("parts.bassPatch", BassPatch::NAMES, "the bass sound"),
    num("parts.chords", 0.0, 1.0, "chords level (0: none)"),
    choice(
        "parts.chordsPatch",
        ChordsPatch::NAMES,
        "the chords' instrument",
    ),
    num(
        "parts.pad",
        0.0,
        1.0,
        "pad level: long held notes under everything (0: none)",
    ),
    choice("parts.padPatch", PadPatch::NAMES, "the pad's sound"),
    num(
        "parts.arp",
        0.0,
        1.0,
        "arpeggio level: the chord's notes played in a fast pattern (0: none)",
    ),
    choice("parts.arpPatch", ArpPatch::NAMES, "the arpeggio's sound"),
    num(
        "parts.lead",
        0.0,
        1.0,
        "melody level; it plays mostly between the spoken words (0: none)",
    ),
    choice(
        "parts.leadPatch",
        LeadPatch::NAMES,
        "the melody's instrument",
    ),
    num("hits.clicks", 0.0, 1.0, "a soft tick on each click"),
    num("hits.keys", 0.0, 1.0, "soft key taps while typing"),
    num("hits.zooms", 0.0, 1.0, "a whoosh as the camera zooms"),
    num(
        "hits.transitions",
        0.0,
        1.0,
        "risers before and impacts on the big moments",
    ),
    num("hits.ink", 0.0, 1.0, "a pen scratch while drawing"),
    num("mix.music", 0.0, 1.0, "music level"),
    num("mix.voice", 0.0, 1.0, "voice level"),
    num(
        "mix.ducking",
        0.0,
        1.0,
        "how far the music dips while you talk",
    ),
    num("mix.reverb", 0.0, 1.0, "room and space on the music"),
    num("mix.delay", 0.0, 1.0, "echoes in time with the beat"),
    num("mix.width", 0.0, 1.0, "stereo width (0: mono)"),
    num(
        "mix.brightness",
        -1.0,
        1.0,
        "darker (negative) or brighter (positive) tone",
    ),
    num("mix.warmth", 0.0, 1.0, "tape-like saturation and softness"),
    num("mix.punch", 0.0, 1.0, "compression: tighter, louder drums"),
    num(
        "mix.loudness",
        -24.0,
        -9.0,
        "the final loudness in LUFS (-14 streaming, -16 podcasts)",
    ),
    choice(
        "voice.chain",
        VoiceChain::NAMES,
        "how the voice is processed",
    ),
    num(
        "voice.denoise",
        0.0,
        1.0,
        "background noise removed from the voice",
    ),
    num(
        "voice.tune",
        0.0,
        1.0,
        "pitch correction to the music's key (1: hard, robotic)",
    ),
    num("voice.tuneSpeed", 0.0, 1.0, "how fast the correction snaps"),
    num("voice.pitch", -12.0, 12.0, "voice pitch shift in semitones"),
];

pub fn schema() -> Value {
    schema_of(
        PROPS,
        &serde_json::to_value(Sound::default()).unwrap_or_default(),
    )
}

impl Sound {
    /// Each property set from `changes` (nested or by path), within its range.
    pub fn merge(&mut self, changes: &Value) -> Vec<&'static str> {
        merge_props(self, PROPS, changes)
    }

    /// Every number inside its range.
    pub fn clamped(self) -> Self {
        let mut out = self;
        if let Ok(value) = serde_json::to_value(self) {
            merge_props(&mut out, PROPS, &value);
        }
        out
    }
}

// MARK: - Presets

pub const NONE: &str = "None";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundPreset {
    pub name: String,
    pub sound: Sound,
    #[serde(default, skip_serializing)]
    pub built_in: bool,
}

/// A style's own sound: its parts, patches and mix.
pub fn style_sound(style: Style) -> Sound {
    let mut s = Sound {
        on: true,
        ..Sound::default()
    };
    s.music.style = style;
    let p = &mut s.parts;
    let m = &mut s.mix;
    match style {
        Style::Ambient => {
            *p = Parts {
                drums: 0.0,
                bass: 0.45,
                bass_patch: BassPatch::Sub,
                chords: 0.45,
                chords_patch: ChordsPatch::Epiano,
                pad: 0.9,
                pad_patch: PadPatch::Glass,
                arp: 0.35,
                arp_patch: ArpPatch::Bell,
                lead: 0.25,
                lead_patch: LeadPatch::Soft,
                ..*p
            };
            s.music.energy = 0.3;
            s.music.complexity = 0.3;
            m.reverb = 0.75;
            m.delay = 0.4;
            m.brightness = 0.0;
            m.warmth = 0.3;
            m.punch = 0.1;
        }
        Style::Lofi => {
            s.music.swing = 0.55;
            m.brightness = -0.35;
            m.warmth = 0.75;
        }
        Style::Upbeat => {
            *p = Parts {
                drums: 0.85,
                kit: Kit::Punchy,
                bass: 0.75,
                bass_patch: BassPatch::Pluck,
                chords: 0.75,
                chords_patch: ChordsPatch::Piano,
                pad: 0.35,
                pad_patch: PadPatch::Warm,
                arp: 0.5,
                arp_patch: ArpPatch::Pluck,
                lead: 0.4,
                lead_patch: LeadPatch::Bell,
            };
            s.music.energy = 0.65;
            m.brightness = 0.2;
            m.warmth = 0.3;
            m.punch = 0.55;
        }
        Style::House => {
            *p = Parts {
                drums: 0.9,
                kit: Kit::Punchy,
                bass: 0.8,
                bass_patch: BassPatch::Fm,
                chords: 0.7,
                chords_patch: ChordsPatch::Stab,
                pad: 0.4,
                pad_patch: PadPatch::Warm,
                arp: 0.25,
                arp_patch: ArpPatch::Pluck,
                lead: 0.2,
                lead_patch: LeadPatch::Saw,
            };
            s.music.energy = 0.7;
            m.punch = 0.65;
            m.brightness = 0.1;
            m.warmth = 0.3;
        }
        Style::Synthwave => {
            *p = Parts {
                drums: 0.8,
                kit: Kit::Electro,
                bass: 0.85,
                bass_patch: BassPatch::Moog,
                chords: 0.45,
                chords_patch: ChordsPatch::Pluck,
                pad: 0.7,
                pad_patch: PadPatch::Warm,
                arp: 0.7,
                arp_patch: ArpPatch::Saw,
                lead: 0.55,
                lead_patch: LeadPatch::Saw,
            };
            m.reverb = 0.5;
            m.delay = 0.4;
            m.width = 0.85;
            m.brightness = 0.1;
            m.warmth = 0.4;
        }
        Style::Cinematic => {
            *p = Parts {
                drums: 0.7,
                kit: Kit::Epic,
                bass: 0.6,
                bass_patch: BassPatch::Sub,
                chords: 0.8,
                chords_patch: ChordsPatch::Strings,
                pad: 0.6,
                pad_patch: PadPatch::Choir,
                arp: 0.3,
                arp_patch: ArpPatch::Harp,
                lead: 0.4,
                lead_patch: LeadPatch::Brass,
            };
            s.music.energy = 0.5;
            s.music.ending = Ending::Ring;
            m.reverb = 0.75;
            m.width = 0.85;
            m.brightness = 0.0;
            m.warmth = 0.2;
            s.hits.transitions = 0.7;
        }
        Style::Trap => {
            *p = Parts {
                drums: 0.9,
                kit: Kit::Boom,
                bass: 0.9,
                bass_patch: BassPatch::Sub,
                chords: 0.4,
                chords_patch: ChordsPatch::Keys,
                pad: 0.4,
                pad_patch: PadPatch::Dark,
                arp: 0.4,
                arp_patch: ArpPatch::Bell,
                lead: 0.3,
                lead_patch: LeadPatch::Bell,
            };
            s.music.energy = 0.7;
            m.punch = 0.6;
            m.brightness = 0.0;
            m.warmth = 0.3;
        }
        Style::Dnb => {
            *p = Parts {
                drums: 0.9,
                kit: Kit::Punchy,
                bass: 0.85,
                bass_patch: BassPatch::Reese,
                chords: 0.4,
                chords_patch: ChordsPatch::Keys,
                pad: 0.6,
                pad_patch: PadPatch::Air,
                arp: 0.3,
                arp_patch: ArpPatch::Bell,
                lead: 0.3,
                lead_patch: LeadPatch::Soft,
            };
            s.music.energy = 0.8;
            m.punch = 0.6;
            m.warmth = 0.3;
            m.brightness = 0.1;
        }
        Style::Piano => {
            *p = Parts {
                drums: 0.0,
                bass: 0.0,
                chords: 0.9,
                chords_patch: ChordsPatch::Piano,
                pad: 0.25,
                pad_patch: PadPatch::Strings,
                arp: 0.0,
                lead: 0.6,
                lead_patch: LeadPatch::Piano,
                ..*p
            };
            s.music.energy = 0.35;
            m.reverb = 0.5;
            m.punch = 0.1;
            m.brightness = 0.0;
            m.warmth = 0.3;
            s.music.ending = Ending::Ring;
        }
        Style::Chiptune => {
            *p = Parts {
                drums: 0.8,
                kit: Kit::Chip,
                bass: 0.75,
                bass_patch: BassPatch::Chip,
                chords: 0.4,
                chords_patch: ChordsPatch::Chip,
                pad: 0.0,
                arp: 0.6,
                arp_patch: ArpPatch::Square,
                lead: 0.6,
                lead_patch: LeadPatch::Square,
                ..*p
            };
            s.music.energy = 0.7;
            m.reverb = 0.15;
            m.delay = 0.1;
            m.warmth = 0.0;
            m.brightness = 0.2;
            m.width = 0.3;
        }
    }
    s
}

pub fn style_title(style: Style) -> &'static str {
    match style {
        Style::Ambient => "Ambient",
        Style::Lofi => "Lo-fi",
        Style::Upbeat => "Upbeat",
        Style::House => "House",
        Style::Synthwave => "Synthwave",
        Style::Cinematic => "Cinematic",
        Style::Trap => "Trap",
        Style::Dnb => "Drum & bass",
        Style::Piano => "Piano",
        Style::Chiptune => "Chiptune",
    }
}

pub fn built_in() -> Vec<SoundPreset> {
    Style::ALL
        .iter()
        .map(|&style| SoundPreset {
            name: style_title(style).to_owned(),
            sound: style_sound(style),
            built_in: true,
        })
        .collect()
}

/// `studio-sound-presets.json` beside the config.
pub fn user_presets_path() -> PathBuf {
    super::environment::user_presets_path().with_file_name("studio-sound-presets.json")
}

pub fn load_user_presets(path: &Path) -> Vec<SoundPreset> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<SoundPreset>>(&bytes).ok())
        .unwrap_or_default()
}

fn write_user_presets(path: &Path, presets: Vec<SoundPreset>) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("json.partial");
    std::fs::write(&temp, serde_json::to_vec_pretty(&presets)?)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

pub fn save_user_preset(path: &Path, name: &str, sound: &Sound) -> anyhow::Result<()> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "A preset needs a name");
    anyhow::ensure!(!name.eq_ignore_ascii_case(NONE), "{NONE} is taken");
    let mut presets = load_user_presets(path);
    presets.retain(|p| p.name != name);
    presets.push(SoundPreset {
        name: name.to_owned(),
        sound: Sound { on: true, ..*sound },
        built_in: false,
    });
    write_user_presets(path, presets)
}

pub fn delete_user_preset(path: &Path, name: &str) -> anyhow::Result<bool> {
    let mut presets = load_user_presets(path);
    let before = presets.len();
    presets.retain(|p| p.name != name);
    if presets.len() == before {
        return Ok(false);
    }
    write_user_presets(path, presets)?;
    Ok(true)
}

pub fn all_presets(user: &Path) -> Vec<SoundPreset> {
    let mine = load_user_presets(user);
    let mut out: Vec<SoundPreset> = built_in()
        .into_iter()
        .map(|p| mine.iter().find(|m| m.name == p.name).cloned().unwrap_or(p))
        .collect();
    let added: Vec<SoundPreset> = mine
        .into_iter()
        .filter(|m| !out.iter().any(|p| p.name == m.name))
        .collect();
    out.extend(added);
    out
}

/// The sound for preset `name` (`None`: off), keeping the take (`seed`).
pub fn apply_preset(current: &Sound, name: &str, user: &Path) -> Option<Sound> {
    if name.eq_ignore_ascii_case(NONE) {
        return Some(Sound {
            on: false,
            ..*current
        });
    }
    all_presets(user)
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .map(|p| {
            let mut sound = p.sound;
            sound.on = true;
            sound.music.seed = current.music.seed;
            sound
        })
}

/// Which preset the sound is, if it is one (the take aside).
pub fn preset_name(sound: &Sound, presets: &[SoundPreset]) -> Option<String> {
    if !sound.on {
        return Some(NONE.to_owned());
    }
    let mut probe = *sound;
    presets.iter().rev().find_map(|p| {
        probe.music.seed = p.sound.music.seed;
        (p.sound == probe).then(|| p.name.clone())
    })
}

// MARK: - Words

/// What a description changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Described {
    pub sound: Sound,
    pub understood: Vec<String>,
    pub unknown: Vec<String>,
}

const STYLE_WORDS: &[(Style, &[&str])] = &[
    (
        Style::Dnb,
        &["dnb", "drum n bass", "drum'n'bass", "jungle", "liquid"],
    ),
    (
        Style::Lofi,
        &[
            "lofi",
            "lo fi",
            "chillhop",
            "lo-fi",
            "study beats",
            "jazzy hip hop",
            "chill",
        ],
    ),
    (
        Style::Ambient,
        &[
            "ambient",
            "atmospheric",
            "meditative",
            "calm",
            "relaxing",
            "soundscape",
        ],
    ),
    (
        Style::Upbeat,
        &[
            "upbeat",
            "happy",
            "corporate",
            "positive",
            "pop",
            "cheerful",
            "feel good",
            "uplifting",
        ],
    ),
    (Style::House, &["house", "dance", "club", "disco", "edm"]),
    (
        Style::Synthwave,
        &[
            "synthwave",
            "retrowave",
            "outrun",
            "80s",
            "eighties",
            "retro",
        ],
    ),
    (
        Style::Cinematic,
        &[
            "cinematic",
            "epic",
            "trailer",
            "orchestral",
            "film score",
            "dramatic",
        ],
    ),
    (Style::Trap, &["trap", "hip hop", "hiphop", "rap", "drill"]),
    (
        Style::Piano,
        &[
            "solo piano",
            "piano solo",
            "just piano",
            "only piano",
            "piano only",
        ],
    ),
    (
        Style::Chiptune,
        &[
            "chiptune",
            "8 bit",
            "8bit",
            "game boy",
            "gameboy",
            "nes",
            "video game",
            "arcade",
        ],
    ),
];

const NOTE_NAMES: &[(&str, u8)] = &[
    ("c", 0),
    ("c#", 1),
    ("db", 1),
    ("d", 2),
    ("d#", 3),
    ("eb", 3),
    ("e", 4),
    ("f", 5),
    ("f#", 6),
    ("gb", 6),
    ("g", 7),
    ("g#", 8),
    ("ab", 8),
    ("a", 9),
    ("a#", 10),
    ("bb", 10),
    ("b", 11),
];

fn level_of(sound: &Sound, path: &str) -> f32 {
    serde_json::to_value(sound)
        .ok()
        .and_then(|v| super::environment::at(&v, path).and_then(Value::as_f64))
        .unwrap_or(0.0) as f32
}

fn set_level(sound: &mut Sound, path: &str, value: f32) {
    sound.merge(&serde_json::json!({ path: value }));
}

fn set_choice(sound: &mut Sound, path: &str, value: &str) {
    sound.merge(&serde_json::json!({ path: value }));
}

fn range(path: &str) -> (f32, f32) {
    PROPS
        .iter()
        .find(|p| p.path == path)
        .and_then(|p| match p.kind {
            Kind::Number { min, max } => Some((min, max)),
            _ => None,
        })
        .unwrap_or((0.0, 1.0))
}

/// A number moved as the clause asks; `level` is at least what naming it sets.
fn adjust(sound: &mut Sound, path: &str, how: How, number: Option<(f32, Unit)>, level: f32) {
    let (min, max) = range(path);
    let value = level_of(sound, path);
    let step = (max - min) * 0.18;
    let new = match (number, how) {
        (Some((v, Unit::Percent)), _) => min + (max - min) * v / 100.0,
        (Some((v, _)), _) if max <= 1.0 && v > 1.0 => min + (max - min) * v / 100.0,
        (Some((v, _)), _) => v,
        (None, How::Off) => min.max(0.0).min(max),
        (None, How::Up(f)) => value + step * f,
        (None, How::Down(f)) => value - step * f,
        (None, How::Mention(f)) => value.max((level * f).min(max)),
    };
    set_level(sound, path, new.clamp(min, max));
}

/// `text` read into the sound: a style first, then clause by clause.
pub fn describe(text: &str, current: &Sound, presets: &[SoundPreset]) -> Described {
    let mut sound = *current;
    let mut understood = Vec::new();
    let mut unknown = Vec::new();
    let lower = format!(
        " {} ",
        text.to_lowercase()
            .replace(['\n', '\t'], " ")
            .replace("drum and bass", "dnb")
            .replace("drum & bass", "dnb")
            .replace("rock and roll", "rock")
    );
    let off = [
        "no music",
        "music off",
        "turn off the music",
        "silence",
        "no sound",
        "original audio",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if off {
        sound.on = false;
        return Described {
            sound,
            understood: vec!["the recording's own audio".into()],
            unknown,
        };
    }
    let mut style_words: Vec<String> = Vec::new();
    'styles: for (style, words) in STYLE_WORDS {
        for phrase in *words {
            if lower.contains(&format!(" {phrase} ")) || lower.contains(&format!(" {phrase},")) {
                let name = style_title(*style);
                if let Some(preset) = presets.iter().find(|p| p.name == name) {
                    let seed = sound.music.seed;
                    sound = preset.sound;
                    sound.music.seed = seed;
                } else {
                    sound = style_sound(*style);
                }
                understood.push(name.to_owned());
                for phrase in words.iter().filter(|p| lower.contains(&format!(" {p}"))) {
                    style_words.extend(phrase.split(' ').map(str::to_owned));
                }
                break 'styles;
            }
        }
    }
    if style_words.is_empty() {
        for preset in presets.iter().filter(|p| !p.built_in) {
            let name = preset.name.to_lowercase();
            if lower.contains(&format!(" {name} ")) {
                sound = preset.sound;
                understood.push(format!("{} preset", preset.name));
                style_words.extend(name.split(' ').map(str::to_owned));
                break;
            }
        }
    }
    sound.on = true;
    let normalized = lower
        .replace(" and ", ",")
        .replace(" with ", ",")
        .replace(" but ", ",")
        .replace(" then ", ",")
        .replace(" plus ", ",")
        .replace(';', ",")
        .replace(". ", ",");
    for text in normalized.split(',') {
        let mut c = Clause::new(text);
        for word in &style_words {
            if let Some(i) = c.words.iter().position(|w| w == word) {
                c.used[i] = true;
            }
        }
        read_clause(&mut c, &mut sound, &mut understood);
        for (word, used) in c.words.iter().zip(&c.used) {
            if !used
                && !FILLER.contains(&word.as_str())
                && !SOUND_FILLER.contains(&word.as_str())
                && !unknown.contains(word)
            {
                unknown.push(word.clone());
            }
        }
    }
    Described {
        sound: sound.clamped(),
        understood,
        unknown,
    }
}

/// Marks every one of `any` (single words or phrases) in the clause used; whether any was there.
fn grab(c: &mut Clause, any: &[&str]) -> bool {
    let mut found = false;
    for w in any {
        if w.contains(' ') {
            let parts: Vec<&str> = w.split(' ').collect();
            if parts.len() > c.words.len() {
                continue;
            }
            for start in 0..=c.words.len() - parts.len() {
                let at = start..start + parts.len();
                if c.words[at.clone()].iter().zip(&parts).all(|(a, b)| a == b)
                    && !c.used[at.clone()].iter().all(|u| *u)
                {
                    c.used[at].iter_mut().for_each(|u| *u = true);
                    found = true;
                }
            }
        } else {
            while c.take(&[w]).is_some() {
                found = true;
            }
        }
    }
    found
}

const SOUND_FILLER: &[&str] = &[
    "music",
    "song",
    "track",
    "sound",
    "sounds",
    "sounding",
    "beat",
    "beats",
    "tune",
    "part",
    "parts",
    "level",
    "volume",
    "mix",
    "playing",
    "plays",
    "play",
    "instrument",
    "instruments",
    "loud",
    "louder",
    "quiet",
    "quieter",
    "of",
    "the",
    "background",
];

fn read_clause(c: &mut Clause, s: &mut Sound, said: &mut Vec<String>) {
    // Tempo: "120 bpm", "faster", "slower".
    if let Some(i) = c.take(&["bpm", "tempo"]) {
        let number = c.number();
        let how = c.how();
        let base = if s.music.tempo > 0.0 {
            s.music.tempo
        } else {
            100.0
        };
        let tempo = match (number, how) {
            (Some((v, _)), _) => v,
            (None, How::Up(f)) => base * (1.0 + 0.1 * f),
            (None, How::Down(f)) => base * (1.0 - 0.1 * f),
            _ => base,
        };
        s.music.tempo = tempo.clamp(50.0, 180.0);
        said.push(format!("{} bpm", s.music.tempo.round()));
        let _ = i;
    }
    if grab(c, &["faster", "quicker", "uptempo"]) {
        let base = if s.music.tempo > 0.0 {
            s.music.tempo
        } else {
            110.0
        };
        s.music.tempo = (base * 1.12).clamp(50.0, 180.0);
        said.push("faster".into());
    }
    if grab(c, &["slower", "downtempo"]) {
        let base = if s.music.tempo > 0.0 {
            s.music.tempo
        } else {
            100.0
        };
        s.music.tempo = (base * 0.88).clamp(50.0, 180.0);
        said.push("slower".into());
    }

    // Key and mode: "in A minor", "C major", "dorian".
    for i in 0..c.words.len() {
        if c.used[i] {
            continue;
        }
        let w = c.words[i].as_str();
        let keyish = (i > 0 && c.words[i - 1] == "in")
            || matches!(
                c.words.get(i + 1).map(String::as_str),
                Some("major" | "minor" | "key")
            );
        if keyish && let Some((_, pitch)) = NOTE_NAMES.iter().find(|(n, _)| *n == w) {
            s.music.key = Key::from_pitch(*pitch);
            c.used[i] = true;
            said.push(format!("key of {}", s.music.key.name()));
        }
    }
    for (words, mode) in [
        (&["major"][..], Mode::Major),
        (&["minor"][..], Mode::Minor),
        (&["dorian"][..], Mode::Dorian),
        (&["mixolydian"][..], Mode::Mixolydian),
        (&["lydian", "dreamy"][..], Mode::Lydian),
        (&["phrygian", "exotic"][..], Mode::Phrygian),
        (
            &[
                "sad",
                "melancholic",
                "melancholy",
                "moody",
                "somber",
                "sombre",
                "minor-key",
            ][..],
            Mode::Minor,
        ),
        (&["bright", "joyful", "sunny"][..], Mode::Major),
    ] {
        if grab(c, words) {
            s.music.mode = mode;
            said.push(format!("{} mode", mode.name()));
        }
    }
    if grab(c, &["key"]) {
        // "key" alone: taken with the note above.
    }

    // Energy, complexity, swing.
    if grab(
        c,
        &["energy", "energetic", "intense", "driving", "hype", "hyped"],
    ) {
        let how = c.how();
        let number = c.number();
        adjust(s, "music.energy", how, number, 0.75);
        said.push(format!("energy {}%", (s.music.energy * 100.0).round()));
    }
    if grab(
        c,
        &[
            "calmer", "gentle", "gentler", "mellow", "laid", "relaxed", "chilled",
        ],
    ) {
        adjust(s, "music.energy", How::Down(1.0), None, 0.0);
        said.push("calmer".into());
    }
    if grab(c, &["simple", "simpler", "minimal", "sparse", "stripped"]) {
        adjust(s, "music.complexity", How::Down(1.5), None, 0.0);
        said.push("simpler".into());
    }
    if grab(
        c,
        &[
            "busy",
            "busier",
            "complex",
            "intricate",
            "detailed",
            "fills",
        ],
    ) {
        adjust(s, "music.complexity", How::Up(1.5), None, 0.0);
        said.push("busier".into());
    }
    if grab(
        c,
        &["swing", "swung", "shuffle", "shuffled", "groovy", "bouncy"],
    ) {
        let how = c.how();
        let number = c.number();
        adjust(s, "music.swing", how, number, 0.55);
        said.push("swing".into());
    }
    if grab(c, &["straight", "quantized", "unswung"]) {
        s.music.swing = 0.0;
        said.push("straight groove".into());
    }
    if grab(c, &["another", "different", "new", "variation", "reroll"])
        && grab(c, &["take", "version", "melody", "one", "variation"])
        || c.take_phrase("try again")
    {
        s.music.seed = (s.music.seed % 999.0) + 1.0;
        said.push(format!("take {}", s.music.seed));
    }
    if grab(c, &["follow", "sync", "synced", "aligned"]) {
        let how = c.how();
        adjust(s, "music.follow", how, None, 0.9);
        said.push("follows the video".into());
    }

    // Ending.
    if c.take_phrase("fade out") || grab(c, &["fade", "fades"]) {
        s.music.ending = Ending::Fade;
        said.push("fades out".into());
    }
    if c.take_phrase("end on a hit") || grab(c, &["stinger", "button"]) {
        s.music.ending = Ending::Hit;
        said.push("ends on a hit".into());
    }
    if c.take_phrase("ring out") {
        s.music.ending = Ending::Ring;
        said.push("rings out".into());
    }

    // Instruments: a patch named sets the part and brings it in.
    let patch_words: &[(&str, &str, &[&str])] = &[
        ("parts.kit", "boom", &["808", "808s", "boomy"]),
        ("parts.kit", "studio", &["acoustic", "live", "real"]),
        (
            "parts.kit",
            "dusty",
            &["dusty", "vinyl", "boom bap", "boombap"],
        ),
        ("parts.kit", "electro", &["electro", "drum machine", "linn"]),
        ("parts.kit", "epic", &["taiko", "toms", "war"]),
        ("parts.kit", "punchy", &["punchy", "909", "tight"]),
        ("parts.bassPatch", "acid", &["acid", "303", "squelchy"]),
        ("parts.bassPatch", "reese", &["reese", "wobble", "growl"]),
        ("parts.bassPatch", "sub", &["sub", "subby"]),
        (
            "parts.bassPatch",
            "finger",
            &["upright", "electric bass", "bass guitar", "fingered"],
        ),
        ("parts.bassPatch", "moog", &["moog", "analog bass"]),
        ("parts.chordsPatch", "piano", &["piano", "pianos", "keys"]),
        (
            "parts.chordsPatch",
            "epiano",
            &["rhodes", "electric piano", "wurli", "wurlitzer", "epiano"],
        ),
        ("parts.chordsPatch", "organ", &["organ", "hammond"]),
        (
            "parts.chordsPatch",
            "guitar",
            &["guitar", "guitars", "acoustic guitar"],
        ),
        ("parts.chordsPatch", "stab", &["stabs", "stab"]),
        ("parts.padPatch", "choir", &["choir", "voices", "vocal pad"]),
        (
            "parts.padPatch",
            "strings",
            &["strings", "string", "orchestra", "violins", "cellos"],
        ),
        ("parts.padPatch", "glass", &["glassy", "crystal", "shimmer"]),
        ("parts.padPatch", "warm", &["pad", "pads"]),
        ("parts.padPatch", "air", &["airy", "breathy"]),
        (
            "parts.arpPatch",
            "marimba",
            &["marimba", "mallets", "xylophone"],
        ),
        ("parts.arpPatch", "harp", &["harp"]),
        (
            "parts.arpPatch",
            "pluck",
            &[
                "arp",
                "arps",
                "arpeggio",
                "arpeggios",
                "arpeggiated",
                "plucks",
            ],
        ),
        ("parts.leadPatch", "flute", &["flute", "flutes", "woodwind"]),
        (
            "parts.leadPatch",
            "brass",
            &["brass", "horns", "trumpet", "trumpets"],
        ),
        (
            "parts.leadPatch",
            "bell",
            &["bell", "bells", "glockenspiel", "chimes"],
        ),
        (
            "parts.leadPatch",
            "saw",
            &["synth lead", "lead synth", "saw lead"],
        ),
        (
            "parts.leadPatch",
            "soft",
            &["melody", "lead", "tune", "hook"],
        ),
    ];
    for (path, value, words) in patch_words {
        if !grab(c, words) {
            continue;
        }
        let how = c.how();
        let level_path = match *path {
            "parts.kit" => "parts.drums",
            "parts.bassPatch" => "parts.bass",
            "parts.chordsPatch" => "parts.chords",
            "parts.padPatch" => "parts.pad",
            "parts.arpPatch" => "parts.arp",
            _ => "parts.lead",
        };
        if how != How::Off
            && !(matches!(*value, "warm" | "soft" | "pluck") && level_of(s, level_path) > 0.05)
        {
            set_choice(s, path, value);
        }
        adjust(s, level_path, how, None, 0.6);
        said.push(if how == How::Off {
            format!("no {}", level_path.trim_start_matches("parts."))
        } else {
            format!("{value} {}", level_path.trim_start_matches("parts."))
        });
    }
    for (words, path) in [
        (
            &["drums", "drum", "percussion", "kick", "kicks", "beat"][..],
            "parts.drums",
        ),
        (&["bass", "bassline", "low end", "lows"][..], "parts.bass"),
        (&["chords", "chord", "harmony"][..], "parts.chords"),
        (&["leads", "melodies", "melody"][..], "parts.lead"),
    ] {
        if grab(c, words) {
            let how = c.how();
            let number = c.number();
            adjust(s, path, how, number, 0.7);
            said.push(match how {
                How::Off => format!("no {}", path.trim_start_matches("parts.")),
                How::Down(_) => format!("less {}", path.trim_start_matches("parts.")),
                _ => format!("more {}", path.trim_start_matches("parts.")),
            });
        }
    }

    // Sound effects.
    for (words, path, what) in [
        (
            &["click", "clicks", "ticks", "tick"][..],
            "hits.clicks",
            "click sounds",
        ),
        (
            &["typing", "keyboard", "keystrokes", "keypresses"][..],
            "hits.keys",
            "typing sounds",
        ),
        (
            &["whoosh", "whooshes", "swoosh", "swooshes", "zooms", "zoom"][..],
            "hits.zooms",
            "whooshes on zooms",
        ),
        (
            &[
                "riser",
                "risers",
                "impact",
                "impacts",
                "transitions",
                "transition",
                "drops",
                "drop",
                "builds",
                "build",
            ][..],
            "hits.transitions",
            "risers and impacts",
        ),
        (
            &["scribble", "pen", "drawing", "ink"][..],
            "hits.ink",
            "pen sounds",
        ),
    ] {
        if grab(c, words) {
            let how = c.how();
            let number = c.number();
            adjust(s, path, how, number, 0.6);
            said.push(if how == How::Off {
                format!("no {what}")
            } else {
                what.to_owned()
            });
        }
    }
    if c.take_phrase("sound effects") || grab(c, &["sfx", "effects"]) {
        let how = c.how();
        for path in ["hits.clicks", "hits.zooms", "hits.transitions"] {
            adjust(s, path, how, None, 0.5);
        }
        said.push(if how == How::Off {
            "no sound effects".into()
        } else {
            "sound effects".into()
        });
    }

    // Voice.
    let voice_named = c.has(&["voice", "vocals", "vocal", "narration", "talking", "speech"]);
    if grab(
        c,
        &["autotune", "auto-tune", "autotuned", "t-pain", "tpain"],
    ) || c.take_phrase("auto tune")
        || c.take_phrase("pitch correction")
    {
        let how = c.how();
        let number = c.number();
        adjust(s, "voice.tune", how, number, 0.8);
        // How hard it snaps: "hard auto-tune" is the robotic effect, "subtle" only nudges.
        if grab(c, &["hard", "heavy", "strong", "extreme", "full"]) {
            s.voice.tune = 1.0;
            s.voice.tune_speed = 1.0;
        } else if grab(c, &["subtle", "light", "gentle", "slight", "natural"]) {
            s.voice.tune = 0.4;
            s.voice.tune_speed = 0.3;
        }
        said.push(if how == How::Off {
            "no auto-tune".into()
        } else {
            "auto-tune".into()
        });
    }
    for (words, chain) in [
        (
            &["robot", "robotic", "vocoder", "android"][..],
            VoiceChain::Robot,
        ),
        (&["radio", "walkie"][..], VoiceChain::Radio),
        (
            &["telephone", "phone", "phonecall"][..],
            VoiceChain::Telephone,
        ),
        (
            &["broadcast", "podcast", "announcer"][..],
            VoiceChain::Broadcast,
        ),
        (&["warm", "warmer", "intimate"][..], VoiceChain::Warm),
        (&["clean", "natural"][..], VoiceChain::Clean),
        (&["raw", "unprocessed", "untouched"][..], VoiceChain::Off),
    ] {
        if (voice_named || chain != VoiceChain::Warm) && grab(c, words) {
            if chain == VoiceChain::Warm && !voice_named {
                continue;
            }
            s.voice.chain = chain;
            said.push(format!("{} voice", chain.name()));
        }
    }
    if grab(c, &["denoise", "denoised", "noisy", "hiss", "hum"])
        || c.take_phrase("noise reduction")
        || c.take_phrase("background noise")
    {
        let how = c.how();
        let how = if c.has(&["noisy", "hiss", "hum"]) {
            How::Up(1.5)
        } else {
            how
        };
        adjust(s, "voice.denoise", how, None, 0.7);
        said.push("noise reduction".into());
    }
    if grab(c, &["deeper", "lower-pitched"]) {
        s.voice.pitch = (s.voice.pitch - 3.0).clamp(-12.0, 12.0);
        said.push("deeper voice".into());
    }
    if grab(c, &["chipmunk", "squeaky", "helium"]) {
        s.voice.pitch = 7.0;
        said.push("chipmunk voice".into());
    }
    if voice_named {
        c.take(&["voice", "vocals", "vocal", "narration", "talking", "speech"]);
        if c.has(&["louder", "up", "forward", "clearer"]) {
            adjust(s, "mix.voice", How::Up(1.0), None, 0.0);
            said.push("louder voice".into());
        } else if c.has(&["quieter", "softer", "lower", "down"]) {
            adjust(s, "mix.voice", How::Down(1.0), None, 0.0);
            said.push("quieter voice".into());
        }
        for w in [
            "louder", "forward", "clearer", "quieter", "softer", "lower", "up", "down",
        ] {
            c.take(&[w]);
        }
    }
    if grab(c, &["duck", "ducking", "ducks", "dip", "sidechain"]) {
        let how = c.how();
        adjust(s, "mix.ducking", how, None, 0.75);
        said.push("ducking".into());
    }

    // Mix.
    for (words, path, what, level) in [
        (
            &[
                "reverb",
                "reverby",
                "spacious",
                "roomy",
                "hall",
                "cathedral",
                "wet",
            ][..],
            "mix.reverb",
            "reverb",
            0.65,
        ),
        (
            &["delay", "echo", "echoes", "echoey"][..],
            "mix.delay",
            "echo",
            0.45,
        ),
        (
            &["wide", "wider", "stereo", "spacey"][..],
            "mix.width",
            "wide",
            0.9,
        ),
        (
            &["warmth", "tape", "saturated", "analog", "vintage", "lush"][..],
            "mix.warmth",
            "warmth",
            0.75,
        ),
        (
            &[
                "punch",
                "punchy",
                "punchier",
                "compressed",
                "tight",
                "hard-hitting",
            ][..],
            "mix.punch",
            "punch",
            0.7,
        ),
    ] {
        if grab(c, words) {
            let how = c.how();
            let number = c.number();
            adjust(s, path, how, number, level);
            said.push(if how == How::Off {
                format!("no {what}")
            } else {
                what.to_owned()
            });
        }
    }
    if grab(c, &["dry"]) {
        s.mix.reverb = 0.05;
        s.mix.delay = 0.0;
        said.push("dry".into());
    }
    if grab(c, &["mono", "narrow"]) {
        s.mix.width = 0.0;
        said.push("mono".into());
    }
    if grab(c, &["brighter", "crisp", "crisper", "sparkly", "airy"]) {
        adjust(s, "mix.brightness", How::Up(1.0), None, 0.0);
        said.push("brighter".into());
    }
    if grab(
        c,
        &["darker", "muffled", "murky", "dull", "lofi-ish", "warmer"],
    ) {
        adjust(s, "mix.brightness", How::Down(1.0), None, 0.0);
        said.push("darker".into());
    }
    if grab(c, &["dark"]) {
        s.music.mode = Mode::Minor;
        adjust(s, "mix.brightness", How::Down(0.7), None, 0.0);
        said.push("dark".into());
    }
    if grab(c, &["lufs"]) {
        if let Some((v, _)) = c.number() {
            s.mix.loudness = (-v.abs()).clamp(-24.0, -9.0);
            said.push(format!("{} LUFS", s.mix.loudness));
        }
    }
    if c.has(&["music"])
        && grab(
            c,
            &[
                "louder", "quieter", "softer", "lower", "higher", "up", "down",
            ],
        )
    {
        let up = c.has(&["louder", "higher", "up"]) || c.words.iter().any(|w| w == "louder");
        let how = if up { How::Up(1.0) } else { How::Down(1.0) };
        adjust(s, "mix.music", how, None, 0.0);
        said.push(if up {
            "louder music".into()
        } else {
            "quieter music".into()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Described {
        describe(text, &Sound::default(), &built_in())
    }

    #[test]
    fn every_property_has_a_path_and_defaults_in_range() {
        let value = serde_json::to_value(Sound::default()).unwrap();
        for prop in PROPS {
            let v = super::super::environment::at(&value, prop.path)
                .unwrap_or_else(|| panic!("{} missing", prop.path));
            if let Kind::Number { min, max } = prop.kind {
                let n = v.as_f64().unwrap() as f32;
                assert!((min..=max).contains(&n), "{} = {n}", prop.path);
            }
        }
        assert_eq!(Sound::default().clamped(), Sound::default());
    }

    #[test]
    fn styles_are_presets_and_found_again() {
        let presets = built_in();
        assert_eq!(presets.len(), Style::ALL.len());
        for preset in &presets {
            assert_eq!(preset.sound, preset.sound.clamped(), "{}", preset.name);
            assert_eq!(
                preset_name(&preset.sound, &presets).as_deref(),
                Some(preset.name.as_str())
            );
        }
        let off =
            apply_preset(&style_sound(Style::House), NONE, Path::new("/nonexistent")).unwrap();
        assert!(!off.on);
    }

    #[test]
    fn presets_save_and_delete() {
        let dir = std::env::temp_dir().join(format!("scrawl-sound-presets-{}", std::process::id()));
        let path = dir.join("studio-sound-presets.json");
        let mut mine = style_sound(Style::Trap);
        mine.mix.reverb = 0.9;
        save_user_preset(&path, "Late night", &mine).unwrap();
        let all = all_presets(&path);
        assert!(all.iter().any(|p| p.name == "Late night" && !p.built_in));
        assert_eq!(preset_name(&mine, &all).as_deref(), Some("Late night"));
        assert!(delete_user_preset(&path, "Late night").unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sentence_sets_style_key_tempo_and_parts() {
        let d = read(
            "chill lofi in A minor at 85 bpm with rhodes, no drums in it, more reverb and autotune my voice",
        );
        assert!(d.sound.on);
        assert_eq!(d.sound.music.style, Style::Lofi);
        assert_eq!(d.sound.music.key, Key::A);
        assert_eq!(d.sound.music.mode, Mode::Minor);
        assert_eq!(d.sound.music.tempo, 85.0);
        assert_eq!(d.sound.parts.chords_patch, ChordsPatch::Epiano);
        assert_eq!(d.sound.parts.drums, 0.0);
        assert!(d.sound.mix.reverb > style_sound(Style::Lofi).mix.reverb);
        assert!(d.sound.voice.tune >= 0.8);
        assert!(d.unknown.is_empty(), "{:?}", d.unknown);
    }

    #[test]
    fn drum_and_bass_is_a_style_and_effects_turn_off() {
        let d = read("drum and bass, no click sounds, whooshes on zooms, robot voice");
        assert_eq!(d.sound.music.style, Style::Dnb);
        assert_eq!(d.sound.hits.clicks, 0.0);
        assert!(d.sound.hits.zooms >= 0.6);
        assert_eq!(d.sound.voice.chain, VoiceChain::Robot);
        let d = read("hard autotune on my voice, robot voice");
        assert_eq!(d.sound.voice.tune, 1.0);
        assert_eq!(d.sound.voice.chain, VoiceChain::Robot);
        assert!(d.unknown.is_empty(), "{:?}", d.unknown);
    }

    #[test]
    fn no_music_turns_it_off_and_unknown_words_come_back() {
        assert!(!read("no music please").sound.on);
        let d = read("upbeat with a kazoo");
        assert_eq!(d.sound.music.style, Style::Upbeat);
        assert_eq!(d.unknown, vec!["kazoo".to_owned()]);
    }

    #[test]
    fn keys_by_pitch() {
        assert_eq!(Key::C.pitch(), Some(0));
        assert_eq!(Key::B.pitch(), Some(11));
        assert_eq!(Key::Auto.pitch(), None);
        assert_eq!(Key::from_pitch(9), Key::A);
    }
}
