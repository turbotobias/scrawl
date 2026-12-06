//! Films: Scrawl Studio's Make. The person gives a brief (their words, and whatever they drop
//! in: recordings, clips, pictures, a song, notes) and Studio makes the video, following the
//! video template: one idea, a shape drawn before anything is made (a steady line, one break,
//! a landing), a score whose every length is computed from the template's numbers, and cuts on
//! the music's beat. Everything Studio already does is used: a recording plays as its story cut
//! with its Studio look (camera, frame, world), the music is written for the film with its drop
//! on the break, or the person's song is laid so its own drop lands there.
//!
//! A film is a folder in `~/Movies/Scrawl Studio`: `brief.json` (what was given), `materials/`
//! (copies of what was dropped; a recording stays where Scrawl keeps it), `score.md` (the
//! template's hand-over: idea, shape, score, casting, the timing pass that is the person's),
//! `film.json` (what the helper renders, which an agent may edit and render again) and
//! `film.mp4`. Times are film time, ms, unless a name says otherwise.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::Wallpaper;
use super::sound::Style;
use super::story::{BeatKind, Segment, Story};

pub const BRIEF: &str = "brief.json";
pub const SCORE: &str = "score.md";
pub const PLAN: &str = "film.json";
pub const FILM: &str = "film.mp4";
const MATERIALS: &str = "materials";
const SHOTS: &str = "shots";

/// Where films are made: `SCRAWL_FILMS_DIR`, else `~/Movies/Scrawl Studio`.
pub fn films_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SCRAWL_FILMS_DIR") {
        return PathBuf::from(dir);
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Movies/Scrawl Studio")
}

// MARK: - The brief

/// The shape of the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Frame {
    /// 16:9, for a README, a site or a talk.
    #[default]
    Wide,
    /// 9:16, for a phone.
    Tall,
    Square,
}

impl Frame {
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Wide => (1920, 1080),
            Self::Tall => (1080, 1920),
            Self::Square => (1080, 1080),
        }
    }

    fn aspect(self) -> super::Aspect {
        match self {
            Self::Wide => super::Aspect::Wide,
            Self::Tall => super::Aspect::Vertical,
            Self::Square => super::Aspect::Square,
        }
    }
}

/// What a dropped thing is, by what it is (a Scrawl capture) or its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A Scrawl capture (`.scrawl`): it plays as its story, with its Studio look.
    Recording,
    Video,
    Picture,
    /// Music: the film is cut to it.
    Song,
    /// Text: its lines join the brief's words.
    Words,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Self> {
        if path.is_dir() {
            let bundle = path.extension().is_some_and(|e| e == "scrawl")
                || path.join("scrawl.json").is_file();
            return bundle.then_some(Self::Recording);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "mp4" | "mov" | "m4v" | "webm" | "avi" | "mkv" => Self::Video,
            "png" | "jpg" | "jpeg" | "heic" | "heif" | "gif" | "webp" | "tif" | "tiff" | "bmp" => {
                Self::Picture
            }
            "mp3" | "m4a" | "wav" | "aif" | "aiff" | "aac" | "flac" | "caf" | "ogg" => Self::Song,
            "txt" | "md" | "markdown" | "text" => Self::Words,
            _ => return None,
        })
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Video => "clip",
            Self::Picture => "picture",
            Self::Song => "song",
            Self::Words => "notes",
        }
    }
}

/// Which side of a before and now a material is: the same screen on the build before a change,
/// or on the build with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Before,
    Now,
}

impl Role {
    /// From a file's name: the word `before` makes it the before; `after` or `now` the now
    /// (`jobs-before.th.mp4`, `tell.now.mp4`, `After.png`).
    pub fn of_name(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        if words.contains(&"before") {
            Some(Self::Before)
        } else if words.iter().any(|w| *w == "after" || *w == "now") {
            Some(Self::Now)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Material {
    /// Inside the film's folder (`materials/…`), or absolute for a recording Scrawl keeps.
    pub path: PathBuf,
    pub kind: Kind,
    /// The before or the now of a before and now; none: footage like any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Brief {
    /// What the person wrote: the idea, lines for the screen, an ask, a name. A line starting
    /// `music:` or `look:` describes the sound or the world instead and is never shown.
    pub words: String,
    /// About how long, in seconds; none: as long as the materials need.
    pub length_s: Option<u32>,
    pub frame: Frame,
    /// The end leads back into the start, with no cards to close it.
    pub loops: bool,
    /// The colours of the cards.
    pub look: Wallpaper,
    pub materials: Vec<Material>,
    pub created_ms: u64,
    /// The preset that directs the film (`director::presets`): a guide an agent follows to
    /// rewrite Studio's own score. None: Studio's rules alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// The two labels over a before and now, in the film's language; none: Before and Now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<[String; 2]>,
}

impl Default for Brief {
    fn default() -> Self {
        Self {
            words: String::new(),
            length_s: None,
            frame: Frame::Wide,
            loops: false,
            look: Wallpaper::Dusk,
            materials: Vec::new(),
            created_ms: crate::now_epoch_ms(),
            preset: None,
            labels: None,
        }
    }
}

impl Brief {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(BRIEF);
        let bytes =
            std::fs::read(&path).with_context(|| format!("No brief at {}", path.display()))?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("Unreadable brief {}", path.display()))
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(BRIEF);
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&partial, &path)?;
        Ok(())
    }

    /// Where a material is on disk.
    pub fn resolve(&self, dir: &Path, material: &Material) -> PathBuf {
        if material.path.is_absolute() {
            material.path.clone()
        } else {
            dir.join(&material.path)
        }
    }
}

/// A new film folder in `parent`, named for now: `2026-12-06 14.32`.
pub fn create(parent: &Path, brief: &Brief) -> Result<PathBuf> {
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Could not create {}", parent.display()))?;
    let stamp = local_stamp(brief.created_ms);
    let mut dir = parent.join(&stamp);
    let mut n = 2;
    while dir.exists() {
        dir = parent.join(format!("{stamp} {n}"));
        n += 1;
    }
    brief.save(&dir)?;
    Ok(dir)
}

/// `YYYY-MM-DD HH.MM` in local time.
fn local_stamp(ms: u64) -> String {
    let secs = (ms / 1_000) as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which outlives the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    format!(
        "{:04}-{:02}-{:02} {:02}.{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// Adds things to the film at `dir`: a Scrawl capture is referenced where it is, anything else
/// is copied into `materials/` (a clone on APFS, so it costs nothing) so the film keeps working
/// when the original moves. Text files join the words. A name with `before`, `after` or `now`
/// in it makes the thing that side of a before and now. Returns what was added, or why not.
pub fn add(dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    add_as(dir, paths, None)
}

/// [`add`], with every footage given `role` whatever its name says.
pub fn add_as(dir: &Path, paths: &[PathBuf], role: Option<Role>) -> Result<Vec<String>> {
    let mut brief = Brief::load(dir)?;
    let mut said = Vec::new();
    for path in paths {
        let Some(kind) = Kind::of(path) else {
            said.push(format!(
                "Left out {}: not a recording, clip, picture, song or text",
                path.display()
            ));
            continue;
        };
        let footage = matches!(kind, Kind::Recording | Kind::Video | Kind::Picture);
        let role = role.or_else(|| Role::of_name(path)).filter(|_| footage);
        let side = match role {
            Some(Role::Before) => " (the before)",
            Some(Role::Now) => " (the now)",
            None => "",
        };
        if kind == Kind::Recording {
            let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            said.push(format!("Added a recording: {}{side}", path_name(&path)));
            match brief.materials.iter_mut().find(|m| m.path == path) {
                Some(m) => m.role = role.or(m.role),
                None => brief.materials.push(Material { path, kind, role }),
            }
            continue;
        }
        if kind == Kind::Words {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("Could not read {}", path.display()))?;
            if !brief.words.trim().is_empty() {
                brief.words.push('\n');
            }
            brief.words.push_str(text.trim());
            said.push(format!("Added the words of {}", path_name(path)));
            continue;
        }
        let materials = dir.join(MATERIALS);
        std::fs::create_dir_all(&materials)?;
        let name = path.file_name().context("A file with no name")?;
        let mut to = materials.join(name);
        let mut n = 2;
        while to.exists() {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            to = materials.join(format!("{stem} {n}.{ext}"));
            n += 1;
        }
        copy(path, &to)?;
        let relative = to.strip_prefix(dir).unwrap_or(&to).to_path_buf();
        brief.materials.push(Material {
            path: relative,
            kind,
            role,
        });
        said.push(format!("Added a {}: {}{side}", kind.noun(), path_name(&to)));
    }
    brief.save(dir)?;
    Ok(said)
}

fn path_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A copy-on-write clone where the disk allows it (`cp -c`), else a plain copy.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let cloned = std::process::Command::new("/bin/cp")
        .arg("-c")
        .arg(from)
        .arg(to)
        .status()
        .is_ok_and(|s| s.success());
    if !cloned {
        std::fs::copy(from, to)
            .with_context(|| format!("Could not copy {} into the film", from.display()))?;
    }
    Ok(())
}

// MARK: - The words

/// What the brief's words say, sorted into the parts a film uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    /// The idea in one sentence: the first thing said.
    pub idea: String,
    /// A title short enough for the screen (seven words or fewer).
    pub title: Option<String>,
    /// Lines for the screen, in order.
    pub lines: Vec<String>,
    /// What to do next: a line that asks, or carries an address.
    pub ask: Option<String>,
    /// A name to sign off with.
    pub name: Option<String>,
    /// `music:` lines, for the sound.
    pub music: Vec<String>,
    /// `look:` lines, for the world a recording sits in.
    pub look: Vec<String>,
}

const TITLE_WORDS: usize = 7;
const LINE_WORDS: usize = 10;
const ASKING: &[&str] = &[
    "try",
    "get",
    "download",
    "install",
    "visit",
    "star",
    "join",
    "sign",
    "book",
    "watch",
    "read",
    "follow",
    "buy",
    "see",
    "use",
    "open",
    "run",
    "grab",
    "start",
    "subscribe",
];

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn looks_like_address(text: &str) -> bool {
    text.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '/' && c != ':');
        w.starts_with("http")
            || w.contains("github.com")
            || [
                ".com", ".dev", ".io", ".app", ".org", ".net", ".ai", ".so", ".sh",
            ]
            .iter()
            .any(|tld| w.ends_with(tld) && w.len() > tld.len() + 1)
    })
}

fn asks(text: &str) -> bool {
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_lowercase();
    ASKING.contains(&first.as_str()) || looks_like_address(text)
}

/// Sentences of a line: split after `.`, `!` or `?` followed by a space.
fn sentences(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = line.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        current.push(*c);
        let ends =
            matches!(c, '.' | '!' | '?') && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        // "e.g." and an address's dots are not ends.
        if ends
            && !current.trim_end().ends_with("e.g.")
            && !looks_like_address(&current_last_word(&current))
        {
            let s = current.trim().to_string();
            if !s.is_empty() {
                out.push(s);
            }
            current.clear();
        }
    }
    let s = current.trim().to_string();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

fn current_last_word(s: &str) -> String {
    s.split_whitespace()
        .last()
        .unwrap_or("")
        .trim_end_matches(['.', '!', '?'])
        .to_string()
}

/// A line too long to read in one go, split at a comma, colon or dash near its middle; else
/// kept whole (the score then gives it the time it needs).
fn screen_lines(sentence: &str) -> Vec<String> {
    if word_count(sentence) <= LINE_WORDS {
        return vec![sentence.to_string()];
    }
    let words: Vec<&str> = sentence.split_whitespace().collect();
    let middle = words.len() / 2;
    let split = (1..words.len())
        .filter(|&i| words[i - 1].ends_with([',', ';', ':']) || words[i] == "—" || words[i] == "-")
        .min_by_key(|&i| i.abs_diff(middle));
    match split {
        Some(i) => {
            let (a, b) = words.split_at(i);
            let b: Vec<&str> = b
                .iter()
                .copied()
                .filter(|w| *w != "—" && *w != "-")
                .collect();
            let mut out = screen_lines(a.join(" ").trim_end_matches([',', ';', ':']));
            out.extend(screen_lines(&b.join(" ")));
            out
        }
        None => vec![sentence.to_string()],
    }
}

fn trim_end_punct(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', ';', ','])
        .trim()
        .to_string()
}

/// Sorts the brief's words (and any text dropped in) into an idea, a title, lines, an ask and
/// a name.
pub fn read_words(text: &str) -> Words {
    let mut out = Words::default();
    let mut said: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches(['-', '*', '•']).trim();
        if line.is_empty() || line.starts_with('#') && word_count(line) == 1 {
            continue;
        }
        let lower = line.to_lowercase();
        if let Some(rest) = lower
            .strip_prefix("music:")
            .or_else(|| lower.strip_prefix("sound:"))
        {
            out.music.push(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = lower
            .strip_prefix("look:")
            .or_else(|| lower.strip_prefix("world:"))
        {
            out.look.push(rest.trim().to_string());
            continue;
        }
        let line = line.trim_start_matches('#').trim();
        said.extend(sentences(line));
    }
    if said.is_empty() {
        return out;
    }
    out.idea = said[0].clone();
    // A short last line that isn't an ask is a name to sign off with ("Scrawl Studio").
    if said.len() > 1
        && let Some(last) = said.last()
        && word_count(last) <= 3
        && !asks(last)
        && !last.ends_with(['.', '!', '?'])
    {
        out.name = said.pop();
    }
    if let Some(i) = said.iter().rposition(|s| asks(s))
        && i > 0
    {
        out.ask = Some(trim_end_punct(&said.remove(i)));
    }
    let first = said.remove(0);
    if word_count(&first) <= TITLE_WORDS {
        out.title = Some(trim_end_punct(&first));
    } else {
        // Its first clause can carry the title; the whole sentence still reads as a line.
        let clause = first
            .split([':', '—', ',', ';'])
            .next()
            .map(trim_end_punct)
            .filter(|c| (2..=TITLE_WORDS).contains(&word_count(c)));
        match clause {
            Some(clause) => {
                out.title = Some(clause.clone());
                let rest = first[first.find(clause.as_str()).map_or(0, |i| i + clause.len())..]
                    .trim_start_matches([':', '—', ',', ';', ' '])
                    .to_string();
                if word_count(&rest) > 1 {
                    out.lines.extend(screen_lines(&trim_end_punct(&rest)));
                }
            }
            None => out.lines.extend(screen_lines(&trim_end_punct(&first))),
        }
    }
    for s in said {
        out.lines.extend(screen_lines(&trim_end_punct(&s)));
    }
    out
}

// MARK: - Reading the materials

/// What a recording holds for a film.
#[derive(Clone, Debug)]
pub struct RecordingRead {
    pub material: usize,
    pub title: String,
    pub duration_ms: u64,
    pub story: Story,
    /// Where someone speaks, on the story's clock.
    pub speech: Vec<(u64, u64)>,
}

#[derive(Clone, Debug)]
pub struct VideoRead {
    pub material: usize,
    pub name: String,
    pub duration_ms: u64,
    /// How much the picture changes, sampled: time, mean difference (0–1).
    pub motion: Vec<(u64, f32)>,
}

#[derive(Clone, Debug)]
pub struct PictureRead {
    pub material: usize,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct SongRead {
    pub material: usize,
    pub name: String,
    pub duration_ms: u64,
    pub tempo: f32,
    pub first_beat_ms: f64,
    /// Loudness per bar, 0..1.
    pub energy: Vec<f32>,
}

#[derive(Clone, Debug)]
pub enum Footage {
    Recording(RecordingRead),
    Video(VideoRead),
    Picture(PictureRead),
}

/// Everything read from the brief: its words, and its materials in the person's order.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub words: Words,
    pub footage: Vec<Footage>,
    pub song: Option<SongRead>,
    /// What could not be read, said plainly.
    pub skipped: Vec<String>,
}

/// About how long the cards around the footage take, to leave the footage the rest of a
/// target length.
const CARDS_MS: u64 = 5_000;

/// Reads every material (the helper probes videos, reads how they move and listens to the
/// song). `say` gets a line for each.
pub fn read(dir: &Path, brief: &Brief, say: &mut dyn FnMut(&str)) -> Read {
    let mut out = Read {
        words: read_words(&brief.words),
        ..Read::default()
    };
    let recordings = brief
        .materials
        .iter()
        .filter(|m| m.kind == Kind::Recording)
        .count()
        .max(1) as u64;
    // A target length shares out among the recordings, after the cards.
    let budget = brief
        .length_s
        .map(|s| (u64::from(s) * 1_000).saturating_sub(CARDS_MS).max(4_000) / recordings);
    for (i, material) in brief.materials.iter().enumerate() {
        let path = brief.resolve(dir, material);
        let name = path_name(&path);
        match material.kind {
            Kind::Recording => {
                say(&format!("Reading the recording {name}"));
                match read_recording(i, &path, budget) {
                    Ok(r) => out.footage.push(Footage::Recording(r)),
                    Err(e) => out.skipped.push(format!("{name}: {e:#}")),
                }
            }
            Kind::Video => {
                say(&format!("Watching {name}"));
                match crate::helper::probe(&path) {
                    Ok(probe) => out.footage.push(Footage::Video(VideoRead {
                        material: i,
                        name,
                        duration_ms: probe.duration_ms,
                        motion: super::story::motion(&path),
                    })),
                    Err(e) => out.skipped.push(format!("{name}: {e:#}")),
                }
            }
            Kind::Picture => out
                .footage
                .push(Footage::Picture(PictureRead { material: i, name })),
            Kind::Song => {
                if out.song.is_some() {
                    out.skipped
                        .push(format!("{name}: one song a film; the first is used"));
                    continue;
                }
                say(&format!("Listening to {name}"));
                match crate::helper::analyze_song(&path) {
                    Ok(a) => {
                        out.song = Some(SongRead {
                            material: i,
                            name,
                            duration_ms: a.duration_ms as u64,
                            tempo: a.tempo,
                            first_beat_ms: a.first_beat_ms,
                            energy: a.energy,
                        });
                    }
                    Err(e) => out.skipped.push(format!("{name}: {e:#}")),
                }
            }
            Kind::Words => {}
        }
    }
    out
}

fn read_recording(material: usize, path: &Path, budget: Option<u64>) -> Result<RecordingRead> {
    let (dir, bundle) = crate::handoff::load_bundle(path)?;
    let source = crate::export::Source::open(&dir, &bundle)?;
    let duration = source.probe.duration_ms;
    let doc = super::Doc::load(&dir);
    let range = doc
        .trim
        .map_or((0, duration), |[a, b]| (a, b.min(duration)));
    let mut input = super::story::gather(&bundle, super::story::motion(&source.video), range);
    if let Some(budget) = budget {
        input.budget_ms = budget.min(range.1.saturating_sub(range.0));
    }
    let story = super::story::make(&input);
    // Only what is heard: speech inside a piece played in real time (a sped piece is silent).
    let speech = input
        .speech
        .iter()
        .flat_map(|&(a, b)| {
            story
                .voiced()
                .into_iter()
                .filter_map(move |[from, to, at]| {
                    let (a, b) = (a.max(from), b.min(to));
                    (b > a).then(|| (at + (a - from), at + (b - from)))
                })
        })
        .collect();
    let title = bundle
        .target
        .app
        .clone()
        .or(bundle.target.window_title.clone())
        .unwrap_or_else(|| "Recording".into());
    Ok(RecordingRead {
        material,
        title,
        duration_ms: duration,
        story,
        speech,
    })
}

// MARK: - The score

/// The nearest kind of video, whose usual order of jobs the film starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Form {
    /// A screen recording or clips: the result first, then the steps, the proof, the ask.
    Demo,
    /// Pictures: a steady run of them, a wait, and the last one revealed.
    Reveal,
    /// Words alone: lines in a steady rhythm, and the last one lands.
    Words,
    /// A few seconds: a line, a break, a name.
    Sting,
    /// The end leads back into the start.
    Loop,
    /// A before and a now, beside each other from the first frame.
    Compare,
}

impl Form {
    fn name(self) -> &'static str {
        match self {
            Self::Demo => "demo",
            Self::Reveal => "reveal",
            Self::Words => "words on screen",
            Self::Sting => "sting",
            Self::Loop => "loop",
            Self::Compare => "before and now",
        }
    }

    fn order(self) -> &'static str {
        match self {
            Self::Demo => {
                "Hook (the result), Orient, Step, Step, Break (the proof), Landing, Ask, Sign-off"
            }
            Self::Reveal => "Hook, Line, Build, Wait, Reveal, Landing, Ask, Sign-off",
            Self::Words => "Hook, Line, Line, Wait, Break, Landing, Sign-off",
            Self::Sting => "Line, Break, Sign-off",
            Self::Loop => "Line, Build, Loop point",
            Self::Compare => {
                "Before | Now from the first frame, played in step; Landing (the proof, held)"
            }
        }
    }

    fn shape(self, steps: usize) -> Shape {
        match self {
            Self::Demo if steps >= 2 => Shape::Staircase,
            Self::Demo | Self::Reveal | Self::Words => Shape::BuildAndRelease,
            Self::Sting => Shape::CalmAndShock,
            Self::Loop => Shape::Loop,
            Self::Compare => Shape::SideBySide,
        }
    }

    /// The music Studio writes when no song was given.
    fn style(self) -> Style {
        match self {
            Self::Demo => Style::Upbeat,
            Self::Reveal => Style::Cinematic,
            Self::Words => Style::House,
            Self::Sting => Style::Upbeat,
            Self::Loop | Self::Compare => Style::Lofi,
        }
    }

    /// Beats a minute for Studio's own music.
    fn tempo(self) -> f32 {
        match self {
            Self::Demo => 112.0,
            Self::Reveal => 100.0,
            Self::Words => 120.0,
            Self::Sting => 128.0,
            Self::Loop => 90.0,
            Self::Compare => 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shape {
    BuildAndRelease,
    CalmAndShock,
    Staircase,
    Loop,
    /// Two pictures at once: the side that stays as it was is the steady line the other breaks.
    SideBySide,
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Self::BuildAndRelease => "Build and release",
            Self::CalmAndShock => "Calm and shock",
            Self::Staircase => "Staircase",
            Self::Loop => "Loop",
            Self::SideBySide => "Side by side",
        }
    }
}

/// What a beat does for the viewer (the template's jobs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Job {
    Hook,
    Orient,
    Line,
    Step,
    Build,
    Wait,
    Break,
    Reveal,
    Landing,
    Recap,
    Ask,
    SignOff,
    LoopPoint,
}

impl Job {
    fn name(self) -> &'static str {
        match self {
            Self::Hook => "Hook",
            Self::Orient => "Orient",
            Self::Line => "Line",
            Self::Step => "Step",
            Self::Build => "Build",
            Self::Wait => "Wait",
            Self::Break => "Break",
            Self::Reveal => "Reveal",
            Self::Landing => "Landing",
            Self::Recap => "Recap",
            Self::Ask => "Ask",
            Self::SignOff => "Sign-off",
            Self::LoopPoint => "Loop point",
        }
    }

    /// What the viewer expects as the beat begins.
    fn expects(self) -> &'static str {
        match self {
            Self::Hook => "nothing yet: a reason to stay",
            Self::Orient => "to know what this is",
            Self::Line | Self::Step => "the next one, the same way",
            Self::Build => "more of the same, a notch higher",
            Self::Wait => "something coming",
            Self::Break | Self::Reveal => "the line to go on",
            Self::Landing => "a moment to take it in",
            Self::Recap => "the point again, shorter",
            Self::Ask => "what to do now",
            Self::SignOff => "whose this is",
            Self::LoopPoint => "an end; gets the start again",
        }
    }

    fn feeling(self) -> &'static str {
        match self {
            Self::Hook => "curious",
            Self::Orient => "settled",
            Self::Line | Self::Step => "following",
            Self::Build => "leaning in",
            Self::Wait => "held breath",
            Self::Break | Self::Reveal => "surprise",
            Self::Landing => "satisfied",
            Self::Recap => "sure",
            Self::Ask => "decided",
            Self::SignOff => "calm",
            Self::LoopPoint => "again",
        }
    }

    /// How intense the beat is, 1–8, for drawing the line.
    fn intensity(self) -> u8 {
        match self {
            Self::Hook => 3,
            Self::Orient | Self::SignOff => 2,
            Self::Line | Self::Step | Self::Recap => 3,
            Self::Build => 5,
            Self::Wait => 4,
            Self::Break | Self::Reveal => 8,
            Self::Landing => 5,
            Self::Ask => 3,
            Self::LoopPoint => 3,
        }
    }

    /// The layer that leads it.
    fn lead(self) -> &'static str {
        match self {
            Self::Hook | Self::Orient | Self::Ask | Self::SignOff | Self::Recap => "words",
            Self::Line | Self::Step | Self::Build | Self::Landing | Self::LoopPoint => "picture",
            Self::Wait => "sound",
            Self::Break | Self::Reveal => "picture and sound at once",
        }
    }
}

/// How a card's words are set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Type {
    Title,
    Line,
    /// The break's line: larger, and the colours turned over.
    Break,
    Ask,
    Name,
}

/// One picture in the film.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Shot {
    /// Words on the look's colours.
    Card { text: String, set: Type },
    /// A recording as its story: its pieces, played at their lengths.
    Recording {
        material: usize,
        segments: Vec<Segment>,
    },
    /// Part of a clip (`from..to` of its own clock) over the shot's length: sped through when
    /// the shot is shorter, its last frame held when longer, a held frame when `from == to`.
    Clip {
        material: usize,
        from_ms: u64,
        to_ms: u64,
    },
    /// A picture, or a frame of a recording, framed on the look with a slow push; `fill` fills
    /// the frame (kept for the reveal), `title` sets words over it.
    Picture {
        material: usize,
        #[serde(default)]
        fill: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// A recording's frame at this story time, in place of a picture file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame_of: Option<u64>,
    },
    /// The look's colours, empty: the wait before the break.
    Empty,
    /// A before and a now beside each other (side by side, or one above the other when that
    /// shows them larger), each labelled, each played on its own clock like a clip.
    Side { before: Half, now: Half },
}

/// One side of a before and now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Half {
    pub material: usize,
    /// Of a clip, or a recording's story, its own clock, over the shot's length: in real time
    /// with its last frame held when shorter, sped through when longer, a still when equal. A
    /// picture has none.
    #[serde(default)]
    pub from_ms: u64,
    #[serde(default)]
    pub to_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    pub at_ms: u64,
    pub length_ms: u64,
    pub shot: Shot,
    /// The break's punch: the picture arrives a little large and settles.
    #[serde(default)]
    pub punch: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caption {
    pub at_ms: u64,
    pub length_ms: u64,
    pub text: String,
}

/// A row of the score, as the template draws it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub job: Job,
    pub at_ms: u64,
    pub length_ms: u64,
    pub picture: String,
    pub edit: String,
    pub sound: String,
    pub words: String,
    /// How the length was computed.
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub idea: String,
    /// Whether the idea came from the person's words or was guessed from the materials.
    pub idea_given: bool,
    pub form: Form,
    pub shape: Shape,
    pub frame: Frame,
    pub look: Wallpaper,
    pub tempo: f32,
    /// The first beat, film time (the song's downbeat; 0 for Studio's music).
    pub grid_origin_ms: f64,
    pub rows: Vec<Row>,
    pub shots: Vec<Placed>,
    pub captions: Vec<Caption>,
    pub break_ms: Option<u64>,
    pub length_ms: u64,
    /// Where the song starts playing from, when a song was given.
    pub song_offset_ms: Option<u64>,
    /// Studio's own music when no song was given.
    pub style: Option<Style>,
    /// Qualities kept out until the break, and where each arrives.
    pub held_back: Vec<String>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    pub music_words: Vec<String>,
    pub look_words: Vec<String>,
}

impl Score {
    pub fn shape_name(&self) -> &'static str {
        self.shape.name()
    }
}

/// Reading text on screen: three words a second (the fast end of two to three), never under a
/// second.
pub fn read_ms(text: &str) -> u64 {
    (word_count(text) as u64 * 1_000 / 3).max(1_000)
}

/// A title is held long enough to read twice.
pub fn title_ms(text: &str) -> u64 {
    (2 * word_count(text) as u64 * 1_000 / 3).max(1_500)
}

/// Taking in a new picture: half a second to a second.
const TAKE_IN_MS: u64 = 800;
/// A landing: long enough to be felt, short of the 2.5 s where a hold with nothing new turns
/// uncomfortable.
const LANDING_MS: u64 = 1_600;
/// A gap felt but not noticed, between two lines over the same picture.
const GAP_MS: u64 = 250;

/// The beat grid.
#[derive(Clone, Copy, Debug)]
struct Grid {
    beat_ms: f64,
    origin_ms: f64,
}

impl Grid {
    fn new(tempo: f32, origin_ms: f64) -> Self {
        let beat_ms = 60_000.0 / f64::from(tempo.clamp(50.0, 200.0));
        Self {
            beat_ms,
            origin_ms: origin_ms.rem_euclid(beat_ms),
        }
    }

    /// The first beat at or after `t` (a millisecond early still counts as on it).
    fn next(&self, t: f64) -> u64 {
        let k = ((t - 1.0 - self.origin_ms) / self.beat_ms).ceil();
        (self.origin_ms + k.max(0.0) * self.beat_ms).round() as u64
    }

    fn beats(&self, ms: u64) -> f64 {
        ms as f64 / self.beat_ms
    }
}

/// Lays rows end to end, each cut on the beat.
struct Timeline {
    grid: Grid,
    at: u64,
    rows: Vec<Row>,
    shots: Vec<Placed>,
    captions: Vec<Caption>,
}

struct Beat<'a> {
    job: Job,
    /// The length the body needs (read, take in), before the cut moves to the beat.
    want_ms: u64,
    why: String,
    shot: Shot,
    picture: String,
    edit: &'a str,
    sound: &'a str,
    words: String,
    punch: bool,
}

impl Timeline {
    fn push(&mut self, beat: Beat) -> u64 {
        let end = self
            .grid
            .next((self.at + beat.want_ms) as f64)
            .max(self.at + 1);
        let length = end - self.at;
        let why = format!(
            "{}; cut on the beat: {:.1} s ({} beats)",
            beat.why,
            length as f64 / 1_000.0,
            fmt_beats(self.grid.beats(length))
        );
        self.rows.push(Row {
            job: beat.job,
            at_ms: self.at,
            length_ms: length,
            picture: beat.picture,
            edit: beat.edit.into(),
            sound: beat.sound.into(),
            words: beat.words,
            why,
        });
        self.shots.push(Placed {
            at_ms: self.at,
            length_ms: length,
            shot: beat.shot,
            punch: beat.punch,
        });
        let at = self.at;
        self.at = end;
        at
    }
}

fn fmt_beats(b: f64) -> String {
    if (b - b.round()).abs() < 0.05 {
        format!("{}", b.round() as i64)
    } else {
        format!("{b:.1}")
    }
}

fn secs(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1_000.0)
}

fn quote(text: &str) -> String {
    format!("“{text}”")
}

/// The song's drop: the bar whose loudness rises most over the bars before it (from the third
/// bar on), as song time.
fn drop_ms(song: &SongRead) -> Option<f64> {
    let bar = 240_000.0 / f64::from(song.tempo.max(1.0));
    let e = &song.energy;
    (2..e.len())
        .map(|i| {
            let before = (e[i - 1] + e[i - 2]) / 2.0;
            (i, e[i] - before)
        })
        .filter(|(_, rise)| *rise > 0.05)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| song.first_beat_ms + i as f64 * bar)
}

/// Picks the form from what was given.
fn form(brief: &Brief, read: &Read) -> Form {
    if compare_pair(brief, read).is_some() {
        return Form::Compare;
    }
    if brief.loops {
        return Form::Loop;
    }
    if brief.length_s.is_some_and(|s| s <= 6) {
        return Form::Sting;
    }
    let moving = read
        .footage
        .iter()
        .any(|f| matches!(f, Footage::Recording(_) | Footage::Video(_)));
    if moving {
        Form::Demo
    } else if read.footage.is_empty() {
        Form::Words
    } else {
        Form::Reveal
    }
}

/// The liveliest stretch of a clip `len` long: where the picture changes most.
fn liveliest(motion: &[(u64, f32)], duration_ms: u64, len: u64) -> (u64, u64) {
    if duration_ms <= len || motion.is_empty() {
        return (0, duration_ms.min(len.max(1)));
    }
    let mut best = (0, f32::MIN);
    let step = 250;
    let mut start = 0;
    while start + len <= duration_ms {
        let sum: f32 = motion
            .iter()
            .filter(|(t, _)| *t >= start && *t < start + len)
            .map(|(_, m)| *m)
            .sum();
        if sum > best.1 {
            best = (start, sum);
        }
        start += step;
    }
    (best.0, best.0 + len)
}

/// The peak change in a clip, for choosing which clip breaks the line.
fn peak(motion: &[(u64, f32)]) -> f32 {
    motion.iter().map(|(_, m)| *m).fold(0.0, f32::max)
}

/// Makes the score: the template, applied to what was read.
pub fn score(brief: &Brief, read: &Read) -> Score {
    let words = &read.words;
    let form = form(brief, read);
    let tempo = read.song.as_ref().map_or(form.tempo(), |s| {
        if s.tempo > 0.0 { s.tempo } else { form.tempo() }
    });
    // Laid out first on a grid from 0; a song's offset is chosen after, so its own beat lines
    // up with these cuts.
    let grid = Grid::new(tempo, 0.0);
    let mut tl = Timeline {
        grid,
        at: 0,
        rows: Vec::new(),
        shots: Vec::new(),
        captions: Vec::new(),
    };
    let mut notes = Vec::new();
    let mut held_back = Vec::new();
    let mut lines: std::collections::VecDeque<String> = words.lines.iter().cloned().collect();
    let closing = !matches!(form, Form::Loop | Form::Compare);
    let mut break_ms = None;

    // The idea: the person's first sentence, else what the footage is of.
    let (idea, idea_given) = if words.idea.is_empty() {
        let guess = match read.footage.first() {
            _ if form == Form::Compare => {
                "What changed, seen beside what was there before.".to_string()
            }
            Some(Footage::Recording(r)) => {
                format!("{} at work, shown in the time it takes to watch.", r.title)
            }
            Some(Footage::Video(v)) => format!("{}, at its liveliest.", v.name),
            Some(Footage::Picture(_)) => "These pictures, building to the last.".to_string(),
            None => "Nothing given yet.".to_string(),
        };
        (guess, false)
    } else {
        (words.idea.clone(), true)
    };

    // The hook: the title, over the result when there is one to show.
    let result = read.footage.iter().rev().find_map(|f| match f {
        Footage::Recording(r) => Some(Shot::Picture {
            material: r.material,
            fill: false,
            title: None,
            frame_of: Some(r.story.length_ms().saturating_sub(1)),
        }),
        Footage::Picture(p) if form == Form::Demo => Some(Shot::Picture {
            material: p.material,
            fill: false,
            title: None,
            frame_of: None,
        }),
        _ => None,
    });
    // A before and now opens on itself: no wait before it starts, its title over it.
    if form == Form::Compare
        && let Some(title) = &words.title
    {
        lines.push_front(title.clone());
    }
    if let Some(title) = words
        .title
        .as_ref()
        .filter(|_| !matches!(form, Form::Loop | Form::Compare))
    {
        let want = title_ms(title);
        let why = format!(
            "{} words, read twice at 3 a second: {}",
            word_count(title),
            secs(want)
        );
        match (&result, form) {
            (
                Some(Shot::Picture {
                    material, frame_of, ..
                }),
                Form::Demo,
            ) => {
                tl.push(Beat {
                    job: Job::Hook,
                    want_ms: want.max(TAKE_IN_MS),
                    why,
                    shot: Shot::Picture {
                        material: *material,
                        fill: false,
                        title: Some(title.clone()),
                        frame_of: *frame_of,
                    },
                    picture: "the result, framed, the title over it".into(),
                    edit: "opens on the end state",
                    sound: "music in, filtered",
                    words: quote(title),
                    punch: false,
                });
            }
            _ => {
                tl.push(Beat {
                    job: if form == Form::Sting {
                        Job::Line
                    } else {
                        Job::Hook
                    },
                    want_ms: want,
                    why,
                    shot: Shot::Card {
                        text: title.clone(),
                        set: Type::Title,
                    },
                    picture: "the title on the look".into(),
                    edit: "type arrives",
                    sound: "music in, filtered",
                    words: quote(title),
                    punch: false,
                });
            }
        }
    }

    match form {
        Form::Demo => {
            // The room the film has for cards before its footage: all it needs when no length was
            // asked for, else what the length leaves after the footage and the closing cards.
            let room = brief.length_s.map(|s| {
                let footage: u64 = read
                    .footage
                    .iter()
                    .map(|f| match f {
                        Footage::Recording(r) => r.story.length_ms(),
                        Footage::Video(_) => (grid.beat_ms * 6.0) as u64,
                        Footage::Picture(_) => TAKE_IN_MS,
                    })
                    .sum();
                (u64::from(s) * 1000).saturating_sub(tl.at + footage + CARDS_MS)
            });
            demo(
                read,
                &mut tl,
                &mut lines,
                &mut break_ms,
                &mut held_back,
                room,
            )
        }
        Form::Reveal | Form::Sting | Form::Loop => pictures(
            form,
            read,
            &mut tl,
            &mut lines,
            &mut break_ms,
            &mut held_back,
        ),
        Form::Words => text_only(&mut tl, &mut lines, &mut break_ms, &mut held_back),
        Form::Compare => compare(brief, read, &mut tl, &mut lines, &mut held_back),
    }

    // Lines that found no place over the footage close the film as a recap, if any are left.
    if closing && !lines.is_empty() && form != Form::Sting {
        let line = lines.pop_front().unwrap_or_default();
        let want = read_ms(&line);
        tl.push(Beat {
            job: Job::Recap,
            want_ms: want,
            why: format!("{} words at 3 a second: {}", word_count(&line), secs(want)),
            shot: Shot::Card {
                text: line.clone(),
                set: Type::Line,
            },
            picture: "the line on the look".into(),
            edit: "cut on the beat",
            sound: "music settles",
            words: quote(&line),
            punch: false,
        });
    }
    for line in &lines {
        notes.push(format!(
            "Left out {}: no room for it without crowding the picture. Put it earlier in your words, or give the film more time.",
            quote(line)
        ));
    }
    if closing && let Some(ask) = &words.ask {
        let want = title_ms(ask);
        tl.push(Beat {
            job: Job::Ask,
            want_ms: want,
            why: format!("{} words, read twice: {}", word_count(ask), secs(want)),
            shot: Shot::Card {
                text: ask.clone(),
                set: Type::Ask,
            },
            picture: "the ask on the look".into(),
            edit: "cut on the beat",
            sound: "music settles",
            words: quote(ask),
            punch: false,
        });
    }
    if closing && let Some(name) = &words.name {
        let want = title_ms(name);
        tl.push(Beat {
            job: Job::SignOff,
            want_ms: want,
            why: format!("{} words, read twice: {}", word_count(name), secs(want)),
            shot: Shot::Card {
                text: name.clone(),
                set: Type::Name,
            },
            picture: "the name on the look".into(),
            edit: "cut on the beat",
            sound: "the music's ending",
            words: quote(name),
            punch: false,
        });
    }
    if tl.rows.is_empty() {
        notes.push(
            "Nothing to show yet: drop a recording, a clip or a picture, or write a few words."
                .into(),
        );
    }

    let length_ms = tl.at;
    if let Some(target) = brief.length_s.map(|s| u64::from(s) * 1_000)
        && length_ms > target + target / 5
    {
        notes.push(format!(
            "It runs {} for the {} you asked: every length is what the words and pictures need to be read and seen. Fewer lines, or fewer things dropped in, make it shorter.",
            secs(length_ms),
            secs(target)
        ));
    }

    // A song is laid so its drop lands on the break, on its own beat.
    let song_offset_ms = read.song.as_ref().map(|song| {
        let beat = 60_000.0 / f64::from(song.tempo.max(1.0));
        let anchor = match (drop_ms(song), break_ms) {
            (Some(drop), Some(at)) => drop - at as f64,
            _ => song.first_beat_ms,
        };
        // Whole beats from the downbeat, so the song's beats fall on the cuts.
        let k = ((anchor - song.first_beat_ms) / beat).round();
        (song.first_beat_ms + k * beat).max(0.0) as u64
    });
    let grid_origin_ms = match (&read.song, song_offset_ms) {
        (Some(song), Some(offset)) => (song.first_beat_ms - offset as f64).rem_euclid(grid.beat_ms),
        _ => 0.0,
    };
    if let Some(song) = &read.song {
        if song_offset_ms.is_some_and(|o| o + length_ms > song.duration_ms) {
            notes.push(format!(
                "{} ends before the film does; it fades out there.",
                song.name
            ));
        }
        if drop_ms(song).is_some() && break_ms.is_some() {
            held_back.push(format!(
                "The song's drop: it is laid so the drop lands on the break, at {}.",
                secs(break_ms.unwrap_or(0))
            ));
        }
    } else if form == Form::Compare {
        notes.push(
            "Silent: a before and now plays where it is read, beside its words. Drop a song in to give it one.".into(),
        );
    } else {
        held_back.push(format!(
            "The music's full weight: Studio's {} music builds to its drop at the break{}.",
            form.style().name(),
            break_ms.map_or(String::new(), |b| format!(", {}", secs(b)))
        ));
    }

    Score {
        idea,
        idea_given,
        form,
        shape: form.shape(
            read.footage
                .iter()
                .filter(|f| matches!(f, Footage::Recording(_) | Footage::Video(_)))
                .count(),
        ),
        frame: brief.frame,
        look: brief.look,
        tempo,
        grid_origin_ms,
        rows: tl.rows,
        shots: tl.shots,
        captions: tl.captions,
        break_ms,
        length_ms,
        song_offset_ms,
        style: (read.song.is_none() && form != Form::Compare).then(|| form.style()),
        held_back,
        notes,
        music_words: words.music.clone(),
        look_words: words.look.clone(),
    }
}

/// What was read of material `material`, when it is footage.
fn footage_of(read: &Read, material: usize) -> Option<&Footage> {
    read.footage.iter().find(|f| match f {
        Footage::Recording(r) => r.material == material,
        Footage::Video(v) => v.material == material,
        Footage::Picture(p) => p.material == material,
    })
}

/// The before and the now of a before and now: the last footage given each role.
fn compare_pair(brief: &Brief, read: &Read) -> Option<(usize, usize)> {
    let last = |role: Role| {
        brief
            .materials
            .iter()
            .enumerate()
            .rev()
            .find(|(i, m)| m.role == Some(role) && footage_of(read, *i).is_some())
            .map(|(i, _)| i)
    };
    Some((last(Role::Before)?, last(Role::Now)?))
}

/// How long two pictures side by side stay: long enough to find each and see what differs,
/// short of the 2.5 s where a hold with nothing new turns uncomfortable.
const STILL_COMPARE_MS: u64 = 2_400;
/// The proof held at the end of a before and now: a new picture takes half a second to a second
/// to find its subject; the now's end state is one.
const PROOF_MS: u64 = 700;

/// A before and now: both from the first frame, each in real time, the shorter holding its last
/// frame so they play in step, then both held a moment on the proof. No cards: nothing waits
/// before it starts and nothing follows the proof; words go over it as captions.
fn compare(
    brief: &Brief,
    read: &Read,
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    held_back: &mut Vec<String>,
) {
    let Some((b, n)) = compare_pair(brief, read) else {
        return;
    };
    // Silent, so there is no beat to cut on: cuts fall on the frame.
    tl.grid = Grid {
        beat_ms: 1_000.0 / 30.0,
        origin_ms: 0.0,
    };
    let own = |m: usize| match footage_of(read, m) {
        Some(Footage::Recording(r)) => Some(r.story.length_ms()),
        Some(Footage::Video(v)) => Some(v.duration_ms),
        _ => None,
    };
    let (before_ms, now_ms) = (own(b), own(n));
    let (mut play, mut why) = match before_ms.max(now_ms) {
        Some(ms) => (
            ms,
            format!("the longer side's own length, in real time: {}", secs(ms)),
        ),
        None => (
            STILL_COMPARE_MS,
            "two pictures: time to find each and see what differs, short of a hold that drags"
                .to_string(),
        ),
    };
    if let Some(target) = brief.length_s.map(|s| u64::from(s) * 1_000)
        && target < play + PROOF_MS
    {
        play = target.saturating_sub(PROOF_MS).max(1_000);
        why = format!("{why}, sped through to fit the {} asked", secs(target));
    }
    // One line is the change's benefit: it stays beside the proof to the end (from the first
    // frame when it loops, so it never blinks at the seam). More lines share the play.
    let single = (lines.len() == 1).then(|| lines.pop_front()).flatten();
    let shown = if single.is_some() {
        1
    } else {
        caption_over(tl, lines, 0, play, &[])
    };
    let half = |m: usize, ms: Option<u64>, at_end: bool| Half {
        material: m,
        from_ms: if at_end { ms.unwrap_or(0) } else { 0 },
        to_ms: ms.unwrap_or(0),
    };
    let side = |at_end: bool| Shot::Side {
        before: half(b, before_ms, at_end),
        now: half(n, now_ms, at_end),
    };
    let label = brief
        .labels
        .clone()
        .unwrap_or_else(|| ["Before".into(), "Now".into()]);
    tl.push(Beat {
        job: Job::Break,
        want_ms: play,
        why,
        shot: side(false),
        picture: format!(
            "{} | {} from the first frame, each in real time",
            label[0], label[1]
        ),
        edit: "no cut: the two play in step",
        sound: "silent",
        words: if let Some(line) = &single {
            quote(line)
        } else if shown > 0 {
            tl.captions
                .iter()
                .map(|c| quote(&c.text))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            String::new()
        },
        punch: false,
    });
    tl.push(Beat {
        job: Job::Landing,
        want_ms: PROOF_MS,
        why:
            "the now's last frame, the proof: a new picture takes half a second to a second to find"
                .into(),
        shot: side(true),
        picture: "both held on their last frame".into(),
        edit: if brief.loops {
            "hold, then the cut back to the first frame"
        } else {
            "hold"
        },
        sound: "silent",
        words: String::new(),
        punch: false,
    });
    if let Some(text) = single {
        let at_ms = if brief.loops { 0 } else { TAKE_IN_MS / 2 };
        tl.captions.push(Caption {
            at_ms,
            length_ms: tl.at.saturating_sub(at_ms),
            text,
        });
    }
    held_back.push(format!(
        "The change itself: {} stays as the viewer knows it, the steady line, while {} breaks it.",
        label[0], label[1]
    ));
}

/// A label this short can sit over the voice; a longer line waits for a quiet stretch.
const LABEL_WORDS: usize = 4;

/// Places lines over `[from, until)` in an even rhythm (a steady line), each for its reading
/// time: as many as fit, a longer one only where nobody speaks. Lines that find no place stay
/// in `lines`, in order.
/// How many of the last `lines` fit one after another in `span`, each read and a gap after it.
fn fits_from_back(lines: &std::collections::VecDeque<String>, span: u64) -> usize {
    let mut need = 0;
    lines
        .iter()
        .rev()
        .take_while(|line| {
            need += read_ms(line) + GAP_MS;
            need <= span
        })
        .count()
}

/// The first `count` lines as cards of one length (the longest one's reading time), each cut on
/// the beat, while `room_ms` lasts (`None`: as many as asked).
fn steady_cards(
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    count: usize,
    room_ms: Option<u64>,
) {
    let take: Vec<String> = lines.iter().take(count).cloned().collect();
    let Some(want) = take.iter().map(|l| read_ms(l)).max() else {
        return;
    };
    let card = ((want as f64 / tl.grid.beat_ms).ceil() * tl.grid.beat_ms) as u64;
    let n = room_ms
        .map_or(take.len(), |room| (room / card.max(1)) as usize)
        .min(take.len());
    for _ in 0..n {
        let Some(line) = lines.pop_front() else { break };
        tl.push(Beat {
            job: Job::Step,
            want_ms: want,
            why: format!(
                "{n} lines at one length, the longest read at 3 words a second: {}",
                secs(want)
            ),
            shot: Shot::Card {
                text: line.clone(),
                set: Type::Line,
            },
            picture: "the line on the look".into(),
            edit: "cut on the beat, each as long as the last",
            sound: "music steady",
            words: quote(&line),
            punch: false,
        });
    }
}

fn caption_over(
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    from: u64,
    until: u64,
    speech: &[(u64, u64)],
) -> usize {
    let first = from + TAKE_IN_MS / 2;
    let span = until.saturating_sub(first);
    let mut fit = 0;
    let mut need = 0;
    for line in lines.iter() {
        let more = need + read_ms(line) + GAP_MS;
        if more > span {
            break;
        }
        need = more;
        fit += 1;
    }
    if fit == 0 {
        return 0;
    }
    let slot = span / fit as u64;
    let mut placed = 0;
    let mut waiting = Vec::new();
    for i in 0..fit {
        let Some(line) = lines.pop_front() else { break };
        let len = read_ms(&line);
        let slot_start = first + i as u64 * slot;
        let slot_end = (slot_start + slot).max(slot_start + len).min(until);
        let mut start = slot_start;
        if word_count(&line) > LABEL_WORDS {
            while let Some(&(_, b)) = speech.iter().find(|&&(a, b)| start < b && start + len > a) {
                start = b + GAP_MS;
            }
        }
        if start + len <= slot_end {
            tl.captions.push(Caption {
                at_ms: start,
                length_ms: len,
                text: line,
            });
            placed += 1;
        } else {
            waiting.push(line);
        }
    }
    for line in waiting.into_iter().rev() {
        lines.push_front(line);
    }
    placed
}

/// A demo: each recording as its story (its break is the film's when it is the last), clips at
/// their liveliest, pictures as steps; lines over the steady stretch.
fn demo(
    read: &Read,
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    break_ms: &mut Option<u64>,
    held_back: &mut Vec<String>,
    room_ms: Option<u64>,
) {
    let grid = tl.grid;
    let moving: Vec<usize> = read
        .footage
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(f, Footage::Recording(_) | Footage::Video(_)))
        .map(|(i, _)| i)
        .collect();
    // The clip that breaks the line when no recording does: the one that changes most.
    let breaking_clip = (!read
        .footage
        .iter()
        .any(|f| matches!(f, Footage::Recording(_))))
    .then(|| {
        read.footage
            .iter()
            .enumerate()
            .filter_map(|(i, f)| match f {
                Footage::Video(v) => Some((i, peak(&v.motion))),
                _ => None,
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    })
    .flatten();
    let last_moving = moving.last().copied();
    for (i, footage) in read.footage.iter().enumerate() {
        let last = Some(i) == last_moving;
        match footage {
            Footage::Recording(r) => {
                let story = &r.story;
                let length = story.length_ms().max(1);
                let break_beat = story.beat(BeatKind::Break);
                let steady_until = break_beat.map_or(length, |b| b.from_ms);
                // Calm comes before the break: lines its steady stretch has no room for go before
                // it as cards of one length, the steady line the break then breaks. The last lines
                // stay over the footage, so the words keep their order.
                if last {
                    let over_footage =
                        fits_from_back(lines, steady_until.saturating_sub(TAKE_IN_MS / 2));
                    steady_cards(tl, lines, lines.len() - over_footage, room_ms);
                }
                let at = tl.at;
                let segments = held_to_beat(&story.segments, at, grid);
                caption_over(tl, lines, at, at + steady_until, &shifted(&r.speech, at));
                let placed_at = tl.push(Beat {
                    job: if last { Job::Step } else { Job::Build },
                    want_ms: segments.iter().map(|s| s.length_ms).sum(),
                    why: format!(
                        "the story of {}: its quiet cut, its busy stretches sped through ({} of {})",
                        r.title,
                        secs(length),
                        secs(r.duration_ms)
                    ),
                    shot: Shot::Recording {
                        material: r.material,
                        segments,
                    },
                    picture: format!("{}, as its story, in its Studio look", r.title),
                    edit: "story cut: quiet left out, busy sped through",
                    sound: if r.speech.is_empty() { "music steady" } else { "the voice, music under it" },
                    words: String::new(),
                    punch: false,
                });
                // The recording's own beats, as rows the person can read: the shot stays one.
                let rows = tl.rows.pop();
                for beat in &story.beats {
                    let (job, sound) = match beat.kind {
                        BeatKind::Open => (Job::Orient, "music in"),
                        BeatKind::Line => {
                            (if last { Job::Step } else { Job::Build }, "music steady")
                        }
                        BeatKind::Break if last => (Job::Break, "the drop"),
                        BeatKind::Break => (Job::Build, "a lift"),
                        BeatKind::Landing if last => (Job::Landing, "music holds"),
                        BeatKind::Landing => (Job::Line, "music steady"),
                    };
                    let from = placed_at + beat.from_ms;
                    let to = placed_at + beat.to_ms.min(length);
                    if to <= from {
                        continue;
                    }
                    let captions: Vec<String> = tl
                        .captions
                        .iter()
                        .filter(|c| c.at_ms >= from && c.at_ms < to)
                        .map(|c| quote(&c.text))
                        .collect();
                    tl.rows.push(Row {
                        job,
                        at_ms: from,
                        length_ms: to - from,
                        picture: format!(
                            "{}: {}",
                            r.title,
                            match beat.kind {
                                BeatKind::Open => "the first moment, what it is about",
                                BeatKind::Line => "the steady stretch",
                                BeatKind::Break => "the largest change, punched in",
                                BeatKind::Landing => "what it comes to, held",
                            }
                        ),
                        edit: match beat.kind {
                            BeatKind::Break => "the only zooms, the camera punches in".into(),
                            BeatKind::Landing => "the last frame held".into(),
                            _ => "busy sped through, quiet cut".into(),
                        },
                        sound: sound.into(),
                        words: captions.join(" "),
                        why: if beat.kind == BeatKind::Landing {
                            format!("held {} and on to the next beat", secs(to - from))
                        } else {
                            "the recording's own time, cut by its story".into()
                        },
                    });
                    if job == Job::Break {
                        *break_ms = Some(from);
                    }
                }
                if story.beats.is_empty()
                    && let Some(row) = rows
                {
                    tl.rows.push(row);
                }
                if last && break_beat.is_some() {
                    held_back.push(
                        "Scale: the camera stays wide until the break, where it punches in.".into(),
                    );
                }
            }
            Footage::Video(v) => {
                let breaks = Some(i) == breaking_clip;
                let beats = if breaks { 8.0 } else { 6.0 };
                let want = ((beats * grid.beat_ms) as u64).max(TAKE_IN_MS * 2);
                let (from, to) = liveliest(&v.motion, v.duration_ms, want);
                let at = tl.at;
                if !breaks {
                    caption_over(tl, lines, at, at + (to - from), &[]);
                }
                let placed = tl.push(Beat {
                    job: if breaks { Job::Break } else { Job::Step },
                    want_ms: to - from,
                    why: format!("its liveliest {} beats, at its own speed", fmt_beats(beats)),
                    shot: Shot::Clip {
                        material: v.material,
                        from_ms: from,
                        to_ms: to,
                    },
                    picture: format!("{}, {}–{}", v.name, clock(from), clock(to)),
                    edit: if breaks {
                        "hard cut in, on the drop"
                    } else {
                        "cut on the beat"
                    },
                    sound: if breaks { "the drop" } else { "music steady" },
                    words: String::new(),
                    punch: breaks,
                });
                if breaks {
                    *break_ms = Some(placed);
                    held_back.push(
                        "The liveliest picture: the clip that changes most is kept for the break."
                            .into(),
                    );
                }
            }
            Footage::Picture(p) => {
                let want = (4.0 * grid.beat_ms) as u64;
                let at = tl.at;
                caption_over(tl, lines, at, at + want.max(TAKE_IN_MS), &[]);
                tl.push(Beat {
                    job: Job::Step,
                    want_ms: want.max(TAKE_IN_MS),
                    why: "a new picture: 4 beats, past the second it takes to take in".into(),
                    shot: Shot::Picture {
                        material: p.material,
                        fill: false,
                        title: None,
                        frame_of: None,
                    },
                    picture: format!("{}, framed, a slow push", p.name),
                    edit: "cut on the beat",
                    sound: "music steady",
                    words: String::new(),
                    punch: false,
                });
            }
        }
    }
    // The captions drawn over pictures and clips belong in their rows' words too.
    for row in tl.rows.iter_mut().filter(|r| r.words.is_empty()) {
        let said: Vec<String> = tl
            .captions
            .iter()
            .filter(|c| c.at_ms >= row.at_ms && c.at_ms < row.at_ms + row.length_ms)
            .map(|c| quote(&c.text))
            .collect();
        row.words = said.join(" ");
    }
}

/// A story's pieces with its last frame held until the next beat, so the next cut is on it.
fn held_to_beat(segments: &[Segment], at: u64, grid: Grid) -> Vec<Segment> {
    let mut out = segments.to_vec();
    let length: u64 = out.iter().map(|s| s.length_ms).sum();
    let end = grid.next((at + length) as f64);
    let extra = end.saturating_sub(at + length);
    if extra > 0
        && let Some(last) = out.last().copied()
    {
        if last.from_ms == last.to_ms {
            if let Some(l) = out.last_mut() {
                l.length_ms += extra;
            }
        } else {
            out.push(Segment {
                from_ms: last.to_ms,
                to_ms: last.to_ms,
                length_ms: extra,
            });
        }
    }
    out
}

fn shifted(spans: &[(u64, u64)], by: u64) -> Vec<(u64, u64)> {
    spans.iter().map(|&(a, b)| (a + by, b + by)).collect()
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}.{}", ms / 60_000, ms / 1_000 % 60, ms / 100 % 10)
}

/// A reveal (or a sting or a loop) from pictures and clips: a steady run, a build, a wait, and
/// the last one revealed full-frame on the drop.
fn pictures(
    form: Form,
    read: &Read,
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    break_ms: &mut Option<u64>,
    held_back: &mut Vec<String>,
) {
    let grid = tl.grid;
    type Clip<'a> = Option<(u64, &'a [(u64, f32)])>;
    let shots: Vec<(usize, String, Clip)> = read
        .footage
        .iter()
        .map(|f| match f {
            Footage::Picture(p) => (p.material, p.name.clone(), None),
            Footage::Video(v) => (
                v.material,
                v.name.clone(),
                Some((v.duration_ms, v.motion.as_slice())),
            ),
            Footage::Recording(r) => (r.material, r.title.clone(), None),
        })
        .collect();
    if shots.is_empty() {
        return text_only(tl, lines, break_ms, held_back);
    }
    let (line, reveal) = if form == Form::Loop {
        (&shots[..], None)
    } else {
        (&shots[..shots.len() - 1], shots.last())
    };
    // One length for the whole steady run: consistency is the setup. Long enough for the
    // longest line it carries.
    let per_line = if line.len() >= 5 { 2.0 } else { 4.0 };
    let longest_line = lines
        .iter()
        .take(line.len())
        .map(|l| read_ms(l))
        .max()
        .unwrap_or(0);
    let step = ((per_line * grid.beat_ms) as u64)
        .max(TAKE_IN_MS)
        .max(longest_line);
    // Two repeats set the pattern; up to two after them go at double pace (the build).
    let build_from = if line.len() >= 3 {
        line.len() - (line.len() - 2).min(2)
    } else {
        line.len()
    };
    for (k, (material, name, clip)) in line.iter().enumerate() {
        let build = k >= build_from;
        let want = if build {
            (step / 2).max(TAKE_IN_MS)
        } else {
            step
        };
        let at = tl.at;
        if !build {
            caption_over(tl, lines, at, at + want, &[]);
        }
        let shot = match clip {
            Some((duration, motion)) => {
                let (from, to) = liveliest(motion, *duration, want);
                Shot::Clip {
                    material: *material,
                    from_ms: from,
                    to_ms: to,
                }
            }
            None => picture_shot(read, *material),
        };
        tl.push(Beat {
            job: if build { Job::Build } else { Job::Line },
            want_ms: want,
            why: if build {
                "half the steady length: the pace doubles before the wait".into()
            } else {
                format!(
                    "the steady length: {} beats, or the longest line's reading time",
                    fmt_beats(per_line)
                )
            },
            shot,
            picture: format!("{name}, framed"),
            edit: "cut on the beat",
            sound: if build { "music rises" } else { "music steady" },
            words: String::new(),
            punch: false,
        });
    }
    if let Some((material, name, clip)) = reveal {
        // The wait: one beat of the look alone, the music held back.
        tl.push(Beat {
            job: Job::Wait,
            want_ms: (grid.beat_ms as u64).max(250),
            why: "one beat: a gap felt before the break".into(),
            shot: Shot::Empty,
            picture: "the look's colours, empty".into(),
            edit: "the picture withheld",
            sound: "music drops out",
            words: String::new(),
            punch: false,
        });
        let want = ((4.0 * grid.beat_ms) as u64).max(1_500);
        let shot = match clip {
            Some((duration, motion)) => {
                let (from, to) = liveliest(motion, *duration, want);
                Shot::Clip {
                    material: *material,
                    from_ms: from,
                    to_ms: to,
                }
            }
            None => match picture_shot(read, *material) {
                Shot::Picture {
                    material, frame_of, ..
                } => Shot::Picture {
                    material,
                    fill: true,
                    title: None,
                    frame_of,
                },
                other => other,
            },
        };
        let at = tl.push(Beat {
            job: if form == Form::Sting {
                Job::Break
            } else {
                Job::Reveal
            },
            want_ms: want,
            why: "4 beats: the reveal needs the time a new picture takes and a moment more".into(),
            shot,
            picture: format!("{name}, filling the frame"),
            edit: "hard cut on the drop, a punch in",
            sound: "the drop",
            words: String::new(),
            punch: true,
        });
        *break_ms = Some(at);
        held_back.push(format!("The full frame: every picture before sits framed on the look; {name} fills it, at the reveal."));
        if form != Form::Sting {
            tl.push(Beat {
                job: Job::Landing,
                want_ms: LANDING_MS,
                why: "a landing: long enough to feel, short of the 2.5 s a hold turns heavy".into(),
                shot: match tl.shots.last().map(|p| p.shot.clone()) {
                    Some(Shot::Clip {
                        material, to_ms, ..
                    }) => Shot::Clip {
                        material,
                        from_ms: to_ms,
                        to_ms,
                    },
                    Some(other) => other,
                    None => Shot::Empty,
                },
                picture: format!("{name}, held"),
                edit: "hold",
                sound: "music holds",
                words: String::new(),
                punch: false,
            });
        }
    }
    if form == Form::Loop {
        if let Some(first) = tl.shots.first().map(|p| p.shot.clone()) {
            tl.push(Beat {
                job: Job::LoopPoint,
                want_ms: TAKE_IN_MS,
                why: "the first picture again, so the end leads into the start".into(),
                shot: first,
                picture: "the first picture again".into(),
                edit: "cut back to the start",
                sound: "music turns over",
                words: String::new(),
                punch: false,
            });
        }
    }
}

/// A frame shown as a picture: a picture file, or a recording's last frame.
fn picture_shot(read: &Read, material: usize) -> Shot {
    let frame_of = read.footage.iter().find_map(|f| match f {
        Footage::Recording(r) if r.material == material => {
            Some(r.story.length_ms().saturating_sub(1))
        }
        _ => None,
    });
    Shot::Picture {
        material,
        fill: false,
        title: None,
        frame_of,
    }
}

/// Words alone: each line a card, all at one length; a wait; the last line turned over.
fn text_only(
    tl: &mut Timeline,
    lines: &mut std::collections::VecDeque<String>,
    break_ms: &mut Option<u64>,
    held_back: &mut Vec<String>,
) {
    if lines.is_empty() {
        return;
    }
    let point = lines.pop_back();
    let step = lines.iter().map(|l| read_ms(l)).max().unwrap_or(0);
    while let Some(line) = lines.pop_front() {
        tl.push(Beat {
            job: Job::Line,
            want_ms: step,
            why: format!(
                "the longest line's reading time, for every line: {}",
                secs(step)
            ),
            shot: Shot::Card {
                text: line.clone(),
                set: Type::Line,
            },
            picture: "the line on the look".into(),
            edit: "cut on the beat",
            sound: "music steady",
            words: quote(&line),
            punch: false,
        });
    }
    if let Some(point) = point {
        tl.push(Beat {
            job: Job::Wait,
            want_ms: (tl.grid.beat_ms as u64).max(250),
            why: "one beat: a gap felt before the break".into(),
            shot: Shot::Empty,
            picture: "the look's colours, empty".into(),
            edit: "nothing new",
            sound: "music drops out",
            words: String::new(),
            punch: false,
        });
        let want = title_ms(&point);
        let at = tl.push(Beat {
            job: Job::Break,
            want_ms: want,
            why: format!("{} words, read twice: {}", word_count(&point), secs(want)),
            shot: Shot::Card {
                text: point.clone(),
                set: Type::Break,
            },
            picture: "the last line, larger, the colours turned over".into(),
            edit: "hard cut, a punch in",
            sound: "the drop",
            words: quote(&point),
            punch: true,
        });
        *break_ms = Some(at);
        held_back.push(
            "The colours turned over: every card is light on the look until the last line.".into(),
        );
        tl.push(Beat {
            job: Job::Landing,
            want_ms: LANDING_MS,
            why: "a landing: long enough to feel, short of the 2.5 s a hold turns heavy".into(),
            shot: Shot::Card {
                text: point,
                set: Type::Break,
            },
            picture: "the last line, held".into(),
            edit: "hold",
            sound: "music holds",
            words: String::new(),
            punch: false,
        });
    }
}

// MARK: - The hand-over

/// The line, drawn: time across, intensity up.
fn draw_line(score: &Score) -> String {
    const WIDTH: usize = 60;
    const HEIGHT: u8 = 8;
    if score.length_ms == 0 {
        return String::new();
    }
    let mut level = vec![0u8; WIDTH];
    for row in &score.rows {
        let a = (row.at_ms as f64 / score.length_ms as f64 * WIDTH as f64) as usize;
        let b = (((row.at_ms + row.length_ms) as f64 / score.length_ms as f64) * WIDTH as f64)
            .ceil() as usize;
        for l in level.iter_mut().take(b.min(WIDTH)).skip(a) {
            *l = (*l).max(row.job.intensity());
        }
    }
    // Mark the levels as a filled profile, so the break reads as a jump.
    let mut grid = vec![vec![' '; WIDTH]; HEIGHT as usize];
    for (x, l) in level.iter().enumerate() {
        if *l > 0 {
            grid[(HEIGHT - *l) as usize][x] = '_';
            if x > 0 && level[x - 1] != *l {
                let (lo, hi) = (level[x - 1].min(*l), level[x - 1].max(*l));
                for y in lo + 1..=hi {
                    grid[(HEIGHT - y) as usize][x] = '|';
                }
            }
        }
    }
    let mut out = String::new();
    for (i, row) in grid.iter().enumerate() {
        let label = match i {
            0 => "intense |",
            7 => "calm    |",
            _ => "        |",
        };
        out.push_str(label);
        out.extend(row.iter());
        out.push('\n');
    }
    out.push_str("        +");
    out.push_str(&"-".repeat(WIDTH));
    out.push_str(&format!("> {}\n", secs(score.length_ms)));
    out
}

/// The template's hand-over for a film: idea, shape, score, casting, and what is the person's.
pub fn score_md(score: &Score, brief: &Brief) -> String {
    let mut md = String::new();
    md.push_str("# Score\n\n");
    md.push_str("## Idea\n\n");
    md.push_str(&format!("{}\n\n", score.idea));
    md.push_str(&format!(
        "{} The form is a {}: its usual order is {}.\n\n",
        if score.idea_given {
            "Your first sentence is the idea."
        } else {
            "No words were given, so the idea is a guess from the materials: write one sentence to set it."
        },
        score.form.name(),
        score.form.order()
    ));
    md.push_str("The tests waiting for a person: does the idea, said with no polish, already make someone react? Show the film to someone who has not seen it, and ask what they remember.\n\n");
    md.push_str("## Shape\n\n");
    md.push_str(&format!("**{}.** ", score.shape.name()));
    md.push_str(&match score.break_ms {
        Some(b) => format!(
            "The line holds steady to {}, breaks there on several layers at once, and lands.\n\n",
            secs(b)
        ),
        None => {
            "There is no break: the shape is a line, and its seam is planned instead.\n\n".into()
        }
    });
    if !score.held_back.is_empty() {
        md.push_str("Held back until the break:\n\n");
        for h in &score.held_back {
            md.push_str(&format!("- {h}\n"));
        }
        md.push('\n');
    }
    md.push_str("```\n");
    md.push_str(&draw_line(score));
    md.push_str("```\n\n");
    md.push_str("## Score\n\n");
    md.push_str(
        "| # | Time | Job | Viewer expects | Picture | Edit | Sound | Words | Feeling | Length |\n",
    );
    md.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for (i, row) in score.rows.iter().enumerate() {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            i + 1,
            secs(row.at_ms),
            row.job.name(),
            row.job.expects(),
            row.picture.replace('|', "/"),
            row.edit,
            row.sound,
            row.words.replace('|', "/"),
            row.job.feeling(),
            secs(row.length_ms)
        ));
    }
    if score.form == Form::Compare && score.style.is_none() && score.song_offset_ms.is_none() {
        md.push_str(&format!(
            "\n**Total: {}**, silent, every cut on the frame.\n\n",
            secs(score.length_ms)
        ));
    } else {
        md.push_str(&format!(
            "\n**Total: {}** at {:.0} beats a minute (a beat is {:.2} s), every cut on the beat.\n\n",
            secs(score.length_ms),
            score.tempo,
            60.0 / f64::from(score.tempo)
        ));
    }
    md.push_str("How each length was computed:\n\n");
    for (i, row) in score.rows.iter().enumerate() {
        md.push_str(&format!("{}. {}: {}\n", i + 1, row.job.name(), row.why));
    }
    md.push('\n');
    md.push_str("## Casting\n\n");
    for (i, row) in score.rows.iter().enumerate() {
        let silent = match row.job {
            Job::Break | Job::Reveal => "no words: the picture and the drop carry it",
            Job::Wait => "the picture, and the music",
            Job::Hook | Job::Ask | Job::SignOff | Job::Recap => "the camera stays still",
            _ if row.words.is_empty() => "words",
            _ => "the camera's zooms (kept for the break)",
        };
        md.push_str(&format!(
            "{}. {}: {} leads; {}; silent: {}.\n",
            i + 1,
            row.job.name(),
            row.job.lead(),
            row.edit,
            silent
        ));
    }
    md.push('\n');
    md.push_str("## Sound\n\n");
    match (&score.song_offset_ms, &score.style) {
        (Some(offset), _) => md.push_str(&format!(
            "Your song, from {} in, so its beat falls on the cuts{}.\n\n",
            secs(*offset),
            if score.break_ms.is_some() { " and its drop on the break" } else { "" }
        )),
        (None, Some(style)) => md.push_str(&format!(
            "Studio's {} music, written for this film at {:.0} beats a minute, building to its drop at the break.\n\n",
            style.name(),
            score.tempo
        )),
        _ => {}
    }
    if !score.music_words.is_empty() {
        md.push_str(&format!(
            "Your music words: {}.\n\n",
            score.music_words.join("; ")
        ));
    }
    if !score.notes.is_empty() {
        md.push_str("## Notes\n\n");
        for n in &score.notes {
            md.push_str(&format!("- {n}\n"));
        }
        md.push('\n');
    }
    md.push_str("## Yours to do\n\n");
    md.push_str("Lengths were computed, not felt. Watch the film once at normal speed and mark each beat:\n\n");
    md.push_str("| # | Beat | What the viewer must take in | Too fast / right / too slow |\n|---|---|---|---|\n");
    for (i, row) in score.rows.iter().enumerate() {
        let take_in = if row.words.is_empty() {
            row.picture.clone()
        } else {
            row.words.clone()
        };
        md.push_str(&format!(
            "| {} | {} | {} | |\n",
            i + 1,
            row.job.name(),
            take_in.replace('|', "/")
        ));
    }
    md.push_str(&format!(
        "\nThen change only the lengths: an agent with the video-template skill can edit `{PLAN}` in this folder and run `scrawl film render <this folder>`; or change your words in Studio and Make again.\n"
    ));
    let _ = brief;
    md
}

// MARK: - Rendering

/// What the helper's `film` renders.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmPlan {
    pub out: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub length_ms: u64,
    /// The look: two colours for the cards' gradient, and the ink for their words.
    pub colors: [[f32; 3]; 2],
    pub ink: [f32; 3],
    pub shots: Vec<PlanShot>,
    pub captions: Vec<Caption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<PlanMusic>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanShot {
    pub at_ms: u64,
    pub length_ms: u64,
    /// `card`, `clip`, `picture` or `empty`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// Of a clip, its own clock. Longer than the shot, it is sped through; shorter, it plays in
    /// real time and its last frame holds.
    pub from_ms: u64,
    pub to_ms: u64,
    /// A clip's own sound plays (only when it plays in real time).
    pub audio: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// How a card's words are set: `title`, `line`, `break`, `ask`, `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<Type>,
    pub fill: bool,
    pub punch: bool,
    /// A `side` shot's before and now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<PlanHalf>,
}

/// One side of a before and now, as the renderer takes it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanHalf {
    pub file: PathBuf,
    pub from_ms: u64,
    pub to_ms: u64,
    /// A picture file, drawn over the film, not played.
    pub picture: bool,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanMusic {
    pub file: PathBuf,
    /// Where in the file the film's 0 is.
    pub offset_ms: u64,
    pub gain: f32,
    /// Where someone speaks: the music dips under it (a song; Studio's music ducks itself).
    pub duck: Vec<[u64; 2]>,
    pub fade_out_ms: u64,
}

/// What `make` reports.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    pub film: PathBuf,
    pub score: PathBuf,
    pub length_ms: u64,
    pub idea: String,
    pub notes: Vec<String>,
    /// The beats, for drawing the film's line.
    pub rows: Vec<Row>,
    pub break_ms: Option<u64>,
    pub shape: &'static str,
    /// The preset that directed it, and its director's notes (`director.md`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directed_by: Option<Directed>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Directed {
    pub preset: String,
    /// `director.md`, when the director wrote one.
    pub notes: Option<PathBuf>,
}

/// Studio's score as data, beside `score.md`: what a director (an agent, a person) rewrites and
/// `make --score` renders.
pub const SCORE_JSON: &str = "score.json";
/// What Studio read from the materials, for whoever rewrites the score.
pub const READ_JSON: &str = "read.json";
/// Set while a director works on a film: its own `scrawl film make` runs Studio's rules and
/// never starts another director.
pub const DIRECTING: &str = "SCRAWL_FILM_DIRECTING";

/// Reads the brief and scores it by Studio's rules: writes `score.md`, `score.json` and
/// `read.json`, and renders nothing.
pub fn draft(dir: &Path, say: &mut dyn FnMut(&str)) -> Result<(Brief, Read, Score)> {
    let brief = Brief::load(dir)?;
    let read = read(dir, &brief, say);
    say("Finding the idea and drawing the shape");
    let mut score = score(&brief, &read);
    score
        .notes
        .extend(read.skipped.iter().map(|s| format!("Could not read {s}")));
    std::fs::write(dir.join(SCORE), score_md(&score, &brief))?;
    std::fs::write(dir.join(SCORE_JSON), serde_json::to_vec_pretty(&score)?)?;
    std::fs::write(
        dir.join(READ_JSON),
        serde_json::to_vec_pretty(&read_summary(&brief, &read))?,
    )?;
    Ok((brief, read, score))
}

/// What was read, as data: the words sorted, each material by its index in the brief with what
/// it holds (a recording's story and when someone speaks in it, a clip's liveliest stretch, a
/// song's tempo and bars).
pub fn read_summary(brief: &Brief, read: &Read) -> serde_json::Value {
    use serde_json::json;
    let w = &read.words;
    let mut materials: Vec<serde_json::Value> = brief
        .materials
        .iter()
        .enumerate()
        .map(|(index, m)| json!({ "index": index, "kind": m.kind, "role": m.role, "path": m.path, "read": false }))
        .collect();
    for footage in &read.footage {
        let (index, value) = match footage {
            Footage::Recording(r) => (
                r.material,
                json!({
                    "title": r.title,
                    "durationMs": r.duration_ms,
                    "story": {
                        "lengthMs": r.story.length_ms(),
                        "segments": r.story.segments,
                        "beats": r.story.beats,
                    },
                    "speechInStoryTimeMs": r.speech,
                }),
            ),
            Footage::Video(v) => {
                let (from, to) = liveliest(&v.motion, v.duration_ms, 2_000);
                (
                    v.material,
                    json!({ "name": v.name, "durationMs": v.duration_ms, "liveliestMs": [from, to], "motionPeak": peak(&v.motion) }),
                )
            }
            Footage::Picture(p) => (p.material, json!({ "name": p.name })),
        };
        if let Some(slot) = materials.get_mut(index)
            && let (Some(slot), Some(value)) = (slot.as_object_mut(), value.as_object())
        {
            slot.extend(value.clone());
            slot.insert("read".into(), json!(true));
        }
    }
    if let Some(song) = &read.song
        && let Some(slot) = materials
            .get_mut(song.material)
            .and_then(|m| m.as_object_mut())
    {
        slot.extend([
            ("name".into(), json!(song.name)),
            ("durationMs".into(), json!(song.duration_ms)),
            ("tempo".into(), json!(song.tempo)),
            ("firstBeatMs".into(), json!(song.first_beat_ms)),
            ("energyPerBar".into(), json!(song.energy)),
            ("read".into(), json!(true)),
        ]);
    }
    json!({
        "words": {
            "idea": w.idea,
            "title": w.title,
            "lines": w.lines,
            "ask": w.ask,
            "name": w.name,
            "music": w.music,
            "look": w.look,
        },
        "lengthAsked": brief.length_s,
        "frame": brief.frame,
        "loops": brief.loops,
        "look": brief.look,
        "labels": brief.labels,
        "materials": materials,
        "skipped": read.skipped,
    })
}

/// Checks a score against what was read, and puts its length and order right. The first list
/// would break the film; the second goes into its notes.
pub fn check_score(brief: &Brief, read: &Read, score: &mut Score) -> (Vec<String>, Vec<String>) {
    let mut fatal = Vec::new();
    let mut warn = Vec::new();
    score.shots.sort_by_key(|p| p.at_ms);
    score.captions.sort_by_key(|c| c.at_ms);
    let footage = |material: usize| footage_of(read, material);
    let mut end = 0u64;
    for (i, placed) in score.shots.iter().enumerate() {
        let n = i + 1;
        if placed.length_ms == 0 {
            fatal.push(format!("shot {n} has no length"));
        }
        if placed.at_ms + 1 < end {
            fatal.push(format!(
                "shot {n} at {} ms starts before shot {} ends at {end} ms",
                placed.at_ms,
                n - 1
            ));
        } else if placed.at_ms > end + 1 {
            warn.push(format!(
                "Shot {n} starts {} ms after the one before: the look's colours show between them.",
                placed.at_ms - end
            ));
        }
        end = end.max(placed.at_ms + placed.length_ms);
        match &placed.shot {
            Shot::Card { text, set } => {
                if text.trim().is_empty() {
                    fatal.push(format!("shot {n} is a card with no words"));
                }
                let need = if *set == Type::Title {
                    title_ms(text)
                } else {
                    read_ms(text)
                };
                if placed.length_ms + 50 < need {
                    warn.push(format!(
                        "The card {} is up {}; its {} words need {}.",
                        quote(text),
                        secs(placed.length_ms),
                        word_count(text),
                        secs(need)
                    ));
                }
            }
            Shot::Recording { material, segments } => {
                match footage(*material) {
                    Some(Footage::Recording(r)) => {
                        let pieces: u64 = segments.iter().map(|s| s.length_ms).sum();
                        if segments.is_empty() {
                            fatal.push(format!("shot {n} plays no piece of the recording"));
                        } else if pieces.abs_diff(placed.length_ms) > 40 {
                            warn.push(format!("Shot {n}'s pieces last {}, the shot {}: the shot follows the pieces.", secs(pieces), secs(placed.length_ms)));
                        }
                        if let Some(s) = segments
                            .iter()
                            .find(|s| s.to_ms > r.duration_ms + 100 || s.from_ms > s.to_ms)
                        {
                            fatal.push(format!(
                                "shot {n} plays {}..{} ms of a {} ms recording",
                                s.from_ms, s.to_ms, r.duration_ms
                            ));
                        }
                    }
                    _ => fatal.push(format!(
                        "shot {n} plays material {material}, which is not a recording"
                    )),
                }
            }
            Shot::Clip {
                material,
                from_ms,
                to_ms,
            } => match footage(*material) {
                Some(Footage::Video(v)) => {
                    if from_ms > to_ms || *to_ms > v.duration_ms + 100 {
                        fatal.push(format!(
                            "shot {n} plays {from_ms}..{to_ms} ms of a {} ms clip",
                            v.duration_ms
                        ));
                    }
                }
                _ => fatal.push(format!(
                    "shot {n} plays material {material}, which is not a clip"
                )),
            },
            Shot::Picture {
                material, frame_of, ..
            } => match (footage(*material), frame_of) {
                (Some(Footage::Picture(_)), None) | (Some(Footage::Recording(_)), Some(_)) => {}
                (Some(Footage::Recording(_)), None) => fatal.push(format!(
                    "shot {n} shows recording {material} as a picture without frameOf"
                )),
                _ => fatal.push(format!(
                    "shot {n} shows material {material}, which is not a picture"
                )),
            },
            Shot::Empty => {}
            Shot::Side { before, now } => {
                for (half, which) in [(before, "before"), (now, "now")] {
                    let own = match footage(half.material) {
                        Some(Footage::Video(v)) => Some(v.duration_ms),
                        Some(Footage::Recording(r)) => Some(r.story.length_ms()),
                        Some(Footage::Picture(_)) => None,
                        None => {
                            fatal.push(format!(
                                "shot {n}'s {which} is material {}, which is not footage",
                                half.material
                            ));
                            continue;
                        }
                    };
                    if let Some(own) = own
                        && (half.from_ms > half.to_ms || half.to_ms > own + 100)
                    {
                        fatal.push(format!(
                            "shot {n}'s {which} plays {}..{} ms of {own} ms",
                            half.from_ms, half.to_ms
                        ));
                    }
                }
            }
        }
    }
    // A recording shot lasts as long as its pieces: they are what is rendered.
    let mut at = 0;
    for placed in &mut score.shots {
        if let Shot::Recording { segments, .. } = &placed.shot {
            let pieces: u64 = segments.iter().map(|s| s.length_ms).sum();
            if pieces > 0 {
                placed.length_ms = pieces;
            }
        }
        placed.at_ms = placed.at_ms.max(at);
        at = placed.at_ms + placed.length_ms;
    }
    score.length_ms = at;
    if score.shots.is_empty() {
        fatal.push("there are no shots".into());
    }
    for c in &score.captions {
        if c.at_ms + c.length_ms > score.length_ms + 40 {
            warn.push(format!("The caption {} runs past the end.", quote(&c.text)));
        }
        if c.length_ms + 50 < read_ms(&c.text) {
            warn.push(format!(
                "The caption {} is up {}; it needs {}.",
                quote(&c.text),
                secs(c.length_ms),
                secs(read_ms(&c.text))
            ));
        }
    }
    if let Some(b) = score.break_ms
        && b >= score.length_ms
    {
        warn.push("The break is after the end; the music drops nowhere.".into());
        score.break_ms = None;
    }
    if score.song_offset_ms.is_some() && read.song.is_none() {
        score.song_offset_ms = None;
    }
    if !(40.0..=220.0).contains(&score.tempo) {
        fatal.push(format!("a tempo of {} BPM", score.tempo));
    }
    score.frame = brief.frame;
    (fatal, warn)
}

/// Makes the film from a score: checks it, writes `score.md` and `score.json`, prepares the
/// shots and the music, and renders.
pub fn make_score(
    dir: &Path,
    brief: &Brief,
    read: &Read,
    mut score: Score,
    say: &mut dyn FnMut(&str),
    progress: &mut dyn FnMut(f32),
) -> Result<Made> {
    let (fatal, warnings) = check_score(brief, read, &mut score);
    if !fatal.is_empty() {
        bail!("The score can't be made:\n- {}", fatal.join("\n- "));
    }
    score.notes.extend(warnings);
    std::fs::write(dir.join(SCORE), score_md(&score, brief))?;
    std::fs::write(dir.join(SCORE_JSON), serde_json::to_vec_pretty(&score)?)?;
    say("Preparing the shots");
    let plan = prepare(dir, brief, read, &score, say)?;
    std::fs::write(dir.join(PLAN), serde_json::to_vec_pretty(&plan)?)?;
    if plan.shots.is_empty() {
        bail!("Nothing to make a film from yet: drop something in, or write a few words");
    }
    say("Rendering the film");
    render(dir, &plan, progress)?;
    Ok(Made::of(dir, score))
}

/// Makes the film from a score in a file (a director's, a person's) instead of Studio's own.
pub fn make_from(
    dir: &Path,
    score_path: &Path,
    say: &mut dyn FnMut(&str),
    progress: &mut dyn FnMut(f32),
) -> Result<Made> {
    let brief = Brief::load(dir)?;
    let score: Score = serde_json::from_slice(
        &std::fs::read(score_path)
            .with_context(|| format!("Could not read {}", score_path.display()))?,
    )
    .with_context(|| {
        format!(
            "{} is not a score (the form of score.json)",
            score_path.display()
        )
    })?;
    let read = read(dir, &brief, say);
    make_score(dir, &brief, &read, score, say, progress)
}

/// Makes the film: reads, scores, prepares the shots and the sound, and renders `film.mp4`.
pub fn make(dir: &Path, say: &mut dyn FnMut(&str), progress: &mut dyn FnMut(f32)) -> Result<Made> {
    let brief = Brief::load(dir)?;
    if let Some(name) = brief.preset.as_deref()
        && std::env::var_os(DIRECTING).is_none()
    {
        let preset = super::director::find(name).with_context(|| {
            format!("No preset called {name:?}: `scrawl film presets` lists them")
        })?;
        return super::director::direct(dir, &preset, say, progress);
    }
    let (brief, read, score) = draft(dir, say)?;
    make_score(dir, &brief, &read, score, say, progress)
}

impl Made {
    pub fn of(dir: &Path, score: Score) -> Self {
        Made {
            film: dir.join(FILM),
            score: dir.join(SCORE),
            length_ms: score.length_ms,
            shape: score.shape.name(),
            break_ms: score.break_ms,
            rows: score.rows,
            idea: score.idea,
            notes: score.notes,
            directed_by: None,
        }
    }
}

/// Renders `film.json` as it is (after an agent or a person changed it).
pub fn render(dir: &Path, plan: &FilmPlan, progress: &mut dyn FnMut(f32)) -> Result<()> {
    let out = dir.join(FILM);
    let partial = dir.join("film.partial.mp4");
    let _ = std::fs::remove_file(&partial);
    let mut plan = plan.clone();
    plan.out = partial.clone();
    let path = std::env::temp_dir().join(format!("scrawl-film-{}.json", crate::make_bundle_id()));
    std::fs::write(&path, serde_json::to_vec(&plan)?)?;
    let result = crate::export::run_render("film", &path, false, progress);
    let _ = std::fs::remove_file(&path);
    result?;
    std::fs::rename(&partial, &out)
        .with_context(|| format!("Could not write {}", out.display()))?;
    Ok(())
}

/// Renders each recording through Studio's export (its look, its story, the film's shape),
/// takes the frames the cards stand on, and writes the music.
fn prepare(
    dir: &Path,
    brief: &Brief,
    read: &Read,
    score: &Score,
    say: &mut dyn FnMut(&str),
) -> Result<FilmPlan> {
    let (width, height) = brief.frame.size();
    let shots_dir = dir.join(SHOTS);
    let _ = std::fs::remove_dir_all(&shots_dir);
    std::fs::create_dir_all(&shots_dir)?;
    let colors = brief.look.colors();
    let ink = if brief.look == Wallpaper::Paper || brief.look == Wallpaper::Mint {
        [0.08, 0.08, 0.1]
    } else {
        [0.98, 0.98, 1.0]
    };
    let mut shots = Vec::new();
    let mut speech: Vec<[u64; 2]> = Vec::new();
    for (n, placed) in score.shots.iter().enumerate() {
        let mut shot = PlanShot {
            at_ms: placed.at_ms,
            length_ms: placed.length_ms,
            punch: placed.punch,
            ..PlanShot::default()
        };
        match &placed.shot {
            Shot::Card { text, set } => {
                shot.kind = "card".into();
                shot.text = Some(text.clone());
                shot.set = Some(*set);
            }
            Shot::Empty => shot.kind = "empty".into(),
            Shot::Clip {
                material,
                from_ms,
                to_ms,
            } => {
                let m = &brief.materials[*material];
                shot.kind = "clip".into();
                shot.file = Some(brief.resolve(dir, m));
                shot.from_ms = *from_ms;
                shot.to_ms = *to_ms;
                // Played in real time (then its last frame held) unless it is longer than the
                // shot, when it is sped through without its sound.
                shot.audio = to_ms > from_ms && to_ms - from_ms <= placed.length_ms + 40;
                shot.fill = placed.punch;
            }
            Shot::Picture {
                material,
                fill,
                title,
                frame_of,
            } => {
                let m = &brief.materials[*material];
                shot.kind = "picture".into();
                // A recording's frame is already in the film's shape, framed in its look.
                shot.fill = *fill || frame_of.is_some();
                shot.text = title.clone();
                shot.set = title.as_ref().map(|_| Type::Title);
                shot.file = Some(match frame_of {
                    Some(at) => {
                        let png = shots_dir.join(format!("frame-{n:02}.png"));
                        say("Taking a frame from the recording");
                        recording_still(
                            &brief.resolve(dir, m),
                            recording_story(read, *material),
                            brief.frame,
                            *at,
                            &png,
                            &score.look_words,
                        )?;
                        png
                    }
                    None => brief.resolve(dir, m),
                });
            }
            Shot::Recording { material, segments } => {
                let m = &brief.materials[*material];
                let mp4 = shots_dir.join(format!("shot-{n:02}.mp4"));
                say(&format!(
                    "Rendering {} in its Studio look",
                    path_name(&m.path)
                ));
                let story = Story {
                    segments: segments.clone(),
                    ..recording_story(read, *material)
                        .cloned()
                        .unwrap_or_default()
                };
                recording_clip(
                    &brief.resolve(dir, m),
                    &story,
                    brief.frame,
                    &mp4,
                    &score.look_words,
                )?;
                if let Some(r) = read.footage.iter().find_map(|f| match f {
                    Footage::Recording(r) if r.material == *material => Some(r),
                    _ => None,
                }) {
                    speech.extend(
                        r.speech
                            .iter()
                            .map(|&(a, b)| [a + placed.at_ms, b + placed.at_ms]),
                    );
                }
                shot.kind = "clip".into();
                shot.file = Some(mp4);
                shot.from_ms = 0;
                shot.to_ms = placed.length_ms;
                shot.audio = true;
                shot.fill = false;
            }
            Shot::Side { before, now } => {
                shot.kind = "side".into();
                let labels = brief
                    .labels
                    .clone()
                    .unwrap_or_else(|| ["Before".into(), "Now".into()]);
                for (half, label) in [(before, &labels[0]), (now, &labels[1])] {
                    let m = &brief.materials[half.material];
                    let file = if m.kind == Kind::Recording {
                        // Its whole story, once, in a square: a half of the frame is near one.
                        let mp4 = shots_dir.join(format!("side-{}.mp4", half.material));
                        if !mp4.exists() {
                            say(&format!(
                                "Rendering {} in its Studio look",
                                path_name(&m.path)
                            ));
                            recording_clip(
                                &brief.resolve(dir, m),
                                &recording_story(read, half.material)
                                    .cloned()
                                    .unwrap_or_default(),
                                Frame::Square,
                                &mp4,
                                &score.look_words,
                            )?;
                        }
                        mp4
                    } else {
                        brief.resolve(dir, m)
                    };
                    shot.sides.push(PlanHalf {
                        file,
                        from_ms: half.from_ms,
                        to_ms: half.to_ms,
                        picture: m.kind == Kind::Picture,
                        label: label.clone(),
                    });
                }
            }
        }
        shots.push(shot);
    }
    let music = match (&read.song, score.song_offset_ms) {
        (Some(song), Some(offset)) => Some(PlanMusic {
            file: brief.resolve(dir, &brief.materials[song.material]),
            offset_ms: offset,
            gain: 0.9,
            duck: speech,
            fade_out_ms: 1_500,
        }),
        _ => {
            if score.style.is_some() {
                say("Writing the music");
            }
            studio_music(score, &speech).map(|file| PlanMusic {
                file,
                offset_ms: 0,
                gain: 1.0,
                duck: Vec::new(),
                fade_out_ms: 0,
            })
        }
    };
    Ok(FilmPlan {
        out: dir.join(FILM),
        width,
        height,
        fps: 30,
        length_ms: score.length_ms,
        colors,
        ink,
        shots,
        captions: score.captions.clone(),
        music,
    })
}

fn recording_story(read: &Read, material: usize) -> Option<&Story> {
    read.footage.iter().find_map(|f| match f {
        Footage::Recording(r) if r.material == material => Some(&r.story),
        _ => None,
    })
}

/// The recording's Studio look for a film: its own `studio.json`, in the film's shape, without
/// its own music (the film has one sound), changed by the brief's `look:` words.
fn film_doc(dir: &Path, story: Option<&Story>, frame: Frame, look: &[String]) -> super::Doc {
    let mut doc = super::Doc::load(dir);
    doc.settings.output.aspect = frame.aspect();
    doc.settings.output.short_edge = 1080;
    doc.settings.output.fps = 30;
    doc.settings.sound.on = false;
    doc.sounds.clear();
    doc.story = story.cloned();
    for words in look {
        let described = super::editor::describe(words, &doc.settings.environment);
        doc.settings.environment = described.environment;
    }
    doc
}

fn recording_clip(
    bundle: &Path,
    story: &Story,
    frame: Frame,
    out: &Path,
    look: &[String],
) -> Result<()> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let options = crate::export::Options {
        out: Some(out.to_path_buf()),
        studio: Some(film_doc(&dir, Some(story), frame, look)),
        background: true,
        ..crate::export::Options::default()
    };
    crate::export::export(&dir, &loaded, &options, &mut |_| {})?;
    Ok(())
}

fn recording_still(
    bundle: &Path,
    story: Option<&Story>,
    frame: Frame,
    at: u64,
    png: &Path,
    look: &[String],
) -> Result<()> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let options = crate::export::Options {
        studio: Some(film_doc(&dir, story, frame, look)),
        ..crate::export::Options::default()
    };
    crate::export::still(&dir, &loaded, &options, Some(at), png)
}

/// Studio's own music for the film: the form's style at the score's tempo, its drop on the
/// break, dipping where someone speaks. `music:` words change it.
fn studio_music(score: &Score, speech: &[[u64; 2]]) -> Option<PathBuf> {
    let mut sound = super::sound::style_sound(score.style?);
    sound.on = true;
    sound.music.tempo = score.tempo;
    sound.music.ending = super::sound::Ending::Ring;
    for words in &score.music_words {
        sound = super::editor::describe_sound(words, &sound).sound;
        sound.music.tempo = score.tempo;
    }
    let input = super::music::Input {
        sound: &sound,
        length_ms: score.length_ms,
        start_ms: 0,
        end_ms: score.length_ms,
        zooms: Vec::new(),
        events: Vec::new(),
        strokes: Vec::new(),
        speech: speech.iter().map(|&[a, b]| (a, b)).collect(),
        move_ms: 900,
        reference: None,
        clips: &[],
        voice: None,
        voice_cut: None,
        accent: score.break_ms,
    };
    let plan = super::music::compose(&input);
    if !plan.has_music() {
        return None;
    }
    match crate::export::render_sound(&plan, false) {
        Ok(_) => Some(plan.mix_path()),
        Err(error) => {
            crate::capture::scrawl_log(format!("Studio film: no music: {error:#}"));
            None
        }
    }
}

// MARK: - The desk's lists

/// A film on the desk.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmCard {
    pub path: PathBuf,
    pub title: String,
    pub created_ms: u64,
    pub film: Option<PathBuf>,
    pub materials: usize,
}

/// The films in `parent`, newest first.
pub fn list(parent: &Path) -> Vec<FilmCard> {
    let mut out: Vec<FilmCard> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let brief = Brief::load(&dir).ok()?;
            let words = read_words(&brief.words);
            let title = words
                .title
                .or(Some(words.idea).filter(|i| !i.is_empty()))
                .unwrap_or_else(|| path_name(&dir));
            let film = dir.join(FILM);
            Some(FilmCard {
                title,
                created_ms: brief.created_ms,
                film: film.is_file().then_some(film),
                materials: brief.materials.len(),
                path: dir,
            })
        })
        .collect();
    out.sort_by(|a, b| b.created_ms.cmp(&a.created_ms));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(segments: &[(u64, u64, u64)], beats: &[(BeatKind, u64, u64)]) -> Story {
        Story {
            segments: segments
                .iter()
                .map(|&(from_ms, to_ms, length_ms)| Segment {
                    from_ms,
                    to_ms,
                    length_ms,
                })
                .collect(),
            beats: beats
                .iter()
                .map(|&(kind, from_ms, to_ms)| super::super::story::Beat {
                    kind,
                    from_ms,
                    to_ms,
                })
                .collect(),
            break_video: [0, 0],
        }
    }

    fn recording(material: usize) -> Footage {
        Footage::Recording(RecordingRead {
            material,
            title: "Safari".into(),
            duration_ms: 40_000,
            story: story(
                &[
                    (0, 4_000, 4_000),
                    (4_000, 16_000, 4_000),
                    (16_000, 20_000, 4_000),
                    (20_000, 20_000, 1_500),
                ],
                &[
                    (BeatKind::Open, 0, 2_000),
                    (BeatKind::Line, 2_000, 8_000),
                    (BeatKind::Break, 8_000, 12_000),
                    (BeatKind::Landing, 12_000, 13_500),
                ],
            ),
            speech: Vec::new(),
        })
    }

    fn picture(material: usize, name: &str) -> Footage {
        Footage::Picture(PictureRead {
            material,
            name: name.into(),
        })
    }

    fn brief(words: &str) -> Brief {
        Brief {
            words: words.into(),
            created_ms: 0,
            ..Brief::default()
        }
    }

    #[test]
    fn words_sort_into_idea_title_lines_ask_and_name() {
        let w = read_words(
            "Scrawl Studio makes the video for you.\nDrop anything in. Write what it's about.\nTry it at scrawl.kitlangton.com\nScrawl Studio",
        );
        assert_eq!(w.idea, "Scrawl Studio makes the video for you.");
        assert_eq!(
            w.title.as_deref(),
            Some("Scrawl Studio makes the video for you")
        );
        assert_eq!(w.lines, vec!["Drop anything in", "Write what it's about"]);
        assert_eq!(w.ask.as_deref(), Some("Try it at scrawl.kitlangton.com"));
        assert_eq!(w.name.as_deref(), Some("Scrawl Studio"));
    }

    #[test]
    fn a_long_first_sentence_gives_its_first_clause_as_the_title() {
        let w = read_words(
            "Session replay for Effect: every error, failed request and rage tap, played back.",
        );
        assert_eq!(w.title.as_deref(), Some("Session replay for Effect"));
        assert!(
            w.lines.iter().any(|l| l.starts_with("every error")),
            "{:?}",
            w.lines
        );
    }

    #[test]
    fn music_and_look_lines_are_never_shown() {
        let w = read_words("A tour of the app.\nmusic: chill lofi\nlook: on a phone on a desk");
        assert_eq!(w.music, vec!["chill lofi"]);
        assert_eq!(w.look, vec!["on a phone on a desk"]);
        assert!(w.lines.is_empty());
    }

    #[test]
    fn lengths_come_from_the_templates_numbers() {
        assert_eq!(read_ms("one two three four five six"), 2_000);
        assert_eq!(read_ms("hi"), 1_000, "never under a second");
        assert_eq!(title_ms("one two three"), 2_000, "a title is read twice");
        assert_eq!(title_ms("Scrawl"), 1_500);
    }

    #[test]
    fn every_cut_is_on_the_beat() {
        let read = Read {
            words: read_words("Pictures that build.\nOne\nTwo\nThree"),
            footage: (0..5).map(|i| picture(i, &format!("p{i}.png"))).collect(),
            ..Read::default()
        };
        let score = score(&brief("Pictures that build."), &read);
        let beat = 60_000.0 / f64::from(score.tempo);
        for shot in &score.shots {
            let k = shot.at_ms as f64 / beat;
            assert!(
                (k - k.round()).abs() < 0.01,
                "cut at {} is off the beat",
                shot.at_ms
            );
        }
        assert_eq!(
            score.length_ms,
            score.shots.last().map_or(0, |s| s.at_ms + s.length_ms)
        );
    }

    #[test]
    fn a_recording_makes_a_demo_whose_break_is_the_stories() {
        let read = Read {
            words: read_words("Scrawl Studio makes the video.\nTry it at scrawl.kitlangton.com"),
            footage: vec![recording(0)],
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        assert_eq!(score.form, Form::Demo);
        let jobs: Vec<Job> = score.rows.iter().map(|r| r.job).collect();
        assert_eq!(jobs.first(), Some(&Job::Hook), "{jobs:?}");
        assert!(jobs.contains(&Job::Break), "{jobs:?}");
        assert_eq!(jobs.last(), Some(&Job::Ask), "{jobs:?}");
        // The hook is the result: the recording's last frame, the title over it.
        assert!(matches!(
            &score.shots[0].shot,
            Shot::Picture {
                title: Some(_),
                frame_of: Some(_),
                ..
            }
        ));
        let hook = score.shots[0].length_ms;
        let brk = score.break_ms.expect("a break");
        assert_eq!(brk, hook + 8_000, "the story's break, after the hook");
        // The recording shot ends on a beat: its last frame is held to it.
        let rec = &score.shots[1];
        let Shot::Recording { segments, .. } = &rec.shot else {
            panic!("{rec:?}")
        };
        let total: u64 = segments.iter().map(|s| s.length_ms).sum();
        assert_eq!(total, rec.length_ms);
    }

    #[test]
    fn lines_go_over_the_steady_stretch_and_never_the_break() {
        let read = Read {
            words: read_words(
                "A demo.\nFirst it records\nThen it cuts\nThen it scores\nThen it renders\nAnd one more line that will not fit anywhere at all now",
            ),
            footage: vec![recording(0)],
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        let brk = score.break_ms.unwrap();
        for c in &score.captions {
            assert!(
                c.at_ms + c.length_ms <= brk,
                "{c:?} runs into the break at {brk}"
            );
            assert!(c.length_ms >= read_ms(&c.text));
        }
        assert!(!score.captions.is_empty());
    }

    #[test]
    fn lines_a_short_recording_has_no_room_for_go_before_it_at_one_length() {
        // A recording that breaks at once: nothing steady to caption over.
        let quick = Footage::Recording(RecordingRead {
            material: 0,
            title: "Safari".into(),
            duration_ms: 8_000,
            story: story(
                &[(0, 6_000, 6_000)],
                &[
                    (BeatKind::Break, 0, 4_500),
                    (BeatKind::Landing, 4_500, 6_000),
                ],
            ),
            speech: Vec::new(),
        });
        let read = Read {
            words: read_words(
                "Your capture becomes a film.\nRecord it\nWrite a line\nPress Make\nScrawl Studio",
            ),
            footage: vec![quick],
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        assert!(
            score.notes.iter().all(|n| !n.starts_with("Left out")),
            "{:?}",
            score.notes
        );
        let steps: Vec<&Row> = score.rows.iter().filter(|r| r.job == Job::Step).collect();
        assert_eq!(steps.len(), 3, "{:?}", score.rows);
        // One length in beats: the grid's beat is not a whole millisecond, so allow its rounding.
        assert!(
            steps
                .iter()
                .all(|r| r.length_ms.abs_diff(steps[0].length_ms) <= 1),
            "one length"
        );
        let brk = score.break_ms.expect("a break");
        assert!(
            steps.iter().all(|r| r.at_ms + r.length_ms <= brk),
            "steady before the break"
        );
        // With a length that leaves no room, they don't stretch the film past it.
        let mut short = brief("");
        short.length_s = Some(12);
        let score = score_with(&short, &read);
        assert!(score.length_ms <= 13_000, "{}", score.length_ms);
    }

    fn score_with(brief: &Brief, read: &Read) -> Score {
        super::score(brief, read)
    }

    #[test]
    fn a_name_says_which_side_of_a_before_and_now_it_is() {
        let of = |name: &str| Role::of_name(Path::new(name));
        assert_eq!(of("jobs-before.th.jpg"), Some(Role::Before));
        assert_eq!(of("Before.png"), Some(Role::Before));
        assert_eq!(of("tell.now.mp4"), Some(Role::Now));
        assert_eq!(of("paused-after-en.mp4"), Some(Role::Now));
        // A word that only holds one is not one.
        assert_eq!(of("known-snowfall.mp4"), None);
        assert_eq!(of("beforehand.mp4"), None);
    }

    fn clip(material: usize, ms: u64) -> Footage {
        Footage::Video(VideoRead {
            material,
            name: format!("c{material}.mp4"),
            duration_ms: ms,
            motion: Vec::new(),
        })
    }

    fn sides(roles: [Option<Role>; 2]) -> Brief {
        let mut b = brief("Calmer buttons, everywhere");
        b.materials = roles
            .iter()
            .enumerate()
            .map(|(i, role)| Material {
                path: format!("c{i}.mp4").into(),
                kind: Kind::Video,
                role: *role,
            })
            .collect();
        b
    }

    #[test]
    fn a_before_and_now_opens_on_itself_plays_in_step_and_ends_on_the_proof() {
        let read = Read {
            words: read_words("Calmer buttons, everywhere"),
            footage: vec![clip(0, 2_500), clip(1, 3_034)],
            ..Read::default()
        };
        let score = score(&sides([Some(Role::Before), Some(Role::Now)]), &read);
        assert_eq!(score.form, Form::Compare);
        // No wait before it starts: the two from the first frame, the longer's own length.
        let first = &score.shots[0];
        assert_eq!(first.at_ms, 0);
        let Shot::Side { before, now } = first.shot else {
            panic!("opens on {:?}", first.shot)
        };
        assert_eq!(
            (before.material, before.from_ms, before.to_ms),
            (0, 0, 2_500)
        );
        assert_eq!((now.material, now.to_ms), (1, 3_034));
        assert!(first.length_ms.abs_diff(3_034) <= 34, "{}", first.length_ms);
        // Then both held on their last frame, and nothing after: no cards, no music.
        assert_eq!(score.shots.len(), 2);
        let Shot::Side { before, now } = score.shots[1].shot else {
            panic!()
        };
        assert_eq!((before.from_ms, now.from_ms), (2_500, 3_034));
        assert!(
            !score
                .shots
                .iter()
                .any(|p| matches!(p.shot, Shot::Card { .. }))
        );
        assert_eq!(score.style, None);
        // The title goes over it, where it is read in time.
        assert_eq!(score.captions[0].text, "Calmer buttons, everywhere");
        assert!(score.captions[0].at_ms + score.captions[0].length_ms <= score.length_ms);
    }

    #[test]
    fn a_now_alone_is_not_a_before_and_now() {
        let read = Read {
            footage: vec![clip(0, 2_000), clip(1, 2_000)],
            ..Read::default()
        };
        let score = score(&sides([None, Some(Role::Now)]), &read);
        assert_ne!(score.form, Form::Compare);
        assert!(
            !score
                .shots
                .iter()
                .any(|p| matches!(p.shot, Shot::Side { .. }))
        );
    }

    #[test]
    fn a_before_and_now_score_checks_its_sides() {
        let read = Read {
            footage: vec![clip(0, 2_000), clip(1, 2_000)],
            ..Read::default()
        };
        let brief = sides([Some(Role::Before), Some(Role::Now)]);
        let mut score = score(&brief, &read);
        let (fatal, _) = check_score(&brief, &read, &mut score);
        assert!(fatal.is_empty(), "{fatal:?}");
        if let Shot::Side { now, .. } = &mut score.shots[0].shot {
            now.to_ms = 9_000;
        }
        let (fatal, _) = check_score(&brief, &read, &mut score);
        assert!(fatal.iter().any(|f| f.contains("now plays")), "{fatal:?}");
    }

    #[test]
    fn pictures_make_a_reveal_with_a_wait_and_the_last_filling_the_frame() {
        let read = Read {
            words: read_words("The new look."),
            footage: (0..4).map(|i| picture(i, &format!("p{i}.png"))).collect(),
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        assert_eq!(score.form, Form::Reveal);
        let jobs: Vec<Job> = score.rows.iter().map(|r| r.job).collect();
        assert_eq!(
            jobs,
            vec![
                Job::Hook,
                Job::Line,
                Job::Line,
                Job::Build,
                Job::Wait,
                Job::Reveal,
                Job::Landing
            ]
        );
        let reveal = score.shots.iter().find(|s| s.punch).unwrap();
        assert!(matches!(
            reveal.shot,
            Shot::Picture {
                fill: true,
                material: 3,
                ..
            }
        ));
        // The steady run keeps one length.
        assert_eq!(score.shots[1].length_ms, score.shots[2].length_ms);
    }

    #[test]
    fn words_alone_turn_the_last_line_over() {
        let read = Read {
            words: read_words("Studio.\nYou write\nYou drop things in\nIt makes the video"),
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        assert_eq!(score.form, Form::Words);
        let brk = score.shots.iter().find(|s| s.punch).unwrap();
        assert!(
            matches!(&brk.shot, Shot::Card { set: Type::Break, text } if text == "It makes the video")
        );
        // Every steady line holds as long as the longest needs.
        let lines: Vec<u64> = score
            .shots
            .iter()
            .filter(|s| {
                matches!(
                    &s.shot,
                    Shot::Card {
                        set: Type::Line,
                        ..
                    }
                )
            })
            .map(|s| s.length_ms)
            .collect();
        assert!(lines.windows(2).all(|w| w[0] == w[1]), "{lines:?}");
    }

    #[test]
    fn a_song_is_laid_so_its_drop_lands_on_the_break() {
        let read = Read {
            words: read_words("The new look."),
            footage: (0..4).map(|i| picture(i, &format!("p{i}.png"))).collect(),
            song: Some(SongRead {
                material: 4,
                name: "song.mp3".into(),
                duration_ms: 180_000,
                tempo: 120.0,
                first_beat_ms: 250.0,
                // Quiet for 8 bars, then the drop at bar 8.
                energy: [vec![0.3; 8], vec![0.9; 8]].concat(),
            }),
            ..Read::default()
        };
        let score = score(&brief(""), &read);
        let offset = score.song_offset_ms.unwrap();
        let drop = 250.0 + 8.0 * 2_000.0;
        let brk = score.break_ms.unwrap() as f64;
        assert!(
            (offset as f64 + brk - drop).abs() < 1.0,
            "offset {offset}, break {brk}"
        );
        assert_eq!(score.tempo, 120.0);
    }

    #[test]
    fn a_short_length_makes_a_sting() {
        let read = Read {
            words: read_words("Scrawl Studio"),
            footage: vec![picture(0, "hero.png")],
            ..Read::default()
        };
        let mut b = brief("");
        b.length_s = Some(5);
        let score = score(&b, &read);
        assert_eq!(score.form, Form::Sting);
        assert!(score.rows.iter().any(|r| r.job == Job::Break));
    }

    #[test]
    fn the_hand_over_has_the_templates_parts() {
        let read = Read {
            words: read_words("A demo.\nTry it now"),
            footage: vec![recording(0)],
            ..Read::default()
        };
        let b = brief("");
        let md = score_md(&score(&b, &read), &b);
        for part in [
            "## Idea",
            "## Shape",
            "## Score",
            "## Casting",
            "## Yours to do",
            "Total:",
        ] {
            assert!(md.contains(part), "no {part} in\n{md}");
        }
        assert!(md.contains("intense |"));
    }

    #[test]
    fn kinds_come_from_what_was_dropped() {
        assert_eq!(Kind::of(Path::new("/x/a.MOV")), Some(Kind::Video));
        assert_eq!(Kind::of(Path::new("/x/a.heic")), Some(Kind::Picture));
        assert_eq!(Kind::of(Path::new("/x/a.m4a")), Some(Kind::Song));
        assert_eq!(Kind::of(Path::new("/x/notes.md")), Some(Kind::Words));
        assert_eq!(Kind::of(Path::new("/x/a.zip")), None);
    }

    #[test]
    fn a_brief_is_made_added_to_and_listed() {
        let parent =
            std::env::temp_dir().join(format!("scrawl-film-test-{}", crate::make_bundle_id()));
        let dir = create(&parent, &brief("A film about pictures.")).unwrap();
        let src = parent.join("hero.png");
        std::fs::write(&src, b"not really a png").unwrap();
        let notes = parent.join("notes.txt");
        std::fs::write(&notes, "Second line").unwrap();
        let said = add(&dir, &[src.clone(), notes, parent.join("x.zip")]).unwrap();
        assert_eq!(said.len(), 3, "{said:?}");
        let b = Brief::load(&dir).unwrap();
        assert_eq!(b.materials.len(), 1);
        assert!(b.resolve(&dir, &b.materials[0]).is_file());
        assert!(b.words.contains("Second line"));
        let listed = list(&parent);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "A film about pictures");
        let _ = std::fs::remove_dir_all(&parent);
    }
}
