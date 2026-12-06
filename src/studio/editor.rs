//! `scrawl studio`: the editor window (`scrawl-helper studio`, SwiftUI) driven from here.
//!
//! The helper shows the preview, the timeline and the settings, and sends each change as one
//! JSON line (`studio::Op`). This side applies it to the `Doc`, saves `studio.json`, rebuilds the
//! plan (`export::build`, the same one an export renders) and sends the new state back, so the
//! helper only draws what it's told. Export runs here too, reporting progress to the window.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::environment::{self, Environment};
use super::{Doc, Op, Placed, Wallpaper};
use crate::export;
use crate::model::{InteractionEvent, ScrawlBundle};

/// Changes to the settings closer together than this are one step to undo (a slider drag).
const COALESCE: Duration = Duration::from_millis(700);
/// Undo steps kept.
const HISTORY: usize = 200;

type Pipe = Arc<Mutex<ChildStdin>>;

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
        let presets = environment::all_presets(&environment::user_presets_path());
        Ok(json!({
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

/// The finished frame at `at_ms` as a PNG, with the capture's Studio settings.
pub fn still(bundle: &Path, at_ms: Option<u64>, png: &Path) -> Result<()> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let options = export::Options {
        studio: Some(Doc::load(&dir)),
        ..Default::default()
    };
    export::still(&dir, &loaded, &options, at_ms, png)
}

/// Applies a preset or a description to a capture's `studio.json` without the window (`scrawl
/// studio --preset`, `--describe`). Returns what changed, as a line.
pub fn change(bundle: &Path, preset: Option<&str>, text: Option<&str>) -> Result<String> {
    let (dir, _) = crate::handoff::load_bundle(bundle)?;
    let mut doc = Doc::load(&dir);
    let mut lines = Vec::new();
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
    let result = run(bundle, render, &mut || {
        if let Some(opened) = opened.take() {
            opened();
        }
    });
    if let Some(opened) = opened.take() {
        opened();
    }
    result
}

fn run(
    bundle: &Path,
    render: Option<(PathBuf, Option<u64>)>,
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
    };
    let state = session.state()?;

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
    let pipe: Pipe = Arc::new(Mutex::new(child.stdin.take().context("No helper stdin")?));
    let stdout = child.stdout.take().context("No helper stdout")?;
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
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let op = match serde_json::from_str::<Op>(&line) {
            Ok(op) => op,
            Err(error) => {
                crate::capture::scrawl_log(format!("Studio: unreadable request {line:?}: {error}"));
                continue;
            }
        };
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
        let Ok(mut session) = session.lock() else {
            break;
        };
        let before = session.doc.clone();
        let changed = session.apply(&op);
        answer_or_undo(&mut session, &pipe, &op, before, changed);
    }
    // Let an export in flight finish before the process (the CLI) exits.
    while exporting.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.wait();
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
