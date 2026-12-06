//! `scrawl studio`: the editor window (`scrawl-helper studio`, SwiftUI) driven from here.
//!
//! The helper shows the preview, the timeline and the settings, and sends each change as one
//! JSON line (`studio::Op`). This side applies it to the `Doc`, saves `studio.json`, rebuilds the
//! plan (`export::build`, the same one an export renders) and sends the new state back, so the
//! helper only draws what it's told. Export runs here too, reporting progress to the window.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::environment::{self, Environment};
use super::music::{self, Match, SoundPlan};
use super::sound::{self, Sound};
use super::{Doc, Op, Placed, Wallpaper};
use crate::export;
use crate::model::{InteractionEvent, ScrawlBundle};

/// Changes to the settings closer together than this are one step to undo (a slider drag).
const COALESCE: Duration = Duration::from_millis(700);
/// Undo steps kept.
const HISTORY: usize = 200;

/// Where the window's messages go: the helper's stdin, or this process's stdout when Scrawl
/// Studio shows the window (`serve`).
type Pipe = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(pipe: &Pipe, value: &Value) {
    if let Ok(mut stdin) = pipe.lock() {
        let _ = writeln!(stdin, "{value}");
        let _ = stdin.flush();
    }
}

struct Session {
    dir: PathBuf,
    bundle: ScrawlBundle,
    source: export::Source,
    doc: Doc,
    timeline: Vec<Placed>,
    undo: Vec<Doc>,
    redo: Vec<Doc>,
    last_settings: Option<Instant>,
    /// The sound the last state planned, and how close each render came to the reference.
    sound: Option<SoundPlan>,
    matches: std::collections::HashMap<String, Match>,
}

impl Session {
    /// The whole state the window shows.
    fn state(&mut self) -> Result<Value> {
        let options = export::Options {
            studio: Some(self.doc.clone()),
            ..Default::default()
        };
        // A bug in planning must cost one change, never the window (and with it, unsaved work):
        // a panic here comes back as an error and the loop puts the last good settings back.
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            export::build(&self.source, &self.bundle, &options, Path::new(""))
        }))
        .map_err(|panic| {
            let why = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("unknown");
            anyhow::anyhow!("Studio couldn't plan the camera for that ({why})")
        })??;
        self.timeline = built.zooms;
        self.sound = built.sound;
        let presets = environment::all_presets(&environment::user_presets_path());
        let sound_presets = sound::all_presets(&sound::user_presets_path());
        let sound = self.sound.as_ref().map(|plan| {
            let mix = plan.mix_path();
            json!({
                "lane": plan.lane(),
                "mix": mix,
                "ready": mix.is_file(),
                "music": plan.has_music(),
                "match": self.matches.get(&plan.hash()),
            })
        });
        Ok(json!({
            "sound": sound,
            "soundPresets": sound_presets.iter().map(|p| json!({
                "name": p.name, "builtIn": p.built_in, "style": p.sound.music.style,
            })).collect::<Vec<_>>(),
            "soundPreset": sound::preset_name(&self.doc.settings.sound, &sound_presets),
            "reference": self.doc.reference.as_ref().map(|r| json!({
                "name": r.name, "summary": r.analysis.summary(), "path": r.path,
            })),
            "doc": self.doc,
            "plan": built.plan,
            "timeline": self.timeline,
            "canUndo": !self.undo.is_empty(),
            "canRedo": !self.redo.is_empty(),
            "readingLayout": self.source.reading_layout(),
            "presets": presets_json(&presets),
            "preset": environment::preset_name(&self.doc.settings.environment, &presets),
        }))
    }
}

/// The presets for the window: name, whose, and the colours its tile shows.
fn presets_json(presets: &[environment::Preset]) -> Value {
    let flat = std::iter::once(json!({
        "name": environment::FLAT,
        "builtIn": true,
        "colors": Wallpaper::Dusk.colors().map(|c| super::environment::Rgb(c).to_hex()),
    }));
    Value::Array(
        flat.chain(presets.iter().map(|p| {
            let w = &p.environment.world;
            json!({
                "name": p.name,
                "builtIn": p.built_in,
                "colors": [w.top, w.bottom, if w.floor_on { w.floor } else { w.bottom }],
                "device": p.environment.device.kind,
            })
        }))
        .collect(),
    )
}

/// What a description did, for the window and the command line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Description {
    pub environment: Environment,
    pub understood: Vec<String>,
    pub unknown: Vec<String>,
    /// Read by the on-device model rather than the word list.
    pub by_model: bool,
}

impl Description {
    pub fn json(&self) -> Value {
        json!({
            "understood": self.understood,
            "unknown": self.unknown,
            "by": if self.by_model { "model" } else { "words" },
        })
    }

    pub fn line(&self) -> String {
        let mut line = if self.understood.is_empty() {
            "Nothing to change".to_owned()
        } else {
            self.understood.join(" · ")
        };
        if self.by_model {
            line = format!("{line} (on-device model)");
        }
        if !self.unknown.is_empty() {
            line = format!("{line}; not understood: {}", self.unknown.join(", "));
        }
        line
    }
}

/// `text` read into the environment: the word list first, and when it leaves words it can't
/// place, the on-device model (when this Mac has it).
pub fn describe(text: &str, current: &Environment) -> Description {
    let presets = environment::all_presets(&environment::user_presets_path());
    let words = super::describe::describe(text, current, &presets);
    let local = Description {
        environment: words.environment,
        understood: words.understood,
        unknown: words.unknown,
        by_model: false,
    };
    if local.unknown.is_empty() {
        return local;
    }
    let input = json!({
        "prompt": text,
        "environment": current,
        "properties": environment::schema(),
    });
    match crate::helper::describe_environment(&input) {
        Ok(changes) => {
            // The model's changes go over what the words already did (it read them too, so where
            // both set something, its reading wins).
            let mut environment = local.environment;
            let mut understood = local.understood.clone();
            environment.on = true;
            let changed = environment.merge(&changes);
            if changed.is_empty() && environment == local.environment {
                return local;
            }
            understood.extend(changed.iter().map(|p| (*p).to_owned()));
            Description {
                environment,
                understood,
                unknown: Vec::new(),
                by_model: true,
            }
        }
        Err(error) => {
            crate::capture::scrawl_log(format!("Studio describe: on-device model: {error:#}"));
            local
        }
    }
}

/// What a description of the sound did.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundDescription {
    pub sound: Sound,
    pub understood: Vec<String>,
    pub unknown: Vec<String>,
    pub by_model: bool,
}

impl SoundDescription {
    fn as_description(&self) -> Description {
        Description {
            environment: Environment::default(),
            understood: self.understood.clone(),
            unknown: self.unknown.clone(),
            by_model: self.by_model,
        }
    }

    pub fn json(&self) -> Value {
        self.as_description().json()
    }

    pub fn line(&self) -> String {
        self.as_description().line()
    }
}

const SOUND_MODEL: &str = "You set up the music and sound of a screen-recording video in a \
    video editor: the style of music, its tempo, key, energy and parts (drums, bass, chords, pad, \
    arpeggio, melody) and their instruments, sound effects on what happens in the video, the mix, \
    and how the speaker's voice is processed.";

/// `text` read into the sound: the word list first, the on-device model for what it can't place.
pub fn describe_sound(text: &str, current: &Sound) -> SoundDescription {
    let presets = sound::all_presets(&sound::user_presets_path());
    let words = sound::describe(text, current, &presets);
    let local = SoundDescription {
        sound: words.sound,
        understood: words.understood,
        unknown: words.unknown,
        by_model: false,
    };
    if local.unknown.is_empty() {
        return local;
    }
    let input = json!({
        "prompt": text,
        "instructions": SOUND_MODEL,
        "current": current,
        "properties": sound::schema(),
    });
    match crate::helper::describe_environment(&input) {
        Ok(changes) => {
            let mut sound = local.sound;
            sound.on = true;
            let changed = sound.merge(&changes);
            if changed.is_empty() {
                return local;
            }
            let mut understood = local.understood.clone();
            understood.extend(changed.iter().map(|p| (*p).to_owned()));
            SoundDescription {
                sound,
                understood,
                unknown: Vec::new(),
                by_model: true,
            }
        }
        Err(error) => {
            crate::capture::scrawl_log(format!("Studio sound: on-device model: {error:#}"));
            local
        }
    }
}

/// A song read for the music to be made like it.
pub fn reference(song: &Path) -> Result<music::Reference> {
    let analysis = crate::helper::analyze_song(song)
        .with_context(|| format!("Could not read {}", song.display()))?;
    anyhow::ensure!(analysis.tempo > 0.0, "No beat found in {}", song.display());
    Ok(music::Reference {
        path: song.to_path_buf(),
        name: song
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        analysis,
    })
}

/// The take (`seed`) among the next `tries` whose music comes closest to the reference, and
/// how close; `report` hears each try.
fn closest_take(
    source: &export::Source,
    bundle: &ScrawlBundle,
    doc: &Doc,
    tries: u32,
    report: &mut dyn FnMut(u32),
) -> Result<(f32, Match)> {
    let reference = doc
        .reference
        .as_ref()
        .context("Choose a song to match first")?;
    let mut best: Option<(f32, Match)> = None;
    let first = doc.settings.sound.music.seed.max(1.0);
    for k in 0..tries {
        report(k);
        let mut doc = doc.clone();
        doc.settings.sound.on = true;
        doc.settings.sound.music.seed = ((first - 1.0 + k as f32) % 999.0) + 1.0;
        let options = export::Options {
            studio: Some(doc.clone()),
            ..Default::default()
        };
        let built = export::build(source, bundle, &options, Path::new(""))?;
        let Some(plan) = built.sound else { continue };
        let Some(made) = export::render_sound(&plan, true)? else {
            continue;
        };
        let m = music::compare(&made, &reference.analysis);
        if best.is_none_or(|(_, b)| m.score > b.score) {
            best = Some((doc.settings.sound.music.seed, m));
        }
    }
    best.context("No take could be made")
}

/// Renders the capture's sound (its `studio.json`) to `out`: the mix the export uses.
pub fn mix(bundle: &Path, out: &Path) -> Result<String> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let doc = Doc::load(&dir);
    let source = export::Source::open(&dir, &loaded)?;
    let options = export::Options {
        studio: Some(doc.clone()),
        ..Default::default()
    };
    let built = export::build(&source, &loaded, &options, Path::new(""))?;
    let plan = built
        .sound
        .context("The sound is off for this capture (turn it on with --sound STYLE)")?;
    let analysis = export::render_sound(&plan, doc.reference.is_some())?;
    std::fs::copy(plan.mix_path(), out)
        .with_context(|| format!("Could not write {}", out.display()))?;
    let mut line = format!(
        "Wrote {} · {} · {:.0} BPM · {} · {}",
        out.display(),
        sound::style_title(plan.style),
        plan.tempo,
        plan.lane()["key"].as_str().unwrap_or(""),
        plan.sections
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>()
            .join(" "),
    );
    if let (Some(made), Some(reference)) = (analysis, &doc.reference) {
        let m = music::compare(&made, &reference.analysis);
        line.push_str(&format!(
            " · {:.0}% like {}",
            m.score * 100.0,
            reference.name
        ));
    }
    Ok(line)
}

/// The finished frame at `at_ms` as a PNG, with the capture's Studio settings.
pub fn still(bundle: &Path, at_ms: Option<u64>, png: &Path) -> Result<()> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let options = export::Options {
        studio: Some(Doc::load(&dir)),
        ..Default::default()
    };
    export::still(&dir, &loaded, &options, at_ms, png)
}

/// What `scrawl studio` changes without the window.
#[derive(Default)]
pub struct Changes<'a> {
    pub preset: Option<&'a str>,
    pub text: Option<&'a str>,
    pub sound: Option<&'a str>,
    pub sound_text: Option<&'a str>,
    pub reference: Option<&'a Path>,
    /// Make a story (`scrawl studio --story`), or go back to the whole recording.
    pub story: Option<bool>,
}

impl Changes<'_> {
    pub fn any(&self) -> bool {
        self.preset.is_some()
            || self.text.is_some()
            || self.sound.is_some()
            || self.sound_text.is_some()
            || self.reference.is_some()
            || self.story.is_some()
    }
}

/// Applies presets, descriptions and a reference song to a capture's `studio.json` without the
/// window (`scrawl studio --preset`, `--describe`, `--sound`, `--sound-describe`, `--reference`).
/// Returns what changed, as lines.
pub fn change_all(bundle: &Path, changes: &Changes) -> Result<String> {
    let (preset, text) = (changes.preset, changes.text);
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let mut doc = Doc::load(&dir);
    let mut lines = Vec::new();
    match changes.story {
        Some(true) => {
            let source = export::Source::open(&dir, &loaded)?;
            let duration = source.probe.duration_ms;
            let story = super::story::create(&source.video, duration, &loaded, doc.trim);
            lines.push(story.summary(duration));
            tell_story(&mut doc, story);
        }
        Some(false) => {
            doc.story = None;
            lines.push("Story: off, the whole recording".into());
        }
        None => {}
    }
    if let Some(song) = changes.reference {
        let reference = reference(song)?;
        lines.push(format!(
            "Reference: {} ({})",
            reference.name,
            reference.analysis.summary()
        ));
        doc.reference = Some(reference);
        doc.settings.sound.on = true;
    }
    if let Some(name) = changes.sound {
        let user = sound::user_presets_path();
        doc.settings.sound = sound::apply_preset(&doc.settings.sound, name, &user)
            .with_context(|| format!("No sound named {name:?}"))?;
        lines.push(format!("Sound: {name}"));
    }
    if let Some(text) = changes.sound_text {
        let described = describe_sound(text, &doc.settings.sound);
        doc.settings.sound = described.sound;
        lines.push(format!("Sound: {}", described.line()));
    }
    if let Some(name) = preset {
        let environment = environment::apply_preset(
            &doc.settings.environment,
            name,
            &environment::user_presets_path(),
        )
        .with_context(|| format!("No preset named {name:?}"))?;
        doc.settings.environment = environment;
        lines.push(format!("Preset: {name}"));
    }
    if let Some(text) = text {
        let described = describe(text, &doc.settings.environment);
        doc.settings.environment = described.environment;
        lines.push(described.line());
    }
    doc.save(&dir)?;
    lines.push(format!("Saved {}", dir.join(super::FILE).display()));
    Ok(lines.join("\n"))
}

/// A new story in `doc`. Its sound is turned on, because the music's drop is one of the
/// break's devices.
fn tell_story(doc: &mut Doc, story: super::story::Story) {
    doc.story = Some(story);
    doc.settings.sound.on = true;
}

/// Where the pointer was at `t` (video clock).
fn pointer_at(source: &export::Source, bundle: &ScrawlBundle, t: u64) -> Option<[f32; 2]> {
    {
        let t = t + bundle.video_offset_ms;
        match &source.track {
            Some(track) => {
                let i = track.samples.partition_point(|s| s.0 <= t);
                track
                    .samples
                    .get(i.max(1) - 1)
                    .map(|s| [s.1, s.2])
                    .filter(|p| p.iter().all(|v| (0.0..=1.0).contains(v)))
            }
            None => {
                let i = bundle.cursor.partition_point(|s| s.0 <= t);
                bundle.cursor.get(i.max(1) - 1).map(|s| [s.1, s.2])
            }
        }
    }
}

impl Session {
    /// A new environment as one step to undo (never joined with a slider drag).
    fn set_environment(&mut self, environment: Environment) -> bool {
        let mut settings = self.doc.settings;
        settings.environment = environment;
        self.last_settings = None;
        let changed = self.apply(&Op::Settings { settings });
        self.last_settings = None;
        changed
    }

    /// A new sound as one step to undo.
    fn set_sound(&mut self, sound: Sound) -> bool {
        let mut settings = self.doc.settings;
        settings.sound = sound;
        self.last_settings = None;
        let changed = self.apply(&Op::Settings { settings });
        self.last_settings = None;
        changed
    }

    /// The whole doc replaced, as one step to undo.
    fn replace_doc(&mut self, doc: Doc) -> bool {
        if doc == self.doc {
            return false;
        }
        self.undo.push(std::mem::replace(&mut self.doc, doc));
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last_settings = None;
        true
    }

    fn apply(&mut self, op: &Op) -> bool {
        match op {
            Op::Preset { name } => {
                let user = environment::user_presets_path();
                match environment::apply_preset(&self.doc.settings.environment, name, &user) {
                    Some(environment) => self.set_environment(environment),
                    None => false,
                }
            }
            Op::SavePreset { name } => {
                let path = environment::user_presets_path();
                if let Err(error) =
                    environment::save_user_preset(&path, name, &self.doc.settings.environment)
                {
                    crate::capture::scrawl_log(format!("Studio: preset not saved: {error:#}"));
                }
                false
            }
            Op::DeletePreset { name } => {
                let path = environment::user_presets_path();
                if let Err(error) = environment::delete_user_preset(&path, name) {
                    crate::capture::scrawl_log(format!("Studio: preset not deleted: {error:#}"));
                }
                false
            }
            // Read on its own thread (`run`), then applied as `set_environment`.
            Op::Describe { .. } => false,
            Op::SoundPreset { name } => {
                let user = sound::user_presets_path();
                match sound::apply_preset(&self.doc.settings.sound, name, &user) {
                    Some(sound) => self.set_sound(sound),
                    None => false,
                }
            }
            Op::SaveSoundPreset { name } => {
                let path = sound::user_presets_path();
                if let Err(error) = sound::save_user_preset(&path, name, &self.doc.settings.sound) {
                    crate::capture::scrawl_log(format!(
                        "Studio: sound preset not saved: {error:#}"
                    ));
                }
                false
            }
            Op::DeleteSoundPreset { name } => {
                let path = sound::user_presets_path();
                if let Err(error) = sound::delete_user_preset(&path, name) {
                    crate::capture::scrawl_log(format!(
                        "Studio: sound preset not deleted: {error:#}"
                    ));
                }
                false
            }
            Op::DescribeSound { .. } | Op::MatchReference => false,
            Op::Reference { path: None } => {
                if self.doc.reference.is_none() {
                    return false;
                }
                let mut doc = self.doc.clone();
                doc.reference = None;
                self.replace_doc(doc)
            }
            Op::Reference { path: Some(_) } => false,
            Op::Sky { path: None } => {
                let own = self.doc.settings.environment.world.sky.as_str() == "own";
                if self.doc.sky_file.is_none() && !own {
                    return false;
                }
                let mut doc = self.doc.clone();
                doc.sky_file = None;
                if own {
                    doc.settings.environment.world.sky = environment::Name::new("painted");
                }
                self.replace_doc(doc)
            }
            Op::Sky { path: Some(_) } => false,
            Op::Undo => {
                let Some(previous) = self.undo.pop() else {
                    return false;
                };
                self.redo.push(std::mem::replace(&mut self.doc, previous));
                self.last_settings = None;
                true
            }
            Op::Redo => {
                let Some(next) = self.redo.pop() else {
                    return false;
                };
                self.undo.push(std::mem::replace(&mut self.doc, next));
                self.last_settings = None;
                true
            }
            _ => {
                let before = self.doc.clone();
                let duration = self.source.probe.duration_ms;
                let timeline = std::mem::take(&mut self.timeline);
                let (source, bundle) = (&self.source, &self.bundle);
                let changed = self
                    .doc
                    .apply(op, &timeline, duration, |t| pointer_at(source, bundle, t));
                self.timeline = timeline;
                if !changed {
                    return false;
                }
                let settings = matches!(op, Op::Settings { .. });
                let joined =
                    settings && self.last_settings.is_some_and(|at| at.elapsed() < COALESCE);
                if !joined {
                    self.undo.push(before);
                    if self.undo.len() > HISTORY {
                        self.undo.remove(0);
                    }
                }
                self.last_settings = settings.then(Instant::now);
                self.redo.clear();
                true
            }
        }
    }
}

/// What happened in the recording, for the timeline's event lane: `[t, kind]` on the video clock.
fn events(bundle: &ScrawlBundle) -> Vec<Value> {
    let offset = bundle.video_offset_ms;
    let mut out: Vec<(u64, &str)> = bundle
        .events
        .iter()
        .filter_map(|e| match e {
            InteractionEvent::Click { t, .. } => Some((*t, "click")),
            InteractionEvent::Drag { t, .. } => Some((*t, "drag")),
            InteractionEvent::Scroll { t, .. } => Some((*t, "scroll")),
            InteractionEvent::Key { t, .. } => Some((*t, "key")),
            _ => None,
        })
        .chain(bundle.strokes.iter().map(|s| (s.t0, "ink")))
        .filter(|(t, _)| *t >= offset)
        .map(|(t, kind)| (t - offset, kind))
        .collect();
    out.sort_by_key(|e| e.0);
    out.into_iter().map(|(t, kind)| json!([t, kind])).collect()
}

/// What was said, for the timeline: `[t0, t1, text]` on the video clock.
fn words(bundle: &ScrawlBundle) -> Vec<Value> {
    let offset = bundle.video_offset_ms as i64;
    bundle
        .transcript
        .segments
        .iter()
        .filter(|s| !s.text.trim().is_empty() && s.t1 as i64 >= offset)
        .map(|s| {
            json!([
                (s.t0 as i64 - offset).max(0),
                s.t1 as i64 - offset,
                s.text.trim()
            ])
        })
        .collect()
}

/// Renders waiting their turn: one at a time, and only the newest of those asked for.
#[derive(Default)]
struct Renders {
    running: bool,
    wanted: Option<(SoundPlan, Option<music::Analysis>)>,
}

type RenderQueue = Arc<Mutex<Renders>>;

/// Renders the sound the session last planned unless it already is (and reads how close it
/// came to the reference); the window hears `soundReady` with the mix to play.
fn render_sound(session: &Arc<Mutex<Session>>, pipe: &Pipe, queue: &RenderQueue) {
    let wanted = {
        let Ok(s) = session.lock() else { return };
        let Some(plan) = s.sound.clone() else { return };
        let reference = s
            .doc
            .reference
            .as_ref()
            .filter(|_| plan.has_music())
            .map(|r| r.analysis.clone());
        let unmatched = reference.is_some() && !s.matches.contains_key(&plan.hash());
        if plan.mix_path().is_file() && !unmatched {
            return;
        }
        (plan, reference)
    };
    let Ok(mut q) = queue.lock() else { return };
    q.wanted = Some(wanted);
    if q.running {
        return;
    }
    q.running = true;
    drop(q);
    let (session, thread_pipe, thread_queue) =
        (Arc::clone(session), Arc::clone(pipe), Arc::clone(queue));
    let spawned = std::thread::Builder::new()
        .name("scrawl-studio-sound".into())
        .spawn(move || {
            loop {
                let next = {
                    let Ok(mut q) = thread_queue.lock() else { return };
                    match q.wanted.take() {
                        Some(next) => next,
                        None => {
                            q.running = false;
                            return;
                        }
                    }
                };
                let (plan, reference) = next;
                let started = Instant::now();
                match export::render_sound(&plan, reference.is_some()) {
                    Ok(analysis) => {
                        let m = analysis
                            .zip(reference.as_ref())
                            .map(|(made, wanted)| music::compare(&made, wanted));
                        if let Some(m) = m
                            && let Ok(mut s) = session.lock()
                        {
                            s.matches.insert(plan.hash(), m);
                        }
                        crate::capture::scrawl_log(format!(
                            "Studio sound: rendered in {:.1}s{}",
                            started.elapsed().as_secs_f32(),
                            m.map(|m| format!(", {:.0}% like the reference", m.score * 100.0))
                                .unwrap_or_default()
                        ));
                        send(
                            &thread_pipe,
                            &json!({"soundReady": {"mix": plan.mix_path(), "match": m}}),
                        );
                    }
                    Err(error) => {
                        crate::capture::scrawl_log(format!("Studio sound: {error:#}"));
                        send(
                            &thread_pipe,
                            &json!({"soundError": {"mix": plan.mix_path(), "error": format!("{error:#}")}}),
                        );
                    }
                }
            }
        });
    if spawned.is_err()
        && let Ok(mut q) = queue.lock()
    {
        q.running = false;
    }
}

fn export_in_background(
    pipe: &Pipe,
    exporting: &Arc<AtomicBool>,
    dir: PathBuf,
    bundle: ScrawlBundle,
    doc: Doc,
) {
    if exporting.swap(true, Ordering::SeqCst) {
        return;
    }
    let (thread_pipe, flag) = (Arc::clone(pipe), Arc::clone(exporting));
    let spawned = std::thread::Builder::new()
        .name("scrawl-studio-export".into())
        .spawn(move || {
            let options = export::Options {
                studio: Some(doc),
                ..Default::default()
            };
            let pipe = thread_pipe;
            let mut last = -1_i32;
            let result = export::export(&dir, &bundle, &options, &mut |fraction| {
                let percent = (fraction * 100.0) as i32;
                if percent != last {
                    last = percent;
                    send(&pipe, &json!({"export": {"progress": fraction}}));
                }
            });
            match result {
                Ok(exported) => {
                    crate::capture::scrawl_log(format!(
                        "Studio export: {}",
                        export::describe(&exported)
                    ));
                    send(
                        &pipe,
                        &json!({"export": {"done": exported.path, "line": export::describe(&exported)}}),
                    );
                    let _ = crate::handoff::reveal_path(&exported.path);
                }
                Err(error) => {
                    crate::capture::scrawl_log(format!("Studio export failed: {error:#}"));
                    send(&pipe, &json!({"export": {"error": format!("{error:#}")}}));
                }
            }
            flag.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        exporting.store(false, Ordering::SeqCst);
        send(
            pipe,
            &json!({"export": {"error": "Could not start the export"}}),
        );
    }
}

/// Sends the state after a change (saving it when `changed`), with `described` when a
/// description made it.
fn answer(session: &mut Session, pipe: &Pipe, changed: bool, described: Option<Value>) {
    match session.state() {
        Ok(state) => {
            if changed && let Err(error) = session.doc.save(&session.dir) {
                crate::capture::scrawl_log(format!("Studio: could not save: {error:#}"));
            }
            let mut message = json!({ "state": state });
            if let Some(described) = described {
                message["described"] = described;
            }
            send(pipe, &message);
        }
        Err(error) => send(pipe, &json!({ "error": format!("{error:#}") })),
    }
}

/// Fetches, a thread each, the chosen sky and surface that are not here yet (`looks`): the
/// preview paints them meanwhile, and is answered again as each arrives.
fn fetch_looks(session: &Arc<Mutex<Session>>, pipe: &Pipe) {
    static FETCHING: std::sync::OnceLock<Mutex<Vec<&'static str>>> = std::sync::OnceLock::new();
    let fetching = FETCHING.get_or_init(|| Mutex::new(Vec::new()));
    let wanted = {
        let Ok(s) = session.lock() else { return };
        let env = &s.doc.settings.environment;
        if !env.on {
            return;
        }
        super::looks::missing(&env.world)
    };
    for (id, label) in wanted {
        {
            let Ok(mut f) = fetching.lock() else { return };
            if f.contains(&id) {
                continue;
            }
            f.push(id);
        }
        send(pipe, &json!({"lookTask": {"id": id, "label": label}}));
        let (session, pipe) = (Arc::clone(session), Arc::clone(pipe));
        std::thread::spawn(move || {
            let fetched = super::looks::fetch(id);
            if let Ok(mut f) = fetching.lock() {
                f.retain(|x| *x != id);
            }
            match fetched {
                Ok(()) => {
                    crate::capture::scrawl_log(format!("Studio: {label} is here"));
                    if let Ok(mut s) = session.lock() {
                        answer(&mut s, &pipe, false, None);
                    }
                    send(&pipe, &json!({"lookTask": {"id": id, "done": true}}));
                }
                Err(error) => {
                    crate::capture::scrawl_log(format!("Studio: {label}: {error:#}"));
                    send(
                        &pipe,
                        &json!({"error": format!("{label} couldn't be fetched, so it is painted: {error:#}"), "lookTask": {"id": id, "done": true}}),
                    );
                }
            }
        });
    }
}

/// `answer`, but a change the plan can't be built for is undone first.
fn answer_or_undo(session: &mut Session, pipe: &Pipe, op: &Op, before: Doc, changed: bool) {
    match session.state() {
        Ok(_) => answer(session, pipe, changed, None),
        Err(error) if changed => {
            // Keep the window on the last settings that worked, and never save the ones that
            // didn't (or the capture wouldn't open in Studio again).
            crate::capture::scrawl_log(format!("Studio: {op:?} undone: {error:#}"));
            session.doc = before;
            let error = format!("{error:#}");
            match session.state() {
                Ok(state) => send(pipe, &json!({ "state": state, "error": error })),
                Err(_) => send(pipe, &json!({ "error": error })),
            }
        }
        Err(error) => send(pipe, &json!({ "error": format!("{error:#}") })),
    }
}

/// Opens the editor on a bundle (`latest` works) and runs it until the window closes. `render`
/// draws the window to a PNG instead (at a video time) and returns. `opened` runs once the
/// window has what it shows (or the editor gave up).
pub fn open(
    bundle: &Path,
    render: Option<(PathBuf, Option<u64>)>,
    opened: impl FnOnce(),
) -> Result<()> {
    let mut opened = Some(opened);
    let result = run(bundle, render, false, &mut || {
        if let Some(opened) = opened.take() {
            opened();
        }
    });
    if let Some(opened) = opened.take() {
        opened();
    }
    result
}

/// The editor for a window Scrawl Studio shows: the same session, its messages on stdout and
/// the window's requests on stdin. It ends when Studio closes the window (stdin closes).
pub fn serve(bundle: &Path) -> Result<()> {
    run(bundle, None, true, &mut || {})
}

fn run(
    bundle: &Path,
    render: Option<(PathBuf, Option<u64>)>,
    serve: bool,
    opened: &mut dyn FnMut(),
) -> Result<()> {
    let (dir, bundle) = crate::handoff::load_bundle(bundle)?;
    let mut source = export::Source::open(&dir, &bundle)?;
    // Reading the layout from the video takes a while on a long recording: the window opens
    // without it and takes it when it's read (a picture of the window waits for it).
    source.defer_layout = render.is_none() && export::layout::Layout::load(&dir).is_none();
    let read_layout = source
        .defer_layout
        .then(|| (dir.clone(), source.video.clone(), source.probe.duration_ms));
    let title = bundle
        .target
        .app
        .clone()
        .or(bundle.target.window_title.clone())
        .unwrap_or_else(|| "Capture".into());
    let mut session = Session {
        doc: Doc::load(&dir),
        dir,
        source,
        bundle,
        timeline: Vec::new(),
        undo: Vec::new(),
        redo: Vec::new(),
        last_settings: None,
        sound: None,
        matches: std::collections::HashMap::new(),
    };
    let state = session.state()?;

    let (pipe, stdout, mut child): (Pipe, Box<dyn std::io::Read + Send>, _) = if serve {
        (
            Arc::new(Mutex::new(Box::new(std::io::stdout()))),
            Box::new(std::io::stdin()),
            None,
        )
    } else {
        let mut command = Command::new(crate::helper::path()?);
        crate::helper::place(&mut command).arg("studio");
        if let Some((path, at)) = &render {
            command.arg("--render").arg(path);
            if let Some(at) = at {
                command.arg("--at").arg(at.to_string());
            }
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("Could not open Studio")?;
        let pipe: Pipe = Arc::new(Mutex::new(Box::new(
            child.stdin.take().context("No helper stdin")?,
        )));
        let stdout = child.stdout.take().context("No helper stdout")?;
        (pipe, Box::new(stdout), Some(child))
    };
    send(
        &pipe,
        &json!({
            "init": {
                "title": title,
                "durationMs": session.source.probe.duration_ms,
                "hasPointer": session.source.track.is_some(),
                "events": events(&session.bundle),
                "words": words(&session.bundle),
                "wallpapers": Wallpaper::ALL.iter().map(|w| json!({
                    "name": w, "colors": w.colors()
                })).collect::<Vec<_>>(),
                "environment": environment::schema(),
                "sound": sound::schema(),
            },
            "state": state,
        }),
    );
    opened();

    let session = Arc::new(Mutex::new(session));
    if let Some((dir, video, duration_ms)) = read_layout {
        let (session, pipe) = (session.clone(), pipe.clone());
        std::thread::spawn(move || {
            let layout = export::layout::Layout::read(&dir, &video, duration_ms)
                .map_err(|error| {
                    crate::capture::scrawl_log(format!(
                        "Studio layout: could not read the video: {error:#}"
                    ));
                })
                .ok();
            let Ok(mut session) = session.lock() else {
                return;
            };
            session.source.settle_layout(layout);
            match session.state() {
                Ok(state) => send(&pipe, &json!({ "layoutState": state })),
                Err(error) => crate::capture::scrawl_log(format!("Studio: {error:#}")),
            }
        });
    }

    let exporting = Arc::new(AtomicBool::new(false));
    let renders: RenderQueue = Arc::default();
    render_sound(&session, &pipe, &renders);
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let op = match serde_json::from_str::<Op>(&line) {
            Ok(op) => op,
            Err(error) => {
                crate::capture::scrawl_log(format!("Studio: unreadable request {line:?}: {error}"));
                continue;
            }
        };
        if op == Op::MakeStory {
            // Reading how the screen moves takes a few seconds the first time; the window stays
            // live meanwhile.
            let (session, pipe, renders) = (
                Arc::clone(&session),
                Arc::clone(&pipe),
                Arc::clone(&renders),
            );
            let snapshot = {
                let Ok(s) = session.lock() else { break };
                (
                    s.source.video.clone(),
                    s.source.probe.duration_ms,
                    s.bundle.clone(),
                    s.doc.trim,
                )
            };
            std::thread::spawn(move || {
                let (video, duration, bundle, trim) = snapshot;
                let story = super::story::create(&video, duration, &bundle, trim);
                crate::capture::scrawl_log(format!("Studio {}", story.summary(duration)));
                {
                    let Ok(mut s) = session.lock() else { return };
                    let mut doc = s.doc.clone();
                    tell_story(&mut doc, story);
                    let changed = s.replace_doc(doc);
                    answer(&mut s, &pipe, changed, None);
                    send(&pipe, &json!({"storyTask": {"done": true}}));
                }
                render_sound(&session, &pipe, &renders);
            });
            continue;
        }
        if op == Op::Export {
            let Ok(session) = session.lock() else {
                break;
            };
            export_in_background(
                &pipe,
                &exporting,
                session.dir.clone(),
                session.bundle.clone(),
                session.doc.clone(),
            );
            continue;
        }
        if let Op::Describe { text } = &op {
            // The on-device model can take a few seconds: the window stays live meanwhile.
            let (session, pipe, text) = (Arc::clone(&session), Arc::clone(&pipe), text.clone());
            let current = {
                let Ok(s) = session.lock() else { break };
                s.doc.settings.environment
            };
            std::thread::spawn(move || {
                let described = describe(&text, &current);
                crate::capture::scrawl_log(format!("Studio describe: {}", described.line()));
                let Ok(mut session) = session.lock() else {
                    return;
                };
                let changed = session.set_environment(described.environment);
                answer(&mut session, &pipe, changed, Some(described.json()));
            });
            continue;
        }
        if let Op::DescribeSound { text } = &op {
            let (session, pipe, renders, text) = (
                Arc::clone(&session),
                Arc::clone(&pipe),
                Arc::clone(&renders),
                text.clone(),
            );
            let current = {
                let Ok(s) = session.lock() else { break };
                s.doc.settings.sound
            };
            std::thread::spawn(move || {
                let described = describe_sound(&text, &current);
                crate::capture::scrawl_log(format!("Studio sound describe: {}", described.line()));
                {
                    let Ok(mut s) = session.lock() else { return };
                    let changed = s.set_sound(described.sound);
                    let mut message = described.json();
                    message["what"] = json!("sound");
                    answer(&mut s, &pipe, changed, Some(message));
                }
                render_sound(&session, &pipe, &renders);
            });
            continue;
        }
        if let Op::Reference { path: Some(path) } = &op {
            // Reading a song takes a few seconds.
            let (session, pipe, renders, path) = (
                Arc::clone(&session),
                Arc::clone(&pipe),
                Arc::clone(&renders),
                path.clone(),
            );
            std::thread::spawn(move || {
                let read = reference(&path);
                {
                    let Ok(mut s) = session.lock() else { return };
                    match read {
                        Ok(reference) => {
                            crate::capture::scrawl_log(format!(
                                "Studio sound: reference {} ({})",
                                reference.name,
                                reference.analysis.summary()
                            ));
                            let mut doc = s.doc.clone();
                            doc.reference = Some(reference);
                            doc.settings.sound.on = true;
                            let changed = s.replace_doc(doc);
                            answer(&mut s, &pipe, changed, None);
                            send(&pipe, &json!({"soundTask": {"done": "reference"}}));
                        }
                        Err(error) => {
                            crate::capture::scrawl_log(format!("Studio sound: {error:#}"));
                            send(
                                &pipe,
                                &json!({"error": format!("{error:#}"), "soundTask": {"done": "reference"}}),
                            );
                        }
                    }
                }
                render_sound(&session, &pipe, &renders);
            });
            continue;
        }
        if op == Op::MatchReference {
            let (session, pipe, renders) = (
                Arc::clone(&session),
                Arc::clone(&pipe),
                Arc::clone(&renders),
            );
            let snapshot = {
                let Ok(s) = session.lock() else { break };
                (s.dir.clone(), s.bundle.clone(), s.doc.clone())
            };
            std::thread::spawn(move || {
                let (dir, bundle, doc) = snapshot;
                const TRIES: u32 = 6;
                let found = export::Source::open(&dir, &bundle).and_then(|mut source| {
                    source.defer_layout = true;
                    source.settle_layout(export::layout::Layout::load(&dir));
                    closest_take(&source, &bundle, &doc, TRIES, &mut |k| {
                        send(
                            &pipe,
                            &json!({"soundTask": {"task": "match", "progress": f64::from(k) / f64::from(TRIES)}}),
                        );
                    })
                });
                {
                    let Ok(mut s) = session.lock() else { return };
                    match found {
                        Ok((seed, m)) => {
                            crate::capture::scrawl_log(format!(
                                "Studio sound: take {seed} is closest ({:.0}%)",
                                m.score * 100.0
                            ));
                            let mut sound = s.doc.settings.sound;
                            sound.on = true;
                            sound.music.seed = seed;
                            let changed = s.set_sound(sound);
                            answer(&mut s, &pipe, changed, None);
                            send(&pipe, &json!({"soundTask": {"done": "match", "match": m}}));
                        }
                        Err(error) => {
                            crate::capture::scrawl_log(format!("Studio sound: {error:#}"));
                            send(
                                &pipe,
                                &json!({"error": format!("{error:#}"), "soundTask": {"done": "match"}}),
                            );
                        }
                    }
                }
                render_sound(&session, &pipe, &renders);
            });
            continue;
        }
        if let Op::Sky { path: Some(path) } = &op {
            // Baking a sky's light reads the whole picture: under a second, on its own thread.
            let (session, pipe, path) = (Arc::clone(&session), Arc::clone(&pipe), path.clone());
            send(
                &pipe,
                &json!({"lookTask": {"id": "own", "label": "your sky"}}),
            );
            std::thread::spawn(move || {
                let baked = super::looks::baked(&path);
                let Ok(mut s) = session.lock() else { return };
                match baked {
                    Ok(_) => {
                        let mut doc = s.doc.clone();
                        doc.sky_file = Some(path);
                        doc.settings.environment.on = true;
                        doc.settings.environment.world.sky = environment::Name::new("own");
                        let changed = s.replace_doc(doc);
                        answer(&mut s, &pipe, changed, None);
                        send(&pipe, &json!({"lookTask": {"id": "own", "done": true}}));
                    }
                    Err(error) => {
                        crate::capture::scrawl_log(format!("Studio sky: {error:#}"));
                        send(
                            &pipe,
                            &json!({"error": format!("{error:#}"), "lookTask": {"id": "own", "done": true}}),
                        );
                    }
                }
            });
            continue;
        }
        {
            let Ok(mut session) = session.lock() else {
                break;
            };
            let before = session.doc.clone();
            let changed = session.apply(&op);
            answer_or_undo(&mut session, &pipe, &op, before, changed);
        }
        fetch_looks(&session, &pipe);
        render_sound(&session, &pipe, &renders);
    }
    // Let an export in flight finish before the process (the CLI) exits.
    while exporting.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(child) = child.as_mut() {
        let _ = child.wait();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_and_words_are_on_the_video_clock() {
        let bundle: ScrawlBundle = serde_json::from_value(json!({
            "version": 1, "id": "t", "createdAtMs": 0, "durationMs": 5_000,
            "target": {"mode": "display", "displayId": 0,
                "frame": {"x": 0.0, "y": 0.0, "width": 100.0, "height": 100.0, "scale": 1.0}},
            "transcript": {"source": "test", "text": "hi there", "segments": [
                {"t0": 100, "t1": 400, "text": "early"},
                {"t0": 900, "t1": 1_500, "text": " hi there "}
            ]},
            "strokes": [], "marks": [], "keyframes": [], "contactSheet": "c.png",
            "videoOffsetMs": 500,
            "events": [
                {"kind": "click", "t": 200, "x": 0.1, "y": 0.1},
                {"kind": "scroll", "t": 2_500, "x": 0.1, "y": 0.1, "dx": 0.0, "dy": 3.0},
                {"kind": "click", "t": 1_000, "x": 0.5, "y": 0.5}
            ]
        }))
        .unwrap();
        assert_eq!(
            events(&bundle),
            vec![json!([500, "click"]), json!([2_000, "scroll"])]
        );
        assert_eq!(words(&bundle), vec![json!([400, 1_000, "hi there"])]);
    }
}
