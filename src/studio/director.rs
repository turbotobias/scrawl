//! Presets, and the director that follows one.
//!
//! A preset is a guide for making films: a file or a folder (a skill with its references, a style
//! guide, a brand book, example films). It is kept as a reference to where it lives, never a copy,
//! so every Make reads it as it is then: when the video template changes, the next film follows
//! the change. The video template (`~/.claude/skills/video-template`) is built in when it is there;
//! the person adds others (`scrawl film preset add`, or the desk's Add Preset…).
//!
//! With a preset chosen, Make drafts the film by Studio's own rules (`film::draft`), then hands it
//! to a director: Claude Code, run headless in the film's folder with the preset as its guide and
//! the person's words as the prompt. It rewrites `score.json`, renders it with
//! `scrawl film make . --score score.json`, looks at frames, and writes `director.md`. When it
//! fails, the film is made from Studio's own score and says so.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::film::{self, Made};

/// The built-in preset: the video template skill, where Claude Code keeps it.
pub const VIDEO_TEMPLATE: &str = "Video template";
/// The director's notes, in the film's folder.
pub const NOTES: &str = "director.md";
/// How long a director may work before it is stopped.
const LIMIT: Duration = Duration::from_secs(20 * 60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    /// The file or folder, where it lives.
    pub path: PathBuf,
    #[serde(default, skip_deserializing)]
    pub built_in: bool,
    /// What is there now, in a few words ("SKILL.md and 17 more files"); empty when it's gone.
    #[serde(default, skip_deserializing)]
    pub holds: String,
}

/// Where the person's presets are listed: beside the config.
pub fn presets_path() -> PathBuf {
    crate::handoff::default_config_path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("film-presets.json")
}

fn video_template() -> Option<PathBuf> {
    let dir = dirs::home_dir()?.join(".claude/skills/video-template");
    dir.join("SKILL.md").is_file().then_some(dir)
}

fn saved(path: &Path) -> Vec<Preset> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Every preset: the built-in ones first, then the person's, each with what it holds now.
pub fn presets() -> Vec<Preset> {
    presets_in(&presets_path())
}

fn presets_in(path: &Path) -> Vec<Preset> {
    let built_in = video_template().map(|path| Preset {
        name: VIDEO_TEMPLATE.into(),
        path,
        built_in: true,
        holds: String::new(),
    });
    built_in
        .into_iter()
        .chain(saved(path).into_iter().filter(|p| p.name != VIDEO_TEMPLATE))
        .map(|mut p| {
            p.holds = holds(&p.path);
            p
        })
        .collect()
}

pub fn find(name: &str) -> Option<Preset> {
    presets()
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

/// Adds a preset that refers to `path` (kept where it is), or points one of that name at it.
pub fn add(name: &str, path: &Path) -> Result<Preset> {
    add_in(&presets_path(), name, path)
}

fn add_in(list: &Path, name: &str, path: &Path) -> Result<Preset> {
    let name = name.trim();
    if name.is_empty() {
        bail!("A preset needs a name");
    }
    if name.eq_ignore_ascii_case(VIDEO_TEMPLATE) {
        bail!("{VIDEO_TEMPLATE} is built in: give yours another name");
    }
    let path = path
        .canonicalize()
        .with_context(|| format!("{} isn't there", path.display()))?;
    let mut all = saved(list);
    all.retain(|p| !p.name.eq_ignore_ascii_case(name));
    let preset = Preset {
        name: name.into(),
        path,
        built_in: false,
        holds: String::new(),
    };
    all.push(preset.clone());
    if let Some(dir) = list.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(list, serde_json::to_vec_pretty(&all)?)?;
    Ok(Preset {
        holds: holds(&preset.path),
        ..preset
    })
}

/// Takes a preset off the list (its files stay where they are). False when there was none.
pub fn remove(name: &str) -> Result<bool> {
    let list = presets_path();
    let mut all = saved(&list);
    let before = all.len();
    all.retain(|p| !p.name.eq_ignore_ascii_case(name));
    if all.len() == before {
        return Ok(false);
    }
    std::fs::write(&list, serde_json::to_vec_pretty(&all)?)?;
    Ok(true)
}

/// The files of a guide worth reading, relative to it: text, documents and pictures, no hidden
/// files, no dependencies, at most 400.
fn files(root: &Path) -> Vec<(PathBuf, u64)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if out.len() >= 400 {
                return;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || ["node_modules", "target", "__pycache__"].contains(&name.as_ref())
            {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(meta) = entry.metadata() {
                let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                out.push((rel, meta.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// Where a folder guide starts: its SKILL.md, README.md or index.md, else its first Markdown file.
fn entry(root: &Path, files: &[(PathBuf, u64)]) -> Option<PathBuf> {
    ["SKILL.md", "README.md", "index.md"]
        .iter()
        .map(PathBuf::from)
        .find(|name| root.join(name).is_file())
        .or_else(|| {
            files
                .iter()
                .map(|(p, _)| p.clone())
                .find(|p| p.extension().is_some_and(|e| e == "md"))
        })
}

fn holds(path: &Path) -> String {
    if path.is_file() {
        return path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    }
    if !path.is_dir() {
        return String::new();
    }
    let files = files(path);
    match (entry(path, &files), files.len()) {
        (_, 0) => "an empty folder".into(),
        (Some(entry), n) if n > 1 => format!("{} and {} more files", entry.display(), n - 1),
        (Some(entry), _) => entry.display().to_string(),
        (None, n) => format!("{n} files"),
    }
}

/// The guide, as the director is told about it.
fn guide(preset: &Preset) -> String {
    let path = &preset.path;
    if path.is_file() {
        return format!(
            "The preset \"{}\" is one file: {}. Read it whole.",
            preset.name,
            path.display()
        );
    }
    let files = files(path);
    let start = entry(path, &files);
    let mut out = format!(
        "The preset \"{}\" is the folder {}.{}\nIts files:\n",
        preset.name,
        path.display(),
        start.as_ref().map_or_else(String::new, |s| format!(
            " Start with {} and read it whole; then open each file it points you to for what this film needs.",
            s.display()
        ))
    );
    for (rel, size) in &files {
        out.push_str(&format!(
            "- {} ({} KB)\n",
            rel.display(),
            size.div_ceil(1024)
        ));
    }
    out
}

/// What score.json holds, for the director.
const SCORE_FORM: &str = r#"score.json is what renders. Times are milliseconds of the film.
- idea (string), form ("demo" | "reveal" | "words" | "sting" | "loop" | "compare"), shape ("buildAndRelease" | "calmAndShock" | "staircase" | "loop" | "sideBySide"), frame and look: keep frame and look as the brief has them.
- tempo (beats per minute) and gridOriginMs: the beat grid. A beat lasts 60000 / tempo ms; cut on beats.
- shots: the pictures, end to end in time order, each { "atMs", "lengthMs", "punch": bool, "shot": … } where shot is one of
  { "kind": "card", "text": "…", "set": "title" | "line" | "break" | "ask" | "name" }   words on the look's colours ("break" is larger with the colours turned over)
  { "kind": "recording", "material": N, "segments": [ { "fromMs", "toMs", "lengthMs" } … ] }   pieces of capture N in its own time, each played over lengthMs (less than toMs - fromMs: sped through; fromMs == toMs: that frame held). The shot lasts the sum of its pieces. Its zooms come from the capture's story.
  { "kind": "clip", "material": N, "fromMs", "toMs" }   part of clip N over the shot's length: sped through, its last frame held, or a still when fromMs == toMs
  { "kind": "picture", "material": N, "fill": bool, "title": "…" (optional), "frameOf": ms (optional) }   picture N framed on the look with a slow push, or capture N's frame at that story time with frameOf; fill fills the frame; title sets words over it
  { "kind": "empty" }   the look's colours alone: a wait
  { "kind": "side", "before": { "material": N, "fromMs", "toMs" }, "now": { "material": M, "fromMs", "toMs" } }   a before and now: the two beside each other (side by side, or one above the other when that shows them larger), labelled with brief.json's labels (default Before, Now), each played on its own clock like a clip (a picture side has no times). Materials with "role": "before" / "now" in read.json are the pair.
  "punch": the picture arrives large and settles. Keep it for the break.
- captions: [ { "atMs", "lengthMs", "text" } ] over the pictures, at the bottom.
- rows: the score's table, one row per beat: { "job", "atMs", "lengthMs", "picture", "edit", "sound", "words", "why" }; job is one of hook, orient, line, step, build, wait, break, reveal, landing, recap, ask, signOff, loopPoint. score.md is drawn from them: say in "why" how each length was computed.
- breakMs: where the largest change is; Studio's own music drops there. style: Studio's music ("ambient", "lofi", "upbeat", "house", "synthwave", "cinematic", "trap", "dnb", "piano", "chiptune") or null for none; songOffsetMs: where a given song starts playing.
- heldBack, notes, musicWords, lookWords: lists of strings; lengthMs is recomputed from the shots.
Materials are numbered as in read.json. Text on screen needs a second for every three words and never under a second; a title is read twice."#;

fn prompt(preset: &Preset, brief: &film::Brief, scrawl: &str) -> String {
    let words = if brief.words.trim().is_empty() {
        "(nothing written: find the idea in the materials)".to_string()
    } else {
        brief.words.trim().to_string()
    };
    format!(
        r#"You are directing a film in Scrawl Studio. You work in this folder, the film's own.

{guide}

Follow the preset: it is how this person wants films made, and it comes before your own habits.

What the person asked for (their words, also in brief.json):
---
{words}
---

What Studio read from what they gave is read.json: every material by its number, with a capture's story (its pieces and beats, in the capture's own time) and when someone speaks in it, a clip's liveliest stretch, a song's tempo and bars. Studio already drafted a score by its own rules: score.md to read, score.json to change.

{form}

Do this:
1. Read the preset as it says above, then brief.json, read.json and score.md.
2. Decide the film the preset and the words ask for: the idea, the shape, each beat's job and length. Rewrite score.json to it. Change only what the preset or the words give you a reason to change, and keep what Studio got right.
3. Render it: `{scrawl} film make . --score score.json`. It checks the score first and says what is wrong; fix that and run it again. It writes film.mp4 and score.md.
4. Look at the film: `ffmpeg -v error -y -ss SECONDS -i film.mp4 -frames:v 1 frames/NAME.png` (make the frames folder first), a frame at each change and across the break, and read the pictures. Fix what you see and render again. At most three renders in all.
5. Write director.md: what you changed from Studio's draft and why, in the preset's own words, and what a person still has to judge by watching it.

Work only in this folder and the preset's. Never play sound. Don't ask questions: decide, and say what you decided in director.md."#,
        guide = guide(preset),
        form = SCORE_FORM,
        scrawl = scrawl,
    )
}

/// The agent's command: `SCRAWL_FILM_AGENT`, else `claude` on the PATH or where its installers
/// put it (an app started from the Dock has a short PATH).
fn agent() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("SCRAWL_FILM_AGENT") {
        return Ok(PathBuf::from(path));
    }
    let home = dirs::home_dir().unwrap_or_default();
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain([
            home.join(".local/bin"),
            home.join(".bun/bin"),
            home.join(".claude/local"),
            home.join(".npm-global/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ])
        .map(|dir| dir.join("claude"))
        .find(|p| p.is_file())
        .context("A preset needs Claude Code to direct the film, and `claude` isn't installed (or set SCRAWL_FILM_AGENT)")
}

/// What one line of the agent's stream says it is doing, in a few words; None for the rest.
fn doing(line: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    if line["type"] != "assistant" {
        return out;
    }
    for item in line["message"]["content"].as_array().into_iter().flatten() {
        if item["type"] != "tool_use" {
            continue;
        }
        let input = &item["input"];
        let file = |key: &str| {
            input[key]
                .as_str()
                .and_then(|p| Path::new(p).file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let said = match item["name"].as_str().unwrap_or("") {
            "Read" => {
                let name = file("file_path");
                if name.ends_with(".png") || name.ends_with(".jpg") {
                    format!("Looking at {name}")
                } else {
                    format!("Reading {name}")
                }
            }
            "Write" | "Edit" | "MultiEdit" => format!("Writing {}", file("file_path")),
            "Glob" | "Grep" => "Looking through the preset".into(),
            "Bash" => {
                let command = input["command"].as_str().unwrap_or("");
                if command.contains("film make") {
                    "Rendering the director's cut".into()
                } else if command.contains("ffmpeg") {
                    "Taking frames to look at".into()
                } else {
                    "Working in the film's folder".into()
                }
            }
            _ => continue,
        };
        out.push(said);
    }
    out
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Makes the film with `preset` directing it. Studio's own score is the draft, and the film when
/// the director can't finish.
pub fn direct(
    dir: &Path,
    preset: &Preset,
    say: &mut dyn FnMut(&str),
    progress: &mut dyn FnMut(f32),
) -> Result<Made> {
    if !preset.path.exists() {
        bail!(
            "The preset \"{}\" refers to {}, which isn't there any more",
            preset.name,
            preset.path.display()
        );
    }
    let (brief, read, draft) = film::draft(dir, say)?;
    let agent = agent()?;
    let started = SystemTime::now();
    let _ = std::fs::remove_file(dir.join(NOTES));
    let film_before = modified(&dir.join(film::FILM));

    // The director runs this very binary as `scrawl`, and its `film make` keeps to Studio's
    // rules (DIRECTING) instead of starting a director of its own.
    let exe = std::env::current_exe().context("Could not locate scrawl")?;
    let bin = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(bin.clone())
            .chain(
                std::env::var_os("PATH")
                    .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
            .chain([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ]),
    )?;
    let scrawl = if exe.file_name().is_some_and(|n| n == "scrawl") {
        "scrawl".to_string()
    } else {
        exe.display().to_string()
    };
    let guide_dir = if preset.path.is_dir() {
        preset.path.clone()
    } else {
        preset
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    };
    say(&format!("{} is directing: reading the preset", preset.name));
    let mut command = Command::new(&agent);
    // Started from inside a Claude Code session (an agent running `scrawl film make`), the
    // director would inherit that session's wiring (its host's address, its session and auth
    // hand-off) and fail to sign in: it starts as a fresh `claude` in a terminal would.
    if std::env::var_os("CLAUDECODE").is_some() {
        command.env_remove("ANTHROPIC_BASE_URL");
    }
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key == "CLAUDECODE"
            || key == "CLAUDE_PID"
            || key == "CLAUDE_EFFORT"
            || key.starts_with("CLAUDE_CODE_")
            || key.starts_with("CLAUDE_AGENT_SDK_")
            || key.starts_with("CLAUDE_PREVIEW_")
        {
            command.env_remove(key.as_ref());
        }
    }
    command
        .current_dir(dir)
        .env("PATH", path)
        .env(film::DIRECTING, "1")
        .arg("-p")
        .arg(prompt(preset, &brief, &scrawl))
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--permission-mode", "acceptEdits"])
        .arg("--strict-mcp-config")
        .arg("--no-session-persistence")
        .arg("--add-dir")
        .arg(&guide_dir)
        .arg("--allowedTools")
        .args([
            "Read",
            "Glob",
            "Grep",
            "Write",
            "Edit",
            "Bash(scrawl film:*)",
            "Bash(ffmpeg:*)",
            "Bash(ffprobe:*)",
            "Bash(mkdir:*)",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(model) = std::env::var_os("SCRAWL_FILM_MODEL") {
        command.arg("--model").arg(model);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Could not start {}", agent.display()))?;
    let stdout = child.stdout.take().context("No output from the director")?;
    let began = Instant::now();
    let mut failed: Option<String> = None;
    let mut last = String::new();
    let mut steps = 0u32;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if began.elapsed() > LIMIT {
            let _ = child.kill();
            failed = Some(format!(
                "it was still working after {} minutes",
                LIMIT.as_secs() / 60
            ));
            break;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        for said in doing(&value) {
            if said != last {
                steps += 1;
                // Its work has no measure of its own: creep toward the end and never reach it.
                progress((1.0 - 0.92f32.powi(steps as i32)) * 0.95);
                say(&said);
                last = said;
            }
        }
        if value["type"] == "result" && value["is_error"].as_bool().unwrap_or(false) {
            failed = Some(
                value["result"]
                    .as_str()
                    .unwrap_or("it stopped with an error")
                    .chars()
                    .take(300)
                    .collect(),
            );
        }
    }
    let status = child.wait().context("The director didn't finish")?;
    let mut stderr = String::new();
    if let Some(mut err) = child.stderr.take() {
        use std::io::Read;
        let _ = err.read_to_string(&mut stderr);
    }
    if !status.success() && failed.is_none() {
        let tail: String = stderr.lines().rev().take(3).collect::<Vec<_>>().join(" ");
        failed = Some(if tail.is_empty() {
            format!("it exited with {status}")
        } else {
            tail
        });
    }

    // Signed out is the usual reason, and only the person can fix it: say how.
    let failed = failed.map(|reason| {
        let lower = reason.to_lowercase();
        if ["authenticate", "401", "/login", "not logged in", "invalid api key"]
            .iter()
            .any(|w| lower.contains(w))
        {
            "Claude Code isn't signed in on this Mac: run `claude` in Terminal and sign in with /login, then Make again".to_string()
        } else {
            reason
        }
    });
    let score_path = dir.join(film::SCORE_JSON);
    let score_changed = modified(&score_path).is_some_and(|t| t > started);
    let film_made =
        modified(&dir.join(film::FILM)).is_some_and(|t| t > started && Some(t) != film_before);
    let notes = dir.join(NOTES);
    let directed = film::Directed {
        preset: preset.name.clone(),
        notes: notes.is_file().then_some(notes),
    };
    let mut made = if let Some(reason) = failed.clone().filter(|_| !score_changed) {
        say("The director couldn't finish: making Studio's own cut");
        let mut made = film::make_score(dir, &brief, &read, draft, say, progress)?;
        made.notes.insert(
            0,
            format!(
                "{} couldn't direct this one ({reason}); this is Studio's own cut.",
                preset.name
            ),
        );
        made
    } else if score_changed && !film_made {
        // It changed the score and didn't render it (or its render failed): render it now.
        say("Rendering the director's cut");
        film::make_from(dir, &score_path, say, progress)?
    } else {
        let score: film::Score = serde_json::from_slice(&std::fs::read(&score_path)?)
            .context("The director left score.json unreadable")?;
        Made::of(dir, score)
    };
    if let Some(reason) = failed.filter(|_| score_changed) {
        made.notes.insert(
            0,
            format!("The director stopped early ({reason}); this is its last score."),
        );
    }
    // Studio's own cut, when the director changed nothing, is not the director's.
    if score_changed {
        made.directed_by = Some(directed);
    }
    progress(1.0);
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scrawl-presets-{}", crate::make_bundle_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_preset_refers_to_its_files_and_sees_them_change() {
        let dir = scratch();
        let guide = dir.join("brand");
        std::fs::create_dir_all(guide.join("refs")).unwrap();
        std::fs::write(guide.join("README.md"), "Our films are calm.").unwrap();
        let list = dir.join("film-presets.json");
        let preset = add_in(&list, "Brand", &guide).unwrap();
        assert_eq!(preset.holds, "README.md");
        // A file added to the folder is in the preset at once: it is never copied.
        std::fs::write(guide.join("refs/colours.md"), "Teal.").unwrap();
        let found = presets_in(&list)
            .into_iter()
            .find(|p| p.name == "Brand")
            .unwrap();
        assert_eq!(found.holds, "README.md and 1 more files");
        let told = guide_text(&found);
        assert!(told.contains("Start with README.md"), "{told}");
        assert!(told.contains("refs/colours.md"), "{told}");
        // The same name points it elsewhere; the built-in name is refused.
        let file = dir.join("one.md");
        std::fs::write(&file, "One page.").unwrap();
        add_in(&list, "brand", &file).unwrap();
        let all = saved(&list);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].path, file.canonicalize().unwrap());
        assert!(add_in(&list, "video template", &file).is_err());
        assert!(add_in(&list, "Gone", &dir.join("nope")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn guide_text(preset: &Preset) -> String {
        guide(preset)
    }

    #[test]
    fn the_stream_says_what_the_director_does() {
        let line: serde_json::Value = serde_json::json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "tool_use", "name": "Read", "input": { "file_path": "/x/SKILL.md" } },
                { "type": "tool_use", "name": "Bash", "input": { "command": "scrawl film make . --score score.json" } },
                { "type": "tool_use", "name": "Read", "input": { "file_path": "/f/frames/break.png" } },
                { "type": "text", "text": "thinking" }
            ] }
        });
        assert_eq!(
            doing(&line),
            [
                "Reading SKILL.md",
                "Rendering the director's cut",
                "Looking at break.png"
            ]
        );
        assert!(doing(&serde_json::json!({ "type": "result" })).is_empty());
    }

    #[test]
    fn the_prompt_carries_the_guide_the_words_and_the_score_form() {
        let dir = scratch();
        std::fs::write(dir.join("SKILL.md"), "Idea first.").unwrap();
        let preset = Preset {
            name: "Mine".into(),
            path: dir.clone(),
            built_in: false,
            holds: String::new(),
        };
        let brief = film::Brief {
            words: "A film about speed.".into(),
            ..film::Brief::default()
        };
        let text = prompt(&preset, &brief, "scrawl");
        assert!(text.contains("Start with SKILL.md"));
        assert!(text.contains("A film about speed."));
        assert!(text.contains("\"kind\": \"recording\""));
        assert!(text.contains("scrawl film make . --score score.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
