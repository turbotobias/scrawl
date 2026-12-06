mod agent_context;
mod audio;
mod autocrop;
// Windows looks elements up through UI Automation (`win/uia.rs`); other systems have no lookup.
mod autocrop_lab;
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    path = "ax_other.rs"
)]
mod ax;
mod capture;
#[cfg_attr(target_os = "windows", path = "win/command_line.rs")]
mod command_line;
mod command_transcriber;
mod delivery;
mod export;
#[cfg(test)]
mod feature_map;
mod handoff;
#[cfg_attr(target_os = "windows", path = "win/helper.rs")]
mod helper;
mod hex;
mod home;
mod icons;
mod improve;
mod inbox;
mod ingest_http;
mod keyframes;
#[cfg(target_os = "macos")]
mod laser_overlay;
mod live;
mod live_audio;
mod live_transcribe;
mod mic;
mod model;
mod native;
mod onboarding;
mod onboarding_window;
mod page;
mod parakeet;
mod phone;
// Lowers the output volume while recording on macOS; elsewhere a no-op.
#[cfg_attr(not(target_os = "macos"), path = "win/playback.rs")]
mod playback;
mod recorder;
mod recover;
mod render;
mod retention;
mod routing;
mod screens;
mod settings;
mod settings_window;
mod shapes;
mod shortcut;
mod sketch;
#[cfg(target_os = "macos")]
mod sparkle;
mod speech_model;
mod studio;
mod tracks;
mod transcribe;
mod ui;
mod vocabulary;
mod web;
#[cfg(target_os = "windows")]
mod win;
mod windows;
mod zoom;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};

use crate::audio::{AudioRecorder, RecordedAudio};
use crate::capture::{ScreenCaptureSession, discover_target, write_bundle_artifacts};
use crate::keyframes::select_keyframes;
use crate::model::{
    CaptureMode, DeviceInfo, InteractionEvent, Mark, RgbaFrame, SCALE, ScrawlBundle, Shape, Stroke,
    TargetFrame, TargetInfo, Tool, TranscriptData, TranscriptSegment, WordTiming, keyframe_budget,
    parse_clock_ms,
};
use crate::render::render_synthetic_demo_frame;
use crate::sketch::{marks_of, summary_markdown};

#[derive(Parser)]
#[command(
    name = "scrawl",
    version,
    about = "Shortcut-triggered screen, voice, and drawing capture for agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

fn parse_engine(name: &str) -> Result<crate::transcribe::Engine, String> {
    crate::transcribe::Engine::parse(name)
        .ok_or_else(|| "expected `apple`, `hex` or `command`".to_owned())
}

/// `scrawl hex status`: connection, models and what the next recording would use.
fn hex_status() {
    let preferred = transcribe::Engine::configured();
    println!("Preferred transcriber: {}", preferred.name());
    // Never runs the program; argv is not printed.
    let command = handoff::transcribe_command();
    if preferred == transcribe::Engine::Command {
        match &command {
            Ok(program) => println!("Command: {}", program.name()),
            Err(unusable) => println!("Command: not usable ({unusable})"),
        }
    }
    let next = |hex_model: Option<&str>| match (preferred, hex_model, &command) {
        (transcribe::Engine::Command, _, Ok(program)) => format!("Command ({})", program.name()),
        (transcribe::Engine::Hex, Some(model), _) => format!("Hex ({model})"),
        _ => transcribe::LOCAL_ENGINE_TITLE.to_owned(),
    };
    let configured = handoff::hex_model();
    println!(
        "Hex model setting: {}",
        configured.as_deref().unwrap_or("(automatic)")
    );
    let paths = hex::discovery_paths();
    let status = match hex::Client::connect_any(&paths)
        .and_then(|(client, path)| Ok((client.status()?, path)))
    {
        Ok((status, path)) => {
            println!("Discovery file: {}", path.display());
            status
        }
        Err(error) => {
            let tried: Vec<_> = paths
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            println!("Discovery files tried: {}", tried.join(", "));
            println!("Hex: not connected ({error:#})");
            println!("Next recording uses: {}", next(None));
            return;
        }
    };
    println!("Hex: connected, version {}", status.version);
    for model in &status.models {
        let state = match (model.installed, model.verified) {
            (true, true) => "ready",
            (true, false) => "installed, not verified",
            _ => "not installed",
        };
        println!("  {}\t{state}", model.id);
    }
    let chosen = hex::pick_model(&status.models, configured.as_deref());
    println!(
        "Hex model in use: {}",
        chosen.as_deref().unwrap_or("none ready")
    );
    println!("Next recording uses: {}", next(chosen.as_deref()));
}

#[derive(Subcommand, Debug)]
enum SoundCommand {
    /// Tempo, key, chords per bar, the repeating progression, groove and energy of a song, as
    /// JSON.
    Analyze { song: PathBuf },
    /// Split a song into drums, harmonic, bass, center (mostly the voice) and sides WAVs.
    Split {
        song: PathBuf,
        #[arg(long, default_value = ".")]
        out_dir: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
enum FilmCommand {
    /// Start a film in ~/Movies/Scrawl Studio from words and things to use (recordings, clips,
    /// pictures, a song, notes); prints its folder.
    New {
        /// Recordings (`.scrawl`, or `latest`), clips, pictures, a song, text files.
        materials: Vec<PathBuf>,
        /// What it's about: the first sentence is the idea; later lines go on screen; a line
        /// that asks ("Try it at …") closes it; a short last line signs off. `music:` and
        /// `look:` lines change the sound and the world instead.
        #[arg(long, default_value = "")]
        words: String,
        /// About how long, in seconds (6 or under makes a sting). Without it, as long as it needs.
        #[arg(long)]
        length: Option<u32>,
        /// wide (16:9), tall (9:16) or square.
        #[arg(long, default_value = "wide")]
        frame: String,
        /// The end leads back into the start, with no closing cards.
        #[arg(long = "loop")]
        loops: bool,
        /// The cards' colours: dusk, ocean, mint, graphite or paper.
        #[arg(long)]
        look: Option<String>,
        /// A preset to direct it (`scrawl film presets`): Claude Code follows it to rewrite
        /// Studio's own score.
        #[arg(long)]
        preset: Option<String>,
        /// The before of a before and now: the same screen on the build before the change. With
        /// `--now`, the film plays them beside each other. A file named `…before…` is one too.
        #[arg(long)]
        before: Option<PathBuf>,
        /// The now of a before and now (a file named `…after…` or `…now…` is one too).
        #[arg(long)]
        now: Option<PathBuf>,
        /// The before and now's two labels in the film's language: "Before,Now" when not given
        /// (e.g. "ก่อน,ตอนนี้").
        #[arg(long)]
        labels: Option<String>,
    },
    /// Add things to a film.
    Add {
        film: PathBuf,
        materials: Vec<PathBuf>,
        /// Add this as the before of a before and now.
        #[arg(long)]
        before: Option<PathBuf>,
        /// Add this as the now of a before and now.
        #[arg(long)]
        now: Option<PathBuf>,
    },
    /// Read the film's brief and write its score by Studio's rules: `score.md` (the idea, the
    /// shape, every beat with its computed length), `score.json` and `read.json`. Nothing is
    /// rendered.
    Score { film: PathBuf },
    /// Make the film: the score (directed by the brief's preset, if it has one), each recording
    /// in its Studio look, the music, `film.mp4`.
    Make {
        film: PathBuf,
        /// Make it from this score (the form of `score.json`) instead of writing one.
        #[arg(long)]
        score: Option<PathBuf>,
        /// JSON lines (`say`, `progress`, `done`, `error`), for Scrawl Studio.
        #[arg(long)]
        json: bool,
    },
    /// The presets a film can be directed by: guides kept where they live, read at each Make.
    Presets {
        #[arg(long)]
        json: bool,
    },
    /// Add or remove a preset.
    Preset {
        #[command(subcommand)]
        command: PresetCommand,
    },
    /// Render `film.json` as it is, after it was changed by hand or by an agent.
    Render {
        film: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// The films, newest first.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Scrawl's recent captures, for Studio's desk.
    Recordings {
        #[arg(long, default_value_t = 24)]
        count: usize,
        #[arg(long)]
        json: bool,
    },
    /// Open Scrawl Studio, with these things in a new film (none: its desk).
    Open { materials: Vec<PathBuf> },
}

#[derive(Debug, Subcommand)]
enum PresetCommand {
    /// A preset that refers to a file or folder where it is (never copied): a skill, a style
    /// guide, a brand book. The same name points it somewhere else.
    Add { name: String, path: PathBuf },
    /// Take a preset off the list; its files stay.
    Remove { name: String },
}

#[derive(Subcommand)]
enum MicCommand {
    /// The connected microphones (id, name), marking the default and the one recordings use.
    List,
    /// Record from this device id, or `default` to follow macOS.
    Set { id: String },
    /// Print the list again whenever an input is plugged in or out or the default changes.
    Watch,
}

fn mic_list() {
    let inputs = mic::inputs();
    let choice = mic::choice();
    let pick = mic::Pick::new(choice.as_ref(), &inputs);
    let using = pick.device().map(|d| d.id.clone());
    let kinds = mic::kinds();
    for input in &inputs.devices {
        let mut tags = Vec::new();
        match kinds.get(&input.id) {
            Some(mic::Kind::BuiltIn) => tags.push("built-in"),
            Some(mic::Kind::Bluetooth) => tags.push("bluetooth"),
            Some(mic::Kind::Continuity) => tags.push("iphone"),
            Some(mic::Kind::Wired) => tags.push("wired"),
            _ => {}
        }
        if inputs.default.as_deref() == Some(input.id.as_str()) {
            tags.push("default");
        }
        if using.as_deref() == Some(input.id.as_str()) {
            tags.push("recording");
        }
        println!("{}\t{}\t{}", input.id, input.name, tags.join(","));
    }
    if let Some(note) = pick.note() {
        println!("{note}");
    }
}

#[derive(Subcommand)]
enum VocabCommand {
    /// Approved names, what was heard for them, and suggestions (default).
    List,
    /// Approve names, spelled as you spell them.
    Add { names: Vec<String> },
    /// Forget a name and what was heard for it.
    Remove { name: String },
    /// Turn a suggestion down for good.
    Dismiss { name: String },
    /// Remember that `heard` was said where `meant` was meant.
    Heard { heard: String, meant: String },
    /// Suggest the names in the windows of your last captures (the newest 24 wait for approval).
    Scan {
        #[arg(default_value_t = 100)]
        captures: usize,
    },
}

fn vocab_command(command: VocabCommand) -> Result<()> {
    let mut vocabulary = vocabulary::Vocabulary::load();
    let changed = match command {
        VocabCommand::List => false,
        VocabCommand::Add { names } => {
            let mut any = false;
            for name in &names {
                any |= vocabulary.add(name);
            }
            any
        }
        VocabCommand::Remove { name } => vocabulary.remove(&name),
        VocabCommand::Dismiss { name } => {
            vocabulary.dismiss(&name);
            true
        }
        VocabCommand::Heard { heard, meant } => {
            vocabulary.add(&meant);
            vocabulary.hear(&heard, &meant);
            true
        }
        VocabCommand::Scan { captures } => {
            let mut bundles: Vec<PathBuf> = std::fs::read_dir(handoff::default_captures_dir())?
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "scrawl"))
                .collect();
            let created = |path: &PathBuf| {
                std::fs::metadata(path.join("scrawl.json"))
                    .and_then(|meta| meta.modified())
                    .ok()
            };
            bundles.sort_by_cached_key(created);
            let mut any = false;
            // Oldest first, so the newest names are the ones kept.
            for dir in bundles.iter().rev().take(captures).rev() {
                if let Ok((_, bundle)) = handoff::load_bundle(dir) {
                    any |= vocabulary::suggest_from_screen(&bundle, &mut vocabulary);
                }
            }
            any
        }
    };
    if changed {
        vocabulary.save()?;
    }
    println!("Names: {}", vocabulary.names.join(", "));
    for heard in &vocabulary.heard {
        println!("Heard \"{}\" for {}", heard.heard, heard.meant);
    }
    if !vocabulary.suggested.is_empty() {
        println!("Suggested: {}", vocabulary.suggested.join(", "));
    }
    println!("File: {}", vocabulary::path().display());
    Ok(())
}

fn parakeet_command(wav: Option<PathBuf>) -> Result<()> {
    let models = parakeet::installed();
    let chosen = parakeet::pick(&models, handoff::parakeet_model().as_deref());
    match parakeet::models_dir() {
        Some(dir) => println!("Models: {}", dir.display()),
        None => println!("Models: no home folder"),
    }
    for model in &models {
        let mark = if chosen.as_ref() == Some(model) {
            "*"
        } else {
            " "
        };
        println!("{mark} {}\t{}", model.id, model.title);
    }
    if models.is_empty() {
        println!("No Parakeet model found. Download one in VoiceInk (AI Models › Parakeet).");
    }
    println!(
        "Next recording uses: {}",
        match transcribe::Engine::preferred() {
            transcribe::Engine::Parakeet => chosen
                .as_ref()
                .map(|m| m.title.clone())
                .unwrap_or_else(|| format!(
                    "{} (no Parakeet model)",
                    transcribe::LOCAL_ENGINE_TITLE
                )),
            other => other.name().to_owned(),
        }
    );
    if let Some(wav) = wav {
        let model = chosen.context("No Parakeet model installed")?;
        let transcript = parakeet::transcribe(&wav, &model, &vocabulary::Vocabulary::load())?;
        let mut corrected = transcript.clone();
        vocabulary::correct(&mut corrected, &vocabulary::Vocabulary::load());
        println!("{}", corrected.text);
    }
    Ok(())
}

#[derive(Subcommand)]
enum HexCommand {
    /// Whether Hex is connected, its version, ready models and the transcriber Scrawl will use.
    Status,
}

#[derive(Subcommand)]
enum LabCommand {
    /// Play a capsule scene: tap-then-area, tap-then-window, tap-then-screen, picker, finish.
    Pill {
        #[arg(value_enum)]
        scene: ui::LabScene,
        /// Write a motion-lint trace of every frame here (same as `SCRAWL_MOTION_TRACE`).
        #[arg(long)]
        trace: Option<PathBuf>,
        /// Times to play it; 0 repeats until stopped (tune while it loops).
        #[arg(long, default_value_t = 1)]
        repeat: u32,
        /// Animation time scale, e.g. 0.25 for slow motion (overrides tune.json's timeScale).
        #[arg(long)]
        time_scale: Option<f32>,
        /// Leave out the plain backdrop behind the capsule.
        #[arg(long)]
        no_backdrop: bool,
    },
}

#[derive(Subcommand)]
enum TuneCommand {
    /// Every key with its live and default value, and the presets (default).
    List,
    /// Set one key, e.g. `switch.slide.duration 0.4`.
    Set { key: String, value: f32 },
    /// Apply a numbered preset (1 is Today); clears individual keys.
    Preset { number: usize },
    /// Delete tune.json: back to the built-in defaults.
    Reset,
    /// Print the live values as Rust, to bake into `Tune::DEFAULT`.
    Rust,
}

#[derive(Subcommand)]
enum Command {
    /// Launch the GPUI menu-bar and review application (the default when macOS opens Scrawl.app).
    App {
        /// Start a capture session immediately on launch.
        #[arg(long)]
        record: bool,
        /// Start capturing the cabled iPhone immediately on launch.
        #[arg(long, conflicts_with = "record")]
        iphone: bool,
    },
    /// Generate a realistic annotated demo bundle (contact sheet + keyframes + transcript).
    Demo {
        /// Output `.scrawl` bundle directory (defaults to Application Support).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Copy the generated bundle to the macOS clipboard.
        #[arg(long)]
        clipboard: bool,
        /// Draw the box and arrow with the shape tools instead of by hand (README stills).
        #[arg(long, hide = true)]
        shapes: bool,
    },
    /// List the microphones a capture recorded from (`latest` for the newest), or with `--use`
    /// make one of them its audio and rebuild its transcript and summary.
    Audio {
        /// Path to `.scrawl` bundle directory or `latest`.
        bundle: PathBuf,
        /// The track's number in the list (0 is the mix), or part of its name.
        #[arg(long = "use", value_name = "TRACK")]
        pick: Option<String>,
    },
    /// Record the screen, a window or the cabled iPhone from the terminal, for a fixed time or
    /// until Ctrl-C (`kill -INT`). It runs beside the app's own recording and any number of
    /// others, each into its own bundle, and without sound unless `--mic` asks for it.
    Record {
        /// Optional window title or app substring to target.
        #[arg(long)]
        window: Option<String>,
        /// Capture the cabled iPhone instead of the screen (live mirror window + native video).
        /// Refused (exit 75) while another recording has the phone, and ended early when the app
        /// wants it.
        #[arg(long, conflicts_with = "window")]
        iphone: bool,
        /// Recording duration in seconds (default: 5).
        #[arg(long, default_value_t = 5)]
        duration: u64,
        /// Record the microphone too and transcribe it. Only one recording has sound: this one
        /// goes without when another has the microphone, and ends early when the app starts one.
        #[arg(long)]
        mic: bool,
        /// Optional note to attach to the bundle.
        #[arg(long)]
        note: Option<String>,
        /// Output `.scrawl` bundle directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Records for every `scrawl record` of this build while the app isn't running. The first
    /// `scrawl record` starts it, and it leaves once it has nothing to record (`recorder`).
    #[command(hide = true)]
    Recorder,
    /// List the recordings that are live right now, the app's own and every `scrawl record`:
    /// who, with or without sound, for how long and into which bundle. Prints nothing when none
    /// is.
    Live {
        /// As JSON.
        #[arg(long)]
        json: bool,
    },
    /// Build a bundle from a ScrawlKit in-app recording (`.mp4` + timeline `.json`).
    Import {
        /// The recording or its timeline; defaults to the newest pair in ~/Downloads.
        recording: Option<PathBuf>,
        /// Timeline JSON, when it isn't beside the recording with the same name.
        #[arg(long)]
        timeline: Option<PathBuf>,
        /// Optional note to attach to the bundle.
        #[arg(long)]
        note: Option<String>,
        /// Output `.scrawl` bundle directory.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Copy the summary to the clipboard.
        #[arg(long)]
        clipboard: bool,
        /// Transcribe with `apple`, `hex` or `command` instead of the configured transcriber.
        #[arg(long, value_parser = parse_engine)]
        transcriber: Option<crate::transcribe::Engine>,
    },
    /// List cabled iPhones and iPads that can be captured.
    Devices,
    /// Try a one-frame ScreenCaptureKit capture in this process and print the result as JSON,
    /// once or (with `--watch`) every second, to see whether a Screen Recording grant reaches a
    /// running process. Asks for Screen Recording if it was never decided.
    #[command(hide = true)]
    SckProbe {
        /// Keep trying for this many seconds without restarting.
        #[arg(long)]
        watch: Option<u64>,
    },
    /// Transcribe a bundle's audio again with Apple Speech, in place: its transcript, each
    /// keyframe's words, `scrawl.json` and `summary.md`. Scrawl does this by itself for captures
    /// made while the speech model was still downloading.
    Retranscribe {
        /// Path to `.scrawl` bundle directory or `latest`.
        bundle: PathBuf,
    },
    /// Rebuild a bundle from its own video, audio, and input log with the current transcriber
    /// and keyframe rules.
    Reprocess {
        /// Path to `.scrawl` bundle directory or `latest`.
        bundle: PathBuf,
        /// Output `.scrawl` bundle directory (a new bundle; the original is untouched).
        #[arg(long)]
        out: PathBuf,
        /// Run N iterations of the finish pipeline (with candidate frames pre-loaded for Screen
        /// captures) to benchmark finish-to-done wall clock.
        #[arg(long, hide = true)]
        bench: Option<u32>,
        /// With `--bench` on a Screen capture: play the audio into a live transcription at this
        /// many times real time first, as if recording, so the finish only transcribes the tail.
        #[arg(long, hide = true, requires = "bench")]
        live_speed: Option<f64>,
        /// Transcribe with `apple`, `hex` or `command` instead of the configured transcriber.
        #[arg(long, value_parser = parse_engine)]
        transcriber: Option<crate::transcribe::Engine>,
        /// Turn an experiment on for this run, as `"experiments"` in `config.json` would
        /// (e.g. `agentContext`). Repeatable.
        #[arg(long = "experiment", value_name = "NAME")]
        experiments: Vec<String>,
    },
    /// Build the bundles whose build died with the app (no `scrawl.json`) in place, once each:
    /// from their input log (`unfinished.json`) if they have one, else from `recording.mp4` and
    /// `audio.wav` alone. The app runs it at launch.
    Recover {
        /// One bundle to build now, even if it was tried before.
        bundle: Option<PathBuf>,
        /// Captures folder (defaults to Scrawl's).
        #[arg(long, conflicts_with = "bundle")]
        captures: Option<PathBuf>,
    },
    /// Motion lab: replay the capsule's states on a fixed timeline with nothing captured, for
    /// traces (`--trace`, motion-lint's format), screen recordings and tuning.
    #[command(hide = true)]
    Lab {
        #[command(subcommand)]
        command: LabCommand,
    },
    /// Tune the capsule's springs live: edits `~/.config/scrawl/tune.json`, which debug builds
    /// (the lab and the installed app) re-read within a quarter second.
    #[command(hide = true)]
    Tune {
        #[command(subcommand)]
        command: Option<TuneCommand>,
    },
    /// List microphones or choose the one Mac captures record from (Settings › Recording).
    Mic {
        #[command(subcommand)]
        command: MicCommand,
    },
    /// The skies and surfaces Studio's 3D world can be made of (crates/look's catalogue, shared
    /// with PaceMap): each one's size, who made it and whether it is here. `--fetch <id>` gets one
    /// ahead of use (`all`: every one); Studio fetches what it is given on first use anyway.
    Looks {
        #[arg(long)]
        fetch: Option<String>,
    },
    /// Open a capture in Studio: a polished video whose camera follows the pointer and zooms
    /// toward clicks, with a timeline to change every zoom and settings for the camera, the
    /// pointer, the frame and the size; Export writes it to ~/Movies/Scrawl.
    Studio {
        /// Path to a `.scrawl` bundle, or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Draw the window to this PNG and exit, for checking the layout.
        #[arg(long, hide = true)]
        render: Option<PathBuf>,
        /// With `--render` or `--still`, the moment shown (video ms; story ms with a story).
        #[arg(long)]
        at: Option<u64>,
        /// Put the recording in a 3D environment from a preset (`Studio`, `Night desk`, `Neon`,
        /// `Gallery`, `Sunset`, `Deep space`, `Paper`, `Blueprint`, `Phone hero`, one you saved,
        /// or `Flat` for none), saved to the capture without opening the window.
        #[arg(long)]
        preset: Option<String>,
        /// Change the environment by describing it ("a laptop on a dark walnut desk, light from
        /// the left, slow orbit"), saved to the capture without opening the window.
        #[arg(long)]
        describe: Option<String>,
        /// Write the finished frame at `--at` to this PNG (export quality) and exit.
        #[arg(long)]
        still: Option<PathBuf>,
        /// Music, sound effects and voice for the video from a style (`Lo-fi`, `Upbeat`, `House`,
        /// `Synthwave`, `Cinematic`, `Trap`, `Drum & bass`, `Piano`, `Chiptune`, `Ambient`, one
        /// you saved, or `None` for the recording's own audio), saved without opening the window.
        #[arg(long)]
        sound: Option<String>,
        /// Change the sound by describing it ("chill lofi in A minor, no drums, auto-tune my
        /// voice"), saved without opening the window.
        #[arg(long)]
        sound_describe: Option<String>,
        /// Make the music like this song: its tempo, key, chords, groove and energy (never its
        /// melody), saved without opening the window.
        #[arg(long)]
        reference: Option<PathBuf>,
        /// Render the sound (music, effects and voice, as the export mixes it) to this WAV.
        #[arg(long)]
        mix: Option<PathBuf>,
        /// Cut a story from everything recorded (the words, ink, input, marks and how the
        /// screen moves): the quiet left out, busy stretches sped through, a steady line, one
        /// break and a landing. Saved without opening the window.
        #[arg(long, conflicts_with = "no_story")]
        story: bool,
        /// Back to the whole recording.
        #[arg(long)]
        no_story: bool,
        /// Open the window in front with the keys. Without it, a window opened from an agent's
        /// shell (no terminal) goes just behind the window in front.
        #[arg(long)]
        front: bool,
        /// Speak the editor's protocol on stdin and stdout for a window Scrawl Studio shows.
        #[arg(long, hide = true)]
        serve: bool,
    },
    /// Make a video from anything: words, recordings, clips, pictures, a song. Scrawl Studio's
    /// Make, following the video template: an idea, a shape, a score with computed lengths,
    /// cuts on the beat.
    Film {
        #[command(subcommand)]
        command: FilmCommand,
    },
    /// Read a song the way Studio's sound does (tempo, key, chords, groove, energy), or split it
    /// into parts.
    Sound {
        #[command(subcommand)]
        command: SoundCommand,
    },
    /// Fix a capture's words (select what was misheard, type what you said); names you fix are
    /// learned for next time. `--text` applies a whole new transcript without the window.
    Improve {
        /// Path to a `.scrawl` bundle, or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// The transcript as it should read, instead of opening the window.
        #[arg(long)]
        text: Option<String>,
        /// Open the window in front with the keys. Without it, a window opened from an agent's
        /// shell (no terminal) goes just behind the window in front.
        #[arg(long)]
        front: bool,
    },
    /// The names transcription spells your way (`~/.config/scrawl/vocabulary.json`).
    Vocab {
        #[command(subcommand)]
        command: Option<VocabCommand>,
    },
    /// The Parakeet models VoiceInk downloaded (FluidAudio's folder) and the one Scrawl uses.
    Parakeet {
        /// Transcribe this WAV with the chosen model (and your vocabulary) and print the text.
        #[arg(long)]
        wav: Option<PathBuf>,
    },
    /// Check the Hex transcriber: is it running, which models are ready, which one Scrawl uses.
    Hex {
        #[command(subcommand)]
        command: HexCommand,
    },
    /// Print the agent-ready summary or JSON manifest for a `.scrawl` bundle (or `latest`).
    Inspect {
        /// Path to `.scrawl` bundle directory, `scrawl.json`, or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Emit raw `scrawl.json` instead of `summary.md` (with `--marks`, the marks as JSON).
        #[arg(long)]
        json: bool,
        /// List the marks: keyframe, number as the summary shows it (✎②), time, shape, what it
        /// was drawn on, and id, for `scrawl zoom --mark`.
        #[arg(long)]
        marks: bool,
        /// Turn an experiment on for this summary (e.g. `agentContext`). Repeatable.
        #[arg(long = "experiment", value_name = "NAME")]
        experiments: Vec<String>,
    },
    /// Extract a dense burst of frames from a `.scrawl` bundle's time range (`M:SS` or seconds).
    Frames {
        /// Path to `.scrawl` bundle directory or `latest`.
        bundle: PathBuf,
        /// Start time (`0:02` or `2.0`).
        #[arg(long)]
        from: String,
        /// End time (`0:05` or `5.0`).
        #[arg(long)]
        to: String,
        /// Frames per second to extract when the bundle has a video.
        #[arg(long, default_value_t = 4)]
        fps: u32,
    },
    /// Zoom into one moment: a dense contact sheet of frames around a time, a spoken phrase or a
    /// mark, with the bundle's ink and touches drawn in and each frame's time, plus what was said.
    Zoom {
        /// Path to `.scrawl` bundle directory or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// The moment: a time (`0:12`, `12.5`) or a phrase from the narration ("width changes").
        #[arg(long, required_unless_present = "mark", conflicts_with = "mark")]
        at: Option<String>,
        /// A mark, centred with its ink drawn: its number in the summary (`2` for ✎②) or its id
        /// (`m2`). `scrawl inspect --marks` lists them.
        #[arg(long)]
        mark: Option<String>,
        /// The keyframe whose ✎① ✎② `--mark` counts (`--frame 2` for #2), when several have one.
        #[arg(long, requires = "mark")]
        frame: Option<usize>,
        /// Seconds of video to cover (a quarter before the moment, the rest after; for a mark, at
        /// least the whole mark, centred).
        #[arg(long, default_value_t = 2.0)]
        span: f64,
        /// Frames in the sheet.
        #[arg(long, default_value_t = 12)]
        frames: usize,
        /// Show the whole screen even when the bundle's keyframes are auto-cropped.
        #[arg(long)]
        full: bool,
    },
    /// Export a bundle's recording as one shareable .mp4: H.264 video cropped to the activity
    /// with the ink and click ripples burned in, AAC audio in sync, and optionally Screen
    /// Studio-style auto-zoom (`--zoom`). Encoding runs in the helper with AVFoundation.
    Export {
        /// Path to `.scrawl` bundle directory or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Output file (defaults to ~/Movies/Scrawl/<bundle>.mp4).
        #[arg(long)]
        out: Option<PathBuf>,
        /// `full`, `auto` (the activity region), or `x,y,w,h` as fractions of the capture (all
        /// ≤ 1) or pixels of the recording.
        #[arg(long, default_value = "auto")]
        crop: export::crop::CropArg,
        /// Longest side of the output in pixels; it is never scaled up.
        #[arg(long, default_value_t = export::crop::DEFAULT_LONG_EDGE)]
        size: u32,
        /// Ease in toward clicks, drags, marks and laser points, hold while activity stays
        /// nearby, and ease back out.
        #[arg(long)]
        zoom: bool,
        /// Leave out the red ink, pins and laser.
        #[arg(long)]
        no_ink: bool,
        /// Leave out click ripples and touch trails.
        #[arg(long)]
        no_clicks: bool,
        /// Encode HEVC instead of H.264.
        #[arg(long)]
        hevc: bool,
        /// Output frame rate (default 60 for a 60 fps recording, else 30).
        #[arg(long)]
        fps: Option<u32>,
        /// Render the bundle's Studio edit (`studio.json`, or Studio's defaults): its size,
        /// camera, pointer, frame and trim.
        #[arg(long)]
        studio: bool,
    },
    /// Clean up old captures now, as the app does daily: video and audio past the Keep
    /// Recordings setting go to the Trash, then whole bundles; native iPhone video is shrunk.
    Clean {
        /// Print what would happen without doing it.
        #[arg(long)]
        dry_run: bool,
        /// Captures folder to clean (defaults to Application Support).
        #[arg(long, hide = true)]
        captures: Option<PathBuf>,
        /// Plan as if this many days had passed.
        #[arg(long, hide = true, default_value_t = 0.0)]
        days_ahead: f64,
    },
    /// Keep a bundle forever, out of cleanup (`--off` lets it go again).
    Pin {
        /// Path to `.scrawl` bundle directory or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        #[arg(long)]
        off: bool,
    },
    /// Open the auto-crop playground for a Screen capture: each keyframe with its windows,
    /// activity and crop, and the cropped contact sheet. `--serve` reruns the crop live as
    /// settings change; without it the page shows the presets.
    Autocrop {
        /// Path to `.scrawl` bundle directory or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Open the playground in the default browser.
        #[arg(long)]
        open: bool,
        /// Serve the playground on localhost so the sliders rerun the crop.
        #[arg(long)]
        serve: bool,
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    /// Build a bundle from a simulated Screen capture (`scripts/autocrop-corpus.mjs`).
    #[command(hide = true)]
    Fixture {
        /// The scenario's `scenario.json`.
        scenario: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Auto-crop settings JSON (defaults otherwise).
        #[arg(long)]
        settings: Option<PathBuf>,
    },
    /// Drive a Screen capture of a scenario headless for SECONDS: the sampler's candidate buffer
    /// on a virtual clock, then the finish (keyframes decoded from MOVIE), timed; prints JSON.
    #[command(name = "capture-sim", hide = true)]
    CaptureSim {
        scenario: PathBuf,
        #[arg(long)]
        seconds: u64,
        /// A recording of the scenario's states (`recording.mp4` for the bundle).
        #[arg(long)]
        movie: Option<PathBuf>,
        /// Replay the old sampler: full-size candidates, the newest 300 kept.
        #[arg(long)]
        legacy: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Score auto-crop against simulated captures with ground truth (`truth.json`).
    #[command(name = "autocrop-eval", hide = true)]
    AutocropEval {
        /// Bundles, or directories of bundles.
        bundles: Vec<PathBuf>,
        /// Settings JSON to score (defaults otherwise).
        #[arg(long)]
        settings: Option<PathBuf>,
        /// Search for better settings, starting from these.
        #[arg(long)]
        sweep: bool,
        /// Write per-keyframe scores as JSON here.
        #[arg(long)]
        json: Option<PathBuf>,
        /// Write the corpus (inputs and ground truth, no images) here, for unit tests.
        #[arg(long)]
        export: Option<PathBuf>,
    },
    /// Print the window list the Screen-mode window log would store, and what it costs.
    #[command(hide = true)]
    Windows {
        /// Repeat the snapshot this many times and report the average time.
        #[arg(long, default_value_t = 1)]
        repeat: u32,
    },
    /// Copy a `.scrawl` bundle to the clipboard or send it to an OpenCode V2 session.
    Send {
        /// Path to `.scrawl` bundle directory or `latest`.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Target OpenCode session ID (`ses_...`). If omitted, an iPhone recording goes to the
        /// session it was addressed to, a Mac capture of a dev site to the session it was routed
        /// to, anything else to the most recent active session.
        #[arg(long)]
        session: Option<String>,
        /// Send an iPhone recording to `--session` even though it was addressed to another.
        #[arg(long)]
        reroute: bool,
        /// Copy to the macOS clipboard instead of posting to OpenCode.
        #[arg(long)]
        clipboard: bool,
    },
    /// Print which OpenCode session a capture of a browser tab would be sent to, without
    /// sending: a page registered through `/sdk.js`, else the project serving a localhost port.
    ///
    /// With `--explain <bundle>`, prints the evidence smart routing sees for that capture, the
    /// sessions it weighed and their scores, and its decision (read-only). `--url` stands in for
    /// the tab when the bundle didn't save one.
    Route {
        /// The tab's URL.
        #[arg(long, conflicts_with = "browser")]
        url: Option<String>,
        /// Read the front tab of this browser instead (bundle ID, e.g. `com.brave.Browser`).
        #[arg(long)]
        browser: Option<String>,
        /// A `.scrawl` bundle (or `latest`) to explain.
        #[arg(long, value_name = "BUNDLE")]
        explain: Option<PathBuf>,
    },
    /// Open a `.scrawl` bundle in the native GPUI review window.
    Preview {
        /// Path to `.scrawl` bundle directory or `latest`. Generates a demo bundle if none exists.
        #[arg(default_value = "latest")]
        bundle: PathBuf,
        /// Capture a window screenshot to this path and exit (for deterministic UI verification).
        #[arg(long)]
        capture_screenshot: Option<PathBuf>,
        /// Open the window in front with the keys. Without it, a window opened from an agent's
        /// shell (no terminal) goes just behind the window in front.
        #[arg(long)]
        front: bool,
    },
    /// Print a `<scheme>://scrawl?url=…&token=…` setup link (and QR code) for ScrawlKit on iPhone.
    #[command(alias = "tether-link")]
    Link {
        /// URL scheme of the iOS app (for example `updown`).
        #[arg(long)]
        scheme: String,
        /// Scrawl ingest base URL(s); defaults to this Mac's Tailscale and LAN IPs on `--port`.
        #[arg(long = "url")]
        urls: Vec<String>,
        /// Optional OpenCode session ID (`ses_...`) to route captures from this app to.
        #[arg(long)]
        session: Option<String>,
        /// Ingest port used when discovering default Tailscale / LAN URLs.
        #[arg(long, default_value_t = phone::DEFAULT_INGEST_PORT)]
        port: u16,
    },
    /// Run the headless ScrawlKit ingest server (HTTP + optional USB watcher, no GUI or clipboard).
    Serve {
        /// TCP port to listen on.
        #[arg(long, default_value_t = phone::DEFAULT_INGEST_PORT)]
        port: u16,
        /// Also poll cabled iPhones over USB (`devicectl`) for apps listed in `usbApps`.
        #[arg(long)]
        usb: bool,
        /// Build bundles without posting them to an OpenCode session.
        #[arg(long)]
        no_opencode: bool,
    },
    /// Print the agent skill that teaches coding agents to read captures and use this CLI (`bunx skills add kitlangton/scrawl` installs it).
    Skill,
}

/// `skills/scrawl/SKILL.md`, the same text `bunx skills add kitlangton/scrawl` installs.
const SKILL: &str = include_str!("../skills/scrawl/SKILL.md");

fn film_command(command: FilmCommand) -> Result<()> {
    use studio::director as film_director;
    use studio::film;
    let resolve = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        paths
            .into_iter()
            .map(|p| {
                if p.as_os_str() == "latest" {
                    handoff::load_bundle(&p).map_or(p, |(dir, _)| dir)
                } else {
                    p
                }
            })
            .collect()
    };
    // A before and a now, each that side whatever its name says.
    let add_sides = |dir: &std::path::Path,
                     before: Option<PathBuf>,
                     now: Option<PathBuf>|
     -> Result<Vec<String>> {
        let mut said = Vec::new();
        for (path, role) in [(before, film::Role::Before), (now, film::Role::Now)] {
            if let Some(path) = path {
                said.extend(film::add_as(dir, &resolve(vec![path]), Some(role))?);
            }
        }
        Ok(said)
    };
    let json_line = |value: serde_json::Value| {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    };
    match command {
        FilmCommand::New {
            materials,
            words,
            length,
            frame,
            loops,
            look,
            preset,
            before,
            now,
            labels,
        } => {
            let labels = match labels {
                Some(text) => {
                    let parts: Vec<String> =
                        text.split(',').map(|p| p.trim().to_string()).collect();
                    let [a, b] = <[String; 2]>::try_from(parts).map_err(|_| {
                        anyhow::anyhow!("--labels takes two, split by a comma: \"Before,Now\"")
                    })?;
                    Some([a, b])
                }
                None => None,
            };
            let preset = match preset {
                Some(name) => Some(
                    film_director::find(&name)
                        .with_context(|| {
                            format!("No preset called {name:?}: `scrawl film presets` lists them")
                        })?
                        .name,
                ),
                None => None,
            };
            let frame = match frame.to_lowercase().as_str() {
                "wide" | "16:9" => film::Frame::Wide,
                "tall" | "vertical" | "9:16" => film::Frame::Tall,
                "square" | "1:1" => film::Frame::Square,
                other => anyhow::bail!("No frame called {other:?}: wide, tall or square"),
            };
            let look = match look.as_deref().map(str::to_lowercase).as_deref() {
                None | Some("dusk") => studio::Wallpaper::Dusk,
                Some("ocean") => studio::Wallpaper::Ocean,
                Some("mint") => studio::Wallpaper::Mint,
                Some("graphite") => studio::Wallpaper::Graphite,
                Some("paper") => studio::Wallpaper::Paper,
                Some(other) => {
                    anyhow::bail!("No look called {other:?}: dusk, ocean, mint, graphite or paper")
                }
            };
            let brief = film::Brief {
                words,
                length_s: length,
                frame,
                loops,
                look,
                preset,
                labels,
                ..film::Brief::default()
            };
            let dir = film::create(&film::films_dir(), &brief)?;
            for line in film::add(&dir, &resolve(materials))? {
                eprintln!("{line}");
            }
            for line in add_sides(&dir, before, now)? {
                eprintln!("{line}");
            }
            println!("{}", dir.display());
            Ok(())
        }
        FilmCommand::Add {
            film: dir,
            materials,
            before,
            now,
        } => {
            for line in film::add(&dir, &resolve(materials))? {
                println!("{line}");
            }
            for line in add_sides(&dir, before, now)? {
                println!("{line}");
            }
            Ok(())
        }
        FilmCommand::Score { film: dir } => {
            let (_, _, score) = film::draft(&dir, &mut |line| eprintln!("{line}"))?;
            let path = dir.join(film::SCORE);
            println!(
                "{} · {} · {:.1} s · {} beats · break {}",
                path.display(),
                score.shape_name(),
                score.length_ms as f64 / 1_000.0,
                score.rows.len(),
                score
                    .break_ms
                    .map_or("none".into(), |b| format!("at {:.1} s", b as f64 / 1_000.0))
            );
            Ok(())
        }
        FilmCommand::Make {
            film: dir,
            score,
            json,
        } => {
            let make = |say: &mut dyn FnMut(&str), progress: &mut dyn FnMut(f32)| match &score {
                Some(score) => film::make_from(&dir, score, say, progress),
                None => film::make(&dir, say, progress),
            };
            let made = if json {
                make(
                    &mut |line| json_line(serde_json::json!({ "say": line })),
                    &mut |p| json_line(serde_json::json!({ "progress": p })),
                )
            } else {
                make(&mut |line| eprintln!("{line}"), &mut |_| {})
            };
            match (made, json) {
                (Ok(made), true) => {
                    json_line(serde_json::json!({ "done": made }));
                    Ok(())
                }
                (Ok(made), false) => {
                    println!(
                        "{} · {:.1} s · score: {}",
                        made.film.display(),
                        made.length_ms as f64 / 1_000.0,
                        made.score.display()
                    );
                    for note in made.notes {
                        eprintln!("{note}");
                    }
                    Ok(())
                }
                (Err(error), true) => {
                    json_line(serde_json::json!({ "error": format!("{error:#}") }));
                    std::process::exit(1)
                }
                (Err(error), false) => Err(error),
            }
        }
        FilmCommand::Render { film: dir, json } => {
            let plan: film::FilmPlan = serde_json::from_slice(
                &std::fs::read(dir.join(film::PLAN))
                    .context("No film.json: make the film first")?,
            )?;
            let result = if json {
                film::render(&dir, &plan, &mut |p| {
                    json_line(serde_json::json!({ "progress": p }))
                })
            } else {
                film::render(&dir, &plan, &mut |_| {})
            };
            match (result, json) {
                (Ok(()), true) => {
                    json_line(
                        serde_json::json!({ "done": { "film": dir.join(film::FILM), "lengthMs": plan.length_ms } }),
                    );
                    Ok(())
                }
                (Ok(()), false) => {
                    println!("{}", dir.join(film::FILM).display());
                    Ok(())
                }
                (Err(error), true) => {
                    json_line(serde_json::json!({ "error": format!("{error:#}") }));
                    std::process::exit(1)
                }
                (Err(error), false) => Err(error),
            }
        }
        FilmCommand::List { json } => {
            let films = film::list(&film::films_dir());
            if json {
                println!("{}", serde_json::to_string(&films)?);
            } else {
                for f in films {
                    println!(
                        "{} · {}{}",
                        f.path.display(),
                        f.title,
                        if f.film.is_some() {
                            ""
                        } else {
                            " (not made yet)"
                        }
                    );
                }
            }
            Ok(())
        }
        FilmCommand::Recordings { count, json } => {
            let recent = home::recent(&handoff::default_captures_dir(), count);
            if json {
                println!("{}", serde_json::to_string(&recent)?);
            } else {
                for r in recent {
                    println!(
                        "{} · {} · {:.0} s",
                        r.path,
                        r.title,
                        r.duration_ms as f64 / 1_000.0
                    );
                }
            }
            Ok(())
        }
        FilmCommand::Open { materials } => {
            helper::open_windows_from_shell(false);
            studio::open_studio_app(&resolve(materials))
        }
        FilmCommand::Presets { json } => {
            let presets = film_director::presets();
            if json {
                println!("{}", serde_json::to_string(&presets)?);
            } else if presets.is_empty() {
                println!("No presets: `scrawl film preset add NAME PATH` adds one");
            } else {
                for p in presets {
                    let holds = if p.holds.is_empty() {
                        "missing".to_string()
                    } else {
                        p.holds
                    };
                    println!(
                        "{} · {} · {}{}",
                        p.name,
                        p.path.display(),
                        holds,
                        if p.built_in { " (built in)" } else { "" }
                    );
                }
            }
            Ok(())
        }
        FilmCommand::Preset { command } => match command {
            PresetCommand::Add { name, path } => {
                let preset = film_director::add(&name, &path)?;
                println!(
                    "{} · {} · {}",
                    preset.name,
                    preset.path.display(),
                    preset.holds
                );
                Ok(())
            }
            PresetCommand::Remove { name } => {
                if film_director::remove(&name)? {
                    println!("Removed {name}");
                    Ok(())
                } else {
                    anyhow::bail!("No preset of yours called {name:?}")
                }
            }
        },
    }
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn make_bundle_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Two IDs in the same millisecond (parallel tests, overlapping ingests) must still differ.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let ms = now_epoch_ms();
    let pid = std::process::id();
    match COUNT.fetch_add(1, Ordering::Relaxed) {
        0 => format!("scrawl-{ms}-{pid:x}"),
        n => format!("scrawl-{ms}-{pid:x}-{n}"),
    }
}

/// Matches full-resolution decoded frames back to selected keyframes by timestamp (within 250ms),
/// so a single frame decode failure only leaves that one keyframe at candidate resolution.
fn merge_full_keyframes(
    selected: Vec<(model::Keyframe, RgbaFrame)>,
    full: Vec<RgbaFrame>,
) -> (Vec<(model::Keyframe, RgbaFrame)>, usize) {
    let mut pool: Vec<Option<RgbaFrame>> = full.into_iter().map(Some).collect();
    let mut matched = 0;
    let merged = selected
        .into_iter()
        .map(|(key, fallback)| {
            let best = pool
                .iter()
                .enumerate()
                .filter_map(|(idx, f)| f.as_ref().map(|frame| (idx, frame.t_ms.abs_diff(key.t))))
                .filter(|&(_, diff)| diff <= 250)
                .min_by_key(|&(_, diff)| diff)
                .map(|(idx, _)| idx);
            if let Some(idx) = best
                && let Some(mut full_frame) = pool[idx].take()
            {
                full_frame.t_ms = key.t;
                matched += 1;
                (key, full_frame)
            } else {
                (key, fallback)
            }
        })
        .collect();
    (merged, matched)
}

/// Per-stage timing breakdown logged on every finish (`finish timings: ...`).
#[derive(Clone, Copy, Debug, Default)]
pub struct StageTimings {
    pub started_at: Option<std::time::Instant>,
    pub stop_ms: Option<u64>,
    pub audio_ms: Option<u64>,
    pub candidates_ms: Option<u64>,
    pub transcribe_ms: Option<u64>,
}

/// Pre-rendered keyframe visuals and encoded PNGs computed while transcription is running.
pub struct PreparedVisuals {
    pub keyframes: Vec<model::Keyframe>,
    pub autocrop: Option<model::AutocropInfo>,
    pub contact_sheet_png: Vec<u8>,
    pub frame_pngs: Vec<(String, Vec<u8>)>,
    pub full_sheet_png: Option<Vec<u8>>,
    pub full_frame_pngs: Vec<(String, Vec<u8>)>,
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_visuals(
    selected: Vec<(model::Keyframe, RgbaFrame)>,
    baseline: Option<&RgbaFrame>,
    crop_settings: Option<&autocrop::Settings>,
    target: &TargetInfo,
    duration_ms: u64,
    strokes: &[Stroke],
    marks: &[Mark],
    events: &[InteractionEvent],
    activity: &windows::ActivityLog,
) -> Option<PreparedVisuals> {
    if selected.is_empty() {
        return None;
    }
    let (mut annotated_frames, mut cropped) = autocrop::annotate_and_crop(
        selected,
        baseline,
        crop_settings,
        target,
        duration_ms,
        strokes,
        marks,
        events,
        &activity.windows,
        &activity.cursor,
    );
    let keyframes: Vec<model::Keyframe> =
        annotated_frames.iter().map(|(kf, _)| kf.clone()).collect();
    let (full_sheet, contact_sheet) = std::thread::scope(|scope| {
        let full_handle = cropped.as_ref().map(|(_, full)| {
            scope.spawn(|| render::render_contact_sheet_for_duration(duration_ms, full))
        });
        let sheet = render::render_contact_sheet_for_duration(duration_ms, &annotated_frames);
        (full_handle.map(|h| h.join().ok()).flatten(), sheet)
    });
    render::stamp_keyframe_badges(&mut annotated_frames);
    if let Some((_, full)) = &mut cropped {
        render::stamp_keyframe_badges(full);
    }
    let contact_sheet_png = render::encode_png(&contact_sheet).ok()?;
    let frame_pngs: Vec<(String, Vec<u8>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = annotated_frames
            .iter()
            .map(|(kf, frame)| {
                scope.spawn(move || render::encode_png(frame).ok().map(|b| (kf.file.clone(), b)))
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().ok().flatten())
            .collect::<Option<Vec<_>>>()
    })?;
    let (autocrop, full_sheet_png, full_frame_pngs) = match (cropped, full_sheet) {
        (Some((info, full)), Some(sheet)) => {
            let sheet_png = render::encode_png(&sheet).ok()?;
            let full_pngs: Vec<(String, Vec<u8>)> = std::thread::scope(|scope| {
                let workers: Vec<_> = full
                    .iter()
                    .map(|(kf, frame)| {
                        scope.spawn(move || {
                            let name = std::path::Path::new(&kf.file)
                                .file_name()
                                .and_then(|n| n.to_str())?
                                .to_owned();
                            render::encode_png(frame).ok().map(|b| (name, b))
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|w| w.join().ok().flatten())
                    .collect::<Option<Vec<_>>>()
            })?;
            (Some(info), Some(sheet_png), full_pngs)
        }
        _ => (None, None, Vec::new()),
    };
    Some(PreparedVisuals {
        keyframes,
        autocrop,
        contact_sheet_png,
        frame_pngs,
        full_sheet_png,
        full_frame_pngs,
    })
}

/// What a source other than this Mac's screen adds to a bundle.
#[derive(Default)]
pub struct SourceExtras {
    pub source: Option<String>,
    pub device: Option<DeviceInfo>,
    /// What the recorded app said about itself: values at the start, their changes, and screens.
    pub context: std::collections::BTreeMap<String, String>,
    pub context_changes: Vec<model::ContextChange>,
    pub screens: Vec<model::ScreenSpan>,
    /// Screen mode's window and cursor log.
    pub activity: windows::ActivityLog,
    /// Time-only markers (ms); each becomes a `Flag` mark with keyframe priority.
    pub flags: Vec<u64>,
    /// When the video starts on the bundle's clock (ms).
    pub video_offset_ms: u64,
    /// Screen-capture auto-crop: `None` follows the config, `Some(None)` is off.
    pub autocrop: Option<Option<autocrop::Settings>>,
    /// Decodes the chosen keyframes again at full quality, for sources that select on small
    /// candidate frames (phone movies).
    pub full_frames: Option<FullFrames>,
    pub prepared: Option<PreparedVisuals>,
    pub timings: StageTimings,
}

/// Decodes frames at these times at full quality.
pub type FullFrames = Box<dyn Fn(&[u64]) -> Result<Vec<RgbaFrame>>>;

/// Keyframes at native size from a Mac screen recording, whose clock starts `offset_ms` into the
/// capture. Each frame comes back stamped with the capture time it was asked for.
pub fn movie_keyframes(movie: PathBuf, offset_ms: u64) -> FullFrames {
    movie_keyframes_with_cache(movie, offset_ms, Vec::new())
}

fn movie_keyframes_with_cache(
    movie: PathBuf,
    offset_ms: u64,
    predecoded: Vec<RgbaFrame>,
) -> FullFrames {
    let cache = std::sync::Mutex::new(predecoded);
    Box::new(move |times: &[u64]| {
        let mut pool = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::with_capacity(times.len());
        let mut missing = Vec::new();
        for &t in times {
            if let Some(idx) = pool.iter().position(|f| f.t_ms == t) {
                out.push(pool.swap_remove(idx));
            } else {
                missing.push(t);
            }
        }
        drop(pool);
        if !missing.is_empty() {
            out.extend(movie_frames_at(&movie, &missing, offset_ms, 0)?);
        }
        Ok(out)
    })
}

/// Frames of a movie whose clock starts `offset_ms` into the bundle's, at bundle times.
pub fn movie_frames_at(
    movie: &Path,
    times: &[u64],
    offset_ms: u64,
    max_edge: u32,
) -> Result<Vec<RgbaFrame>> {
    movie_frames_at_with(helper::frames, movie, times, offset_ms, max_edge)
}

fn movie_frames_at_with(
    decode: fn(&Path, helper::FrameTimes, u32) -> Result<Vec<RgbaFrame>>,
    movie: &Path,
    times: &[u64],
    offset_ms: u64,
    max_edge: u32,
) -> Result<Vec<RgbaFrame>> {
    let at: Vec<u64> = times.iter().map(|t| t.saturating_sub(offset_ms)).collect();
    let mut frames = decode(movie, helper::FrameTimes::At(&at), max_edge)?;
    // The helper stamps each frame with the time it was asked for, clamped to the movie (the
    // last keyframe can fall just past its end); map it back to the bundle time.
    for frame in &mut frames {
        if let Some(i) = (0..at.len()).min_by_key(|&i| at[i].abs_diff(frame.t_ms)) {
            frame.t_ms = times[i];
        }
    }
    Ok(frames)
}

/// Core pipeline that turns raw frames, strokes, events, and audio/transcript into a complete `.scrawl` bundle on disk.
#[allow(clippy::too_many_arguments)]
///
/// The recording's candidate frames are small; the keyframes are decoded again from its video at
/// full size, falling back to the candidates if that fails.
pub fn finalize_capture_bundle(
    bundle_dir: &Path,
    target: TargetInfo,
    recording: capture::ScreenRecording,
    strokes: Vec<Stroke>,
    events: Vec<InteractionEvent>,
    recorded_audio: Option<RecordedAudio>,
    note: Option<String>,
    activity: windows::ActivityLog,
) -> Result<(PathBuf, ScrawlBundle, String)> {
    let started_at = activity
        .stop_started
        .unwrap_or_else(std::time::Instant::now);
    let stop_ms = activity.stop_ms;
    let capture::ScreenRecording {
        frames,
        video: video_path,
        duration_ms,
        video_offset_ms,
    } = recording;
    if let Some(ref audio) = recorded_audio {
        let wav_path = bundle_dir.join("audio.wav");
        let _ = std::fs::create_dir_all(bundle_dir);
        let _ = std::fs::write(&wav_path, &audio.wav_bytes);
        if audio.tracks.len() > 1
            && let Err(error) = crate::audio::decode_wav_16k(&audio.wav_bytes)
                .and_then(|mixed| tracks::write(bundle_dir, &mixed, &audio.tracks))
        {
            capture::scrawl_log(format!(
                "audio: could not keep each microphone's track: {error:#}"
            ));
        }
    }
    let wav_path = bundle_dir.join("audio.wav");
    let has_wav = wav_path.exists();
    recover::write(
        bundle_dir,
        &recover::Unfinished {
            target: target.clone(),
            duration_ms,
            video: video_path
                .as_ref()
                .and_then(|v| v.file_name())
                .map(|name| name.to_string_lossy().into_owned()),
            video_offset_ms,
            strokes: strokes.clone(),
            events: events.clone(),
            note: note.clone(),
            windows: activity.windows.clone(),
            cursor: activity.cursor.clone(),
        },
    );
    let crop_settings = (target.mode == CaptureMode::Display)
        .then(autocrop::Settings::configured)
        .flatten();
    let ((transcript, transcribe_ms), (predecoded, prepared)) = std::thread::scope(|scope| {
        let transcribe_handle = scope.spawn(|| {
            let t0 = std::time::Instant::now();
            let tr = transcribe::transcribe(
                has_wav.then_some(wav_path.as_path()),
                recorded_audio.as_ref(),
            );
            (tr, t0.elapsed().as_millis() as u64)
        });
        let pre = if let Some(ref movie) = video_path
            && !frames.is_empty()
        {
            let mut preview_marks = marks_of(&strokes);
            let budget = keyframe_budget(duration_ms);
            let preview = select_keyframes(
                &frames,
                &strokes,
                &mut preview_marks,
                &events,
                &TranscriptData::default(),
                budget,
            );
            // Marks alone filled the budget, so speech can't change the selection.
            let marks_fill = preview.len() == budget
                && preview
                    .iter()
                    .all(|(k, _)| k.reason == model::KeyframeReason::Mark);
            let times: Vec<u64> = preview.iter().map(|(k, _)| k.t).collect();
            let decoded = movie_frames_at(movie, &times, video_offset_ms, 0).unwrap_or_default();
            if duration_ms >= 20_000 {
                let cache = if marks_fill {
                    Vec::new()
                } else {
                    decoded.clone()
                };
                let (merged, _) = merge_full_keyframes(preview, decoded);
                let vis = prepare_visuals(
                    merged,
                    frames.first(),
                    crop_settings.as_ref(),
                    &target,
                    duration_ms,
                    &strokes,
                    &preview_marks,
                    &events,
                    &activity,
                );
                (cache, vis)
            } else {
                (decoded, None)
            }
        } else {
            (Vec::new(), None)
        };
        (transcribe_handle.join().unwrap(), pre)
    });

    let mut transcript = transcript;
    let sound = recorded_audio
        .as_ref()
        .map_or(audio::Sound::Nothing, |audio| audio.sound);
    if sound == audio::Sound::Nothing
        && transcript.text.trim().is_empty()
        && transcript.missing.is_none()
    {
        transcript.missing = Some(model::MissingTranscript {
            reason: "The microphone recorded nothing: it's muted, the wrong input, or missing."
                .into(),
            retry: false,
        });
    }
    let built = build_bundle_from_parts(
        bundle_dir,
        target,
        duration_ms,
        frames,
        strokes,
        events,
        transcript,
        video_path.clone(),
        note,
        SourceExtras {
            activity,
            video_offset_ms,
            autocrop: Some(crop_settings),
            full_frames: video_path
                .map(|movie| movie_keyframes_with_cache(movie, video_offset_ms, predecoded)),
            prepared,
            timings: StageTimings {
                started_at: Some(started_at),
                stop_ms,
                transcribe_ms: Some(transcribe_ms),
                ..StageTimings::default()
            },
            ..SourceExtras::default()
        },
    );
    if built.is_ok() {
        recover::finished(bundle_dir);
    }
    built
}

/// Builds a Screen capture's bundle in `out`, which holds its video and `audio.wav`, from them
/// and what the recording logged: `scrawl reprocess` and `scrawl recover`.
pub fn rebuild_screen_bundle(out: &Path, old: recover::Unfinished) -> Result<String> {
    rebuild_screen_bundle_with(out, old, None, &recover::Media::SYSTEM)
}

/// `autocrop` as in `SourceExtras`: `None` follows the config, `Some(None)` keeps the whole frame.
pub fn rebuild_screen_bundle_with(
    out: &Path,
    old: recover::Unfinished,
    autocrop: Option<Option<autocrop::Settings>>,
    media: &recover::Media,
) -> Result<String> {
    let started_at = std::time::Instant::now();
    let video = old
        .video
        .as_ref()
        .map(|name| out.join(name))
        .filter(|p| p.is_file())
        .context("The bundle has no video")?;
    let wav = out.join("audio.wav");
    let recorded = if wav.is_file() {
        Some(audio::recorded_audio_from_wav(std::fs::read(&wav)?)?)
    } else {
        None
    };
    let offset = old.video_offset_ms;
    let ((transcript, transcribe_ms), joined) = std::thread::scope(|scope| {
        let frames = scope.spawn(|| {
            let t0 = std::time::Instant::now();
            let res = (media.frames)(&video, helper::FrameTimes::Every(220), 640);
            (res, t0.elapsed().as_millis() as u64)
        });
        let t0 = std::time::Instant::now();
        let tr = (media.transcribe)(recorded.as_ref().map(|_| wav.as_path()), recorded.as_ref());
        ((tr, t0.elapsed().as_millis() as u64), frames.join())
    });
    let (frames, candidates_ms) = joined.map_err(|_| anyhow::anyhow!("Frame decoding panicked"))?;
    let mut frames = frames?;
    for frame in &mut frames {
        frame.t_ms += offset;
    }
    let (decode, movie) = (media.frames, video.clone());
    let full_frames: Option<FullFrames> = Some(Box::new(move |times: &[u64]| {
        movie_frames_at_with(decode, &movie, times, offset, 0)
    }));
    Ok(build_bundle_from_parts(
        out,
        old.target,
        old.duration_ms,
        frames,
        old.strokes,
        old.events,
        transcript,
        Some(video),
        old.note,
        SourceExtras {
            activity: windows::ActivityLog {
                windows: old.windows,
                cursor: old.cursor,
                ..Default::default()
            },
            full_frames,
            video_offset_ms: offset,
            autocrop,
            timings: StageTimings {
                started_at: Some(started_at),
                candidates_ms: Some(candidates_ms),
                transcribe_ms: Some(transcribe_ms),
                ..Default::default()
            },
            ..SourceExtras::default()
        },
    )?
    .2)
}

/// A bundle without its transcript yet (the speech model was still downloading) gets it later.
fn mark_transcript_pending(bundle_dir: &Path, bundle: &ScrawlBundle) {
    if bundle.transcript.missing.as_ref().is_some_and(|m| m.retry) {
        speech_model::mark_pending(bundle_dir);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_bundle_from_parts(
    bundle_dir: &Path,
    target: TargetInfo,
    duration_ms: u64,
    frames: Vec<RgbaFrame>,
    strokes: Vec<Stroke>,
    events: Vec<InteractionEvent>,
    transcript: TranscriptData,
    video_path: Option<PathBuf>,
    note: Option<String>,
    extras: SourceExtras,
) -> Result<(PathBuf, ScrawlBundle, String)> {
    let total_started = extras
        .timings
        .started_at
        .unwrap_or_else(std::time::Instant::now);
    let mut marks = marks_of(&strokes);
    for (i, &t) in extras.flags.iter().enumerate() {
        marks.push(Mark {
            id: format!("f{}", i + 1),
            strokes: Vec::new(),
            t0: t,
            t1: t,
            box_norm: [0.0, 0.0, 1.0, 1.0],
            shape: Shape::Flag,
            from: None,
            to: None,
            pin: None,
            on: None,
            description: "flagged this moment".into(),
            frame: None,
        });
    }
    let bench = std::env::var_os("SCRAWL_BENCH").is_some();
    let started = std::time::Instant::now();
    let selected = select_keyframes(
        &frames,
        &strokes,
        &mut marks,
        &events,
        &transcript,
        keyframe_budget(duration_ms),
    );
    let select_only_at = std::time::Instant::now();
    // A Studio recording left the pointer out of the video; keyframes get it drawn back in, so
    // they are never the prepared ones.
    let pointer = studio::cursor::Track::load(bundle_dir);
    let matches_prepared = pointer.is_none()
        && extras.prepared.as_ref().is_some_and(|prep| {
            prep.keyframes.len() == selected.len()
                && prep.keyframes.iter().zip(&selected).all(|(a, (b, _))| {
                    a.index == b.index
                        && a.t == b.t
                        && a.mark_id == b.mark_id
                        && a.cursor == b.cursor
                        && a.file == b.file
                })
        });
    enum BundleOutput {
        Prepared(PreparedVisuals),
        Rendered {
            annotated: Vec<(model::Keyframe, RgbaFrame)>,
            cropped: Option<(model::AutocropInfo, Vec<(model::Keyframe, RgbaFrame)>)>,
            full_sheet: Option<RgbaFrame>,
            contact_sheet: RgbaFrame,
        },
    }

    let mut extras = extras;
    let (keyframes, autocrop, selected_at, annotated_at, rendered_at, output) = if matches_prepared
    {
        drop(frames);
        let mut prep = extras.prepared.take().unwrap();
        let keyframes: Vec<model::Keyframe> = selected.into_iter().map(|(kf, _)| kf).collect();
        let selected_at = std::time::Instant::now();
        let autocrop = prep.autocrop.take();
        (
            keyframes,
            autocrop,
            selected_at,
            selected_at,
            selected_at,
            BundleOutput::Prepared(prep),
        )
    } else {
        // Only the first candidate is needed from here on (auto-crop's baseline); free the rest
        // before the full-size keyframes arrive.
        let baseline = {
            let mut frames = frames;
            frames.truncate(1);
            frames.pop()
        };
        let selected = match &extras.full_frames {
            Some(decode) if !selected.is_empty() => {
                let times: Vec<u64> = selected.iter().map(|(k, _)| k.t).collect();
                match decode(&times) {
                    Ok(full) => {
                        let total = selected.len();
                        let (merged, matched) = merge_full_keyframes(selected, full);
                        if matched < total {
                            capture::scrawl_log(format!(
                                "Full-quality keyframes: decoded {matched} of {total}"
                            ));
                        }
                        merged
                    }
                    Err(error) => {
                        capture::scrawl_log(format!("Full-quality keyframes failed: {error:#}"));
                        selected
                    }
                }
            }
            _ => selected,
        };
        let mut selected = selected;
        if let Some(track) = &pointer {
            let pictures: Vec<_> = track
                .shapes
                .iter()
                .map(|s| studio::cursor::load_picture(&bundle_dir.join(&s.file)))
                .collect();
            for (_, frame) in &mut selected {
                studio::cursor::draw_into(frame, track, &pictures);
            }
        }
        let selected_at = std::time::Instant::now();

        let crop_settings = match extras.autocrop {
            Some(settings) => settings,
            None if target.mode == CaptureMode::Display => autocrop::Settings::configured(),
            None => None,
        };
        let (mut annotated_frames, mut cropped) = autocrop::annotate_and_crop(
            selected,
            baseline.as_ref(),
            crop_settings.as_ref(),
            &target,
            duration_ms,
            &strokes,
            &marks,
            &events,
            &extras.activity.windows,
            &extras.activity.cursor,
        );
        let keyframes: Vec<model::Keyframe> =
            annotated_frames.iter().map(|(kf, _)| kf.clone()).collect();
        let annotated_at = std::time::Instant::now();

        let (full_sheet, contact_sheet) = std::thread::scope(|scope| {
            let full_handle = cropped.as_ref().map(|(_, full)| {
                scope.spawn(|| render::render_contact_sheet_for_duration(duration_ms, full))
            });
            let sheet = render::render_contact_sheet_for_duration(duration_ms, &annotated_frames);
            (full_handle.map(|h| h.join().unwrap()), sheet)
        });
        render::stamp_keyframe_badges(&mut annotated_frames);
        if let Some((_, full)) = &mut cropped {
            render::stamp_keyframe_badges(full);
        }
        let rendered_at = std::time::Instant::now();
        let autocrop = cropped.as_ref().map(|(info, _)| info.clone());
        (
            keyframes,
            autocrop,
            selected_at,
            annotated_at,
            rendered_at,
            BundleOutput::Rendered {
                annotated: annotated_frames,
                cropped,
                full_sheet,
                contact_sheet,
            },
        )
    };

    let id = bundle_dir
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("scrawl-bundle")
        .to_string();
    let video_rel = video_path.and_then(|p| {
        p.exists()
            .then(|| p.file_name()?.to_str().map(str::to_owned))
            .flatten()
    });
    let audio_rel = bundle_dir
        .join("audio.wav")
        .exists()
        .then(|| "audio.wav".to_string());

    let bundle = ScrawlBundle {
        version: 1,
        id,
        created_at_ms: now_epoch_ms(),
        duration_ms,
        target,
        transcript,
        note,
        strokes,
        marks,
        events,
        keyframes,
        contact_sheet: "contact-sheet.png".into(),
        video: video_rel,
        video_offset_ms: extras.video_offset_ms,
        audio: audio_rel,
        source: extras.source,
        device: extras.device,
        context: extras.context,
        context_changes: extras.context_changes,
        screens: extras.screens,
        windows: extras.activity.windows,
        cursor: extras.activity.cursor,
        autocrop,
        destination: None,
        automated: false,
    };
    let summary = summary_markdown(&bundle, bundle_dir);

    match output {
        BundleOutput::Prepared(prep) => {
            std::fs::create_dir_all(bundle_dir.join("frames"))
                .with_context(|| format!("could not create {}", bundle_dir.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(bundle_dir, std::fs::Permissions::from_mode(0o700));
            }
            std::fs::write(
                bundle_dir.join(&bundle.contact_sheet),
                &prep.contact_sheet_png,
            )?;
            for (rel, bytes) in &prep.frame_pngs {
                std::fs::write(bundle_dir.join(rel), bytes)?;
            }
            if let (Some(info), Some(full_sheet_png)) = (&bundle.autocrop, &prep.full_sheet_png) {
                let full_dir = bundle_dir.join(&info.full_frames);
                std::fs::create_dir_all(&full_dir)?;
                std::fs::write(bundle_dir.join(&info.full_contact_sheet), full_sheet_png)?;
                for (name, bytes) in &prep.full_frame_pngs {
                    std::fs::write(full_dir.join(name), bytes)?;
                }
            }
            let manifest_bytes = serde_json::to_vec_pretty(&bundle)?;
            std::fs::write(bundle_dir.join("scrawl.json"), manifest_bytes)?;
            std::fs::write(bundle_dir.join("summary.md"), summary.as_bytes())?;
        }
        BundleOutput::Rendered {
            annotated,
            cropped,
            full_sheet,
            contact_sheet,
        } => {
            std::thread::scope(|scope| -> Result<()> {
                let full_write = match (&cropped, &full_sheet) {
                    (Some((info, full)), Some(sheet)) => Some(
                        scope.spawn(|| autocrop::write_full_frames(bundle_dir, info, full, sheet)),
                    ),
                    _ => None,
                };
                write_bundle_artifacts(bundle_dir, &bundle, &annotated, &contact_sheet, &summary)?;
                if let Some(handle) = full_write {
                    handle
                        .join()
                        .map_err(|_| anyhow::anyhow!("Full-frame writer panicked"))??;
                }
                Ok(())
            })?;
        }
    }
    // Built: the narration kept on disk while recording (`audio::SPOOL`) has done its job.
    let _ = std::fs::remove_dir_all(bundle_dir.join(crate::audio::SPOOL));
    // Names on screen (the app, the window title) wait in Settings › Vocabulary for approval:
    // only for the user's own captures, never a reprocess, demo or lab bundle elsewhere.
    if bundle_dir.starts_with(handoff::default_captures_dir()) {
        let _ = vocabulary::Vocabulary::update(&vocabulary::path(), |words| {
            (vocabulary::suggest_from_screen(&bundle, words), ())
        });
    }

    let finished = std::time::Instant::now();
    let select_ms = (select_only_at - started).as_millis() as u64;
    let decode_ms = (selected_at - select_only_at).as_millis() as u64;
    let autocrop_ms = (annotated_at - selected_at).as_millis() as u64;
    let sheet_ms = (rendered_at - annotated_at).as_millis() as u64;
    let write_ms = (finished - rendered_at).as_millis() as u64;
    let total_ms = (finished - total_started).as_millis() as u64;
    let mut parts = Vec::with_capacity(10);
    if let Some(ms) = extras.timings.stop_ms {
        parts.push(format!("stop {ms}ms"));
    }
    if let Some(ms) = extras.timings.audio_ms {
        parts.push(format!("audio {ms}ms"));
    }
    if let Some(ms) = extras.timings.candidates_ms {
        parts.push(format!("candidates {ms}ms"));
    }
    if let Some(ms) = extras.timings.transcribe_ms {
        parts.push(format!("transcribe {ms}ms"));
    }
    parts.extend([
        format!("select {select_ms}ms"),
        format!("decode {decode_ms}ms"),
        format!("autocrop {autocrop_ms}ms"),
        format!("sheet {sheet_ms}ms"),
        format!("write {write_ms}ms"),
        format!("total {total_ms}ms"),
    ]);
    capture::scrawl_log(format!("finish timings: {}", parts.join(" · ")));
    if bench && !matches_prepared {
        for (name, elapsed) in [
            ("selection_ms", selected_at - started),
            ("annotation_ms", annotated_at - selected_at),
            ("contact_sheet_ms", rendered_at - annotated_at),
            ("artifacts_ms", finished - rendered_at),
            ("pipeline_ms", finished - started),
        ] {
            eprintln!("BENCH {name}={:.3}", elapsed.as_secs_f64() * 1000.0);
        }
    }

    mark_transcript_pending(bundle_dir, &bundle);
    Ok((bundle_dir.to_path_buf(), bundle, summary))
}

/// Generates a rich, deterministic multi-frame demo bundle showcasing clicks, circles, arrows, pins, and aligned speech.
pub fn generate_demo_bundle(out: Option<PathBuf>) -> Result<(PathBuf, ScrawlBundle, String)> {
    generate_demo_bundle_with(out, false)
}

/// `generate_demo_bundle`, with the circle and the hand-drawn arrow drawn by the shape tools
/// (a box and an arrow) when `shapes`.
pub fn generate_demo_bundle_with(
    out: Option<PathBuf>,
    shapes: bool,
) -> Result<(PathBuf, ScrawlBundle, String)> {
    let bundle_dir = out.unwrap_or_else(|| {
        handoff::default_captures_dir().join(format!("{}.scrawl", make_bundle_id()))
    });
    let (fw, fh) = (1280_u32, 800_u32);
    let target = TargetInfo {
        mode: CaptureMode::Window,
        app: Some("OpenCode".into()),
        bundle_id: Some("ai.opencode.desktop".into()),
        window_title: Some("session/tool-running — OpenCode".into()),
        window_id: Some(4210),
        display_id: 1,
        frame: TargetFrame {
            x: 100.0,
            y: 60.0,
            width: f64::from(fw),
            height: f64::from(fh),
            scale: 2.0,
        },
    };

    let frames = vec![
        render_synthetic_demo_frame(fw, fh, 400, 0),
        render_synthetic_demo_frame(fw, fh, 1_500, 1),
        render_synthetic_demo_frame(fw, fh, 3_600, 1),
        render_synthetic_demo_frame(fw, fh, 6_400, 2),
        render_synthetic_demo_frame(fw, fh, 9_200, 2),
    ];

    // 1. Circle around the shifted header band (cx=0.52, cy=0.14, r_x=0.14, r_y=0.06)
    let mut circle_pts = Vec::new();
    for i in 0..=36 {
        let angle = (i as f32 / 36.0) * std::f32::consts::TAU;
        let x = ((0.52 + 0.13 * angle.cos()) * SCALE as f32).round() as i32;
        let y = ((0.15 + 0.055 * angle.sin()) * SCALE as f32).round() as i32;
        circle_pts.extend_from_slice(&[x, y, i * 18]);
    }
    let circle_stroke = Stroke {
        t0: 2_900,
        t1: 2_900 + 36 * 18,
        fw,
        fh,
        on: Some("Band header".into()),
        pin: None,
        laser: false,
        tool: None,
        pts: circle_pts,
    };

    // 2. Arrow pointing from sidebar item to the tool card (shaft + arrowhead)
    let mut shaft_pts = Vec::new();
    for i in 0..=12 {
        let t = i as f32 / 12.0;
        let x = ((0.22 + (0.44 - 0.22) * t) * SCALE as f32).round() as i32;
        let y = ((0.48 + (0.36 - 0.48) * t) * SCALE as f32).round() as i32;
        shaft_pts.extend_from_slice(&[x, y, i * 16]);
    }
    let arrow_shaft = Stroke {
        t0: 5_800,
        t1: 5_800 + 12 * 16,
        fw,
        fh,
        on: Some("Used 12 tools".into()),
        pin: None,
        laser: false,
        tool: None,
        pts: shaft_pts,
    };
    let arrow_head = Stroke {
        t0: 6_100,
        t1: 6_160,
        fw,
        fh,
        on: Some("Used 12 tools".into()),
        pin: None,
        laser: false,
        tool: None,
        pts: vec![
            (0.41 * SCALE as f32) as i32,
            (0.35 * SCALE as f32) as i32,
            0,
            (0.44 * SCALE as f32) as i32,
            (0.36 * SCALE as f32) as i32,
            30,
            (0.42 * SCALE as f32) as i32,
            (0.40 * SCALE as f32) as i32,
            60,
        ],
    };

    // 3. Numbered pin on the composer send button
    let pin_stroke = Stroke {
        t0: 8_900,
        t1: 8_900,
        fw,
        fh,
        on: Some("Send button".into()),
        pin: Some(1),
        laser: false,
        tool: None,
        pts: vec![
            (0.88 * SCALE as f32) as i32,
            (0.88 * SCALE as f32) as i32,
            0,
        ],
    };

    let shape = |tool: Tool, from: [f32; 2], to: [f32; 2], t0: u64, on: &str| {
        let px = |p: [f32; 2]| [p[0] * fw as f32, p[1] * fh as f32];
        let outline = crate::shapes::outline(tool, px(from), px(to));
        let mut pts = Vec::with_capacity(outline.len() * 3);
        for (i, p) in outline.iter().enumerate() {
            pts.extend_from_slice(&[
                (p[0] / fw as f32 * SCALE as f32).round() as i32,
                (p[1] / fh as f32 * SCALE as f32).round() as i32,
                i as i32 * 4,
            ]);
        }
        Stroke {
            t0,
            t1: t0 + outline.len() as u64 * 4,
            fw,
            fh,
            on: Some(on.into()),
            pin: None,
            laser: false,
            tool: Some(tool),
            pts,
        }
    };
    let strokes = if shapes {
        vec![
            shape(
                Tool::Rect,
                [0.235, 0.135],
                [0.565, 0.205],
                2_900,
                "Band header",
            ),
            shape(
                Tool::Arrow,
                [0.22, 0.48],
                [0.44, 0.36],
                5_800,
                "Used 12 tools",
            ),
            pin_stroke,
        ]
    } else {
        vec![circle_stroke, arrow_shaft, arrow_head, pin_stroke]
    };
    let events = vec![
        InteractionEvent::Click {
            t: 1_250,
            x: 0.46,
            y: 0.36,
            button: Some("left".into()),
            label: Some("Used 12 tools".into()),
            role: Some("button".into()),
        },
        InteractionEvent::Scroll {
            t: 4_800,
            x: 0.55,
            y: 0.55,
            dx: 0.0,
            dy: -240.0,
            label: Some("Transcript".into()),
        },
    ];

    let transcript = TranscriptData {
        source: "speech-analyzer".into(),
        model: Some("SpeechTranscriber en_US".into()),
        text: "When I click Used 12 tools this band header jumps down by four pixels, and the row spacing under the card feels too tight.".into(),
        segments: vec![
            TranscriptSegment {
                t0: 600,
                t1: 4_100,
                text: "When I click Used 12 tools this band header jumps down by four pixels,".into(),
            },
            TranscriptSegment {
                t0: 5_400,
                t1: 9_400,
                text: "and the row spacing under the card feels too tight.".into(),
            },
        ],
        words: vec![
            WordTiming { t0: 600, t1: 850, text: "When".into() },
            WordTiming { t0: 850, t1: 980, text: "I".into() },
            WordTiming { t0: 980, t1: 1_320, text: "click".into() },
            WordTiming { t0: 1_320, t1: 1_650, text: "Used".into() },
            WordTiming { t0: 1_650, t1: 1_900, text: "12".into() },
            WordTiming { t0: 1_900, t1: 2_300, text: "tools".into() },
            WordTiming { t0: 2_450, t1: 2_700, text: "this".into() },
            WordTiming { t0: 2_700, t1: 3_050, text: "band".into() },
            WordTiming { t0: 3_050, t1: 3_400, text: "header".into() },
            WordTiming { t0: 3_400, t1: 3_700, text: "jumps".into() },
            WordTiming { t0: 3_700, t1: 3_900, text: "down".into() },
            WordTiming { t0: 3_900, t1: 4_100, text: "by four pixels,".into() },
            WordTiming { t0: 5_400, t1: 5_800, text: "and the".into() },
            WordTiming { t0: 5_800, t1: 6_300, text: "row spacing".into() },
            WordTiming { t0: 6_300, t1: 7_200, text: "under the card".into() },
            WordTiming { t0: 7_800, t1: 9_400, text: "feels too tight.".into() },
        ],
        estimated: false,
        missing: None,
    };

    build_bundle_from_parts(
        &bundle_dir,
        target,
        9_800,
        frames,
        strokes,
        events,
        transcript,
        None,
        Some("Header inset shifts on expand".into()),
        SourceExtras::default(),
    )
}

/// Exit status for "busy right now, try again": the iPhone is another recording's, or Scrawl is
/// already running.
const EX_TEMPFAIL: i32 = recorder::BUSY;

/// ScreenCaptureKit belongs to one process per build (`recorder`): anything else that used it
/// from here while that process runs would end its videos, so it is refused.
fn refuse_beside_the_recorder(what: &str) {
    if !recorder::mine() {
        eprintln!(
            "{what} uses ScreenCaptureKit, which another Scrawl process has (the app, or a `scrawl recorder`): a second one would end its videos. Try again when that one is gone."
        );
        std::process::exit(EX_TEMPFAIL);
    }
}

/// `scrawl record` says what it is about to record (`live`). `--mic` is dropped when another
/// recording has the microphone: only one has sound, and the person's own comes first. Returns
/// its place among the live recordings and whether it records the microphone.
fn record_claim(bundle_dir: &Path, mic: bool) -> (Option<live::Live>, bool) {
    stop_signal::install();
    let mut live = live::begin(live::Claim {
        bundle: Some(bundle_dir.to_owned()),
        voice: mic,
        ..live::Claim::default()
    });
    let taken = live
        .as_ref()
        .filter(|_| mic)
        .and_then(|live| live.behind(|claim| claim.voice));
    if let Some(holder) = &taken {
        eprintln!(
            "Recording without sound: {} has the microphone.",
            holder.who()
        );
        if let Some(live) = live.as_mut() {
            live.set(|claim| claim.voice = false);
        }
    }
    (live, mic && taken.is_none())
}

fn announce_recording(what: &str, bundle_dir: &Path, seconds: u64, mic: bool) {
    eprintln!(
        "Recording {what} {} into {} (pid {}): {} s, or until Ctrl-C.",
        if mic {
            "with the microphone"
        } else {
            "without sound"
        },
        bundle_dir.display(),
        std::process::id(),
        seconds.max(1)
    );
}

/// A capture `scrawl record` made without a microphone is an automation's take: the app's own
/// "latest" passes over it (`handoff::resolve_bundle_dir`).
fn mark_automated(dir: &Path, bundle: &mut ScrawlBundle) -> Result<String> {
    bundle.automated = true;
    // No microphone was opened, so no transcript is missing: the summary says it has no sound.
    bundle.transcript.missing = None;
    let summary = summary_markdown(bundle, dir);
    std::fs::write(dir.join("scrawl.json"), serde_json::to_vec_pretty(bundle)?)?;
    std::fs::write(dir.join("summary.md"), summary.as_bytes())?;
    Ok(summary)
}

/// Records the screen or a window in this process, for `scrawl record`: its own, or one that
/// asked this process as the recorder (`recorder`, the app or `scrawl recorder`). It ends when
/// its time is up, when `stop` says so, or when the person's recording wants the microphone it
/// has. `started` hears what is recorded as it begins.
pub fn record_screen(
    request: &recorder::Request,
    stop: &dyn Fn() -> Option<recorder::Stop>,
    started: &dyn Fn(recorder::Started),
) -> std::result::Result<recorder::Recorded, recorder::Failure> {
    let target = discover_target(request.window.as_deref());
    // A name no window answers to would record the whole screen in its place.
    if let Some(name) = &request.window
        && target.mode != CaptureMode::Window
    {
        return Err(recorder::Failure {
            message: format!("No window on screen matches “{name}” (`scrawl windows` lists them)."),
            code: 1,
        });
    }
    Ok(record_target(request, target, stop, started)?)
}

fn record_target(
    request: &recorder::Request,
    target: TargetInfo,
    stop: &dyn Fn() -> Option<recorder::Stop>,
    started: &dyn Fn(recorder::Started),
) -> Result<recorder::Recorded> {
    let bundle_dir = &request.out;
    std::fs::create_dir_all(bundle_dir)
        .with_context(|| format!("Could not create {}", bundle_dir.display()))?;
    // One recording has the microphone. The app records none for others (its own recording is
    // the one with sound), and a recorder gives it to whoever asked first.
    let mut silent_because = (request.mic && live::is_host())
        .then(|| "Scrawl is running, and only its own recording has sound".to_owned());
    let mut mic = request.mic && silent_because.is_none();
    let mut live = live::begin(live::Claim {
        bundle: Some(bundle_dir.clone()),
        voice: mic,
        for_pid: Some(request.pid).filter(|pid| *pid != std::process::id()),
        ..live::Claim::default()
    });
    if mic
        && let Some(holder) = live
            .as_ref()
            .and_then(|live| live.behind(|claim| claim.voice))
    {
        mic = false;
        silent_because = Some(format!("{} has the microphone", holder.who()));
        if let Some(live) = live.as_mut() {
            live.set(|claim| claim.voice = false);
        }
    }
    let playback = mic.then(playback::Guard::start).flatten();
    let audio = mic
        .then(|| AudioRecorder::start_in(bundle_dir).ok())
        .flatten();
    let session = ScreenCaptureSession::start(
        target.clone(),
        Some(bundle_dir.join("recording.mp4")),
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
    );
    let started_at = std::time::Instant::now();
    let window_log = (target.mode == CaptureMode::Display)
        .then(|| windows::WindowLogger::start(target.frame, started_at, std::sync::Arc::default()));
    let pointer = studio::recording_for_studio()
        .then(|| studio::record::Recorder::start(target.frame, started_at))
        .flatten();
    started(recorder::Started {
        what: match (target.mode, &target.app) {
            (CaptureMode::Window, Some(app)) => format!("{app}’s window"),
            (CaptureMode::Window, None) => "a window".to_owned(),
            _ => "the screen".to_owned(),
        },
        mic,
        silent_because,
    });
    let asked = || live.as_ref().is_some_and(live::Live::asked_to_yield);
    let seconds = request.seconds.max(1);
    // Why it ends before its time, unless `scrawl record` ended it itself.
    let mut cut_short = None;
    while started_at.elapsed() < Duration::from_secs(seconds) {
        match stop() {
            Some(recorder::Stop::Asked) => break,
            Some(recorder::Stop::Leaving) => {
                cut_short = Some("Scrawl started, and records from now on");
                break;
            }
            None => {}
        }
        if asked() {
            cut_short = Some("Scrawl's own recording took the microphone");
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let cut_short = cut_short.map(|why| {
        format!(
            "Ended after {:.0} s of {seconds}: {why}.",
            started_at.elapsed().as_secs_f64()
        )
    });
    drop(playback);
    let recording = session.stop();
    if let Some(pointer) = pointer {
        pointer.finish(bundle_dir);
    }
    let activity = window_log
        .map(windows::WindowLogger::stop)
        .unwrap_or_default();
    let recorded_audio = audio.and_then(|a| a.stop().ok());
    if let Some(live) = live.as_mut() {
        live.building();
    }
    let (dir, mut bundle, mut summary) = finalize_capture_bundle(
        bundle_dir,
        target,
        recording,
        Vec::new(),
        Vec::new(),
        recorded_audio,
        request.note.clone(),
        activity,
    )?;
    if !mic {
        summary = mark_automated(&dir, &mut bundle)?;
    }
    Ok(recorder::Recorded { summary, cut_short })
}

/// Ctrl-C, `kill` or a closed terminal ends `scrawl record` early and still builds what it
/// recorded. A second one ends it there and then.
mod stop_signal {
    use std::sync::atomic::{AtomicBool, Ordering};

    static STOP: AtomicBool = AtomicBool::new(false);

    pub fn requested() -> bool {
        STOP.load(Ordering::Acquire)
    }

    #[cfg(unix)]
    pub fn install() {
        extern "C" fn stop(_: libc::c_int) {
            if STOP.swap(true, Ordering::AcqRel) {
                unsafe { libc::_exit(130) }
            }
        }
        let handler = stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            unsafe {
                libc::signal(signal, handler);
            }
        }
    }

    #[cfg(not(unix))]
    pub fn install() {}
}

fn main() -> Result<()> {
    if std::env::var_os("SCRAWL_BENCH_START").is_some() {
        ui::run_start_benchmark();
        return Ok(());
    }
    let cli = Cli::parse();
    let command = match cli.command {
        Some(command) => command,
        // `scrawl` typed in a terminal (on PATH through Settings › Agents or Homebrew) would
        // start a second menu-bar app. macOS opens the app with stdin on /dev/null.
        // On Windows `scrawl.exe` is a console program and Explorer gives it a console too, so a
        // bare launch always starts the app.
        None if cfg!(target_os = "macos")
            && std::io::IsTerminal::is_terminal(&std::io::stdin()) =>
        {
            <Cli as clap::CommandFactory>::command().print_help()?;
            return Ok(());
        }
        None => Command::App {
            record: false,
            iphone: false,
        },
    };
    match command {
        Command::App { record, iphone } => {
            #[cfg(target_os = "windows")]
            {
                win::shell::release_own_console();
                win::shell::wait_for_relauncher();
            }
            // One Scrawl owns the shortcuts and the menu bar. A restart overlaps for a moment.
            if !live::host(Duration::from_secs(5)) {
                let pid = live::host_pid().map_or_else(String::new, |pid| format!(" (pid {pid})"));
                eprintln!(
                    "Scrawl is already running{pid}: its shortcut records. For a recording beside it, use `scrawl record`."
                );
                std::process::exit(EX_TEMPFAIL);
            }
            ui::run_app(None, record, iphone, None);
            Ok(())
        }
        Command::Recorder => {
            // Its own session: a Ctrl-C or a closed terminal ends the `scrawl record` that
            // started it, not the recordings it holds for others.
            #[cfg(unix)]
            unsafe {
                libc::setsid();
            }
            recorder::serve_until_idle(std::sync::Arc::new(record_screen));
            Ok(())
        }
        Command::Live { json } => {
            let recordings = live::all();
            if json {
                println!("{}", serde_json::to_string_pretty(&recordings)?);
                return Ok(());
            }
            let now = now_epoch_ms();
            for entry in &recordings {
                // An iPhone recording also holds its phone: one line says it.
                let recording = |other: &live::Entry| {
                    other.claim.pid == entry.claim.pid
                        && other.claim.for_pid == entry.claim.for_pid
                        && other.claim.bundle.is_some()
                };
                if entry.claim.bundle.is_some() || !recordings.iter().any(recording) {
                    println!("{}", entry.describe(now));
                }
            }
            if recordings.is_empty() {
                eprintln!("Nothing is recording.");
            }
            Ok(())
        }
        Command::Audio { bundle, pick } => {
            let (dir, _) = handoff::load_bundle(&bundle)?;
            let Some(list) = tracks::read(&dir) else {
                println!("{} recorded from one microphone.", dir.display());
                return Ok(());
            };
            match pick {
                Some(pick) => {
                    let name = tracks::choose(&dir, &pick)?;
                    println!(
                        "{} now uses {name}; its transcript and summary.md are rebuilt.",
                        dir.display()
                    );
                }
                None => print!("{}", tracks::describe(&list)),
            }
            Ok(())
        }
        Command::Demo {
            out,
            clipboard,
            shapes,
        } => {
            let (dir, _bundle, summary) = generate_demo_bundle_with(out, shapes)?;
            if clipboard {
                let _ = handoff::copy_bundle_to_clipboard(&dir);
            }
            print!("{summary}");
            Ok(())
        }
        Command::Record {
            window,
            iphone: true,
            duration,
            mic,
            note,
            out,
        } => {
            // The person's recording, or another `scrawl record`, has the phone: say so before
            // anything of this one exists.
            if let Some(holder) = live::iphone_holder() {
                eprintln!("{}", live::Busy(holder));
                std::process::exit(EX_TEMPFAIL);
            }
            let bundle_dir = out.unwrap_or_else(|| {
                handoff::default_captures_dir().join(format!("{}.scrawl", make_bundle_id()))
            });
            std::fs::create_dir_all(&bundle_dir)?;
            let dev_id = window.or_else(|| {
                helper::devices()
                    .ok()
                    .and_then(|mut d| d.drain(..).next().map(|p| p.id))
            });
            let (mut live, mic) = record_claim(&bundle_dir, mic);
            let movie = bundle_dir.join("recording.mov");
            let started_session = if mic {
                phone::PhoneSession::start(&movie, dev_id.as_deref(), None)
            } else {
                phone::PhoneSession::start_silent(&movie, dev_id.as_deref())
            };
            let session = match started_session {
                Ok(session) => session,
                Err(error) => {
                    // Nothing was recorded: leave no empty bundle behind.
                    let _ = std::fs::remove_dir(&bundle_dir);
                    if error.downcast_ref::<live::Busy>().is_some() {
                        drop(live);
                        eprintln!("{error}");
                        std::process::exit(EX_TEMPFAIL);
                    }
                    return Err(error);
                }
            };
            let playback = mic.then(playback::Guard::start).flatten();
            let asked = || {
                session.asked_to_yield() || live.as_ref().is_some_and(live::Live::asked_to_yield)
            };
            let started = std::time::Instant::now();
            while !session.has_recording()
                && !session.has_ended()
                && started.elapsed() < Duration::from_secs(15)
                && !stop_signal::requested()
                && !asked()
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            if !session.has_recording() && (asked() || stop_signal::requested()) {
                let why = if asked() {
                    "Scrawl took the iPhone for its own recording"
                } else {
                    "stopped"
                };
                drop(session);
                drop(live);
                let _ = std::fs::remove_dir(&bundle_dir);
                eprintln!("Nothing recorded: {why} before the iPhone began.");
                std::process::exit(EX_TEMPFAIL);
            }
            announce_recording("the iPhone", &bundle_dir, duration, mic);
            let record_started = std::time::Instant::now();
            let target_dur = Duration::from_secs(duration.max(1));
            while !session.has_ended()
                && record_started.elapsed() < target_dur
                && !stop_signal::requested()
                && !asked()
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            if asked() {
                eprintln!("Ending early: Scrawl wants the iPhone for its own recording.");
            }
            drop(playback);
            let recording = session.stop()?;
            if let Some(live) = live.as_mut() {
                live.building();
            }
            let (dir, mut bundle, mut summary) =
                phone::finalize_live_capture(&bundle_dir, recording, Vec::new(), Vec::new(), note)?;
            if !mic {
                summary = mark_automated(&dir, &mut bundle)?;
            }
            print!("{summary}");
            Ok(())
        }
        Command::Record {
            window,
            iphone: false,
            duration,
            mic,
            note,
            out,
        } => {
            stop_signal::install();
            let out = out.unwrap_or_else(|| {
                handoff::default_captures_dir().join(format!("{}.scrawl", make_bundle_id()))
            });
            let request = recorder::Request {
                window,
                seconds: duration,
                mic,
                note,
                out: std::path::absolute(&out).unwrap_or(out),
                pid: std::process::id(),
            };
            let announce = |started: &recorder::Started| {
                if let Some(why) = &started.silent_because {
                    eprintln!("Recording without sound: {why}.");
                }
                announce_recording(&started.what, &request.out, request.seconds, started.mic);
            };
            // One process per build has ScreenCaptureKit (`recorder`): the app if it runs, else
            // a `scrawl recorder`. This one asks it, waits and prints.
            let recorded = match recorder::ask(&request, &stop_signal::requested, &announce) {
                recorder::Asked::Done(recorded) => Ok(recorded),
                recorder::Asked::Failed(failure) => Err(failure),
                // No recorder could be started: this process is the one, while it lasts.
                recorder::Asked::Yourself(_role) => record_screen(
                    &request,
                    &|| stop_signal::requested().then_some(recorder::Stop::Asked),
                    &|started| announce(&started),
                ),
            };
            match recorded {
                Ok(recorded) => {
                    print!("{}", recorded.summary);
                    // A take cut short behind its back is one to make again.
                    if let Some(why) = recorded.cut_short {
                        eprintln!("{why} {} holds what was recorded.", request.out.display());
                        std::process::exit(EX_TEMPFAIL);
                    }
                }
                Err(failure) => {
                    eprintln!("{}", failure.message);
                    std::process::exit(failure.code);
                }
            }
            Ok(())
        }
        Command::Import {
            recording,
            timeline,
            note,
            out,
            clipboard,
            transcriber,
        } => {
            if let Some(engine) = transcriber {
                transcribe::set_override(engine);
            }
            let (movie, timeline) =
                phone::resolve_import(recording.as_deref(), timeline.as_deref())?;
            let bundle_dir = out.unwrap_or_else(|| {
                handoff::default_captures_dir().join(format!("{}.scrawl", make_bundle_id()))
            });
            let (dir, _bundle, summary) =
                phone::import(&movie, timeline.as_deref(), &bundle_dir, note)?;
            if clipboard {
                handoff::copy_bundle_to_clipboard(&dir)?;
            }
            print!("{summary}");
            Ok(())
        }
        Command::Retranscribe { bundle } => {
            let (dir, _) = handoff::load_bundle(&bundle)?;
            if speech_model::transcribe_again(&dir)? {
                print!("{}", std::fs::read_to_string(dir.join("summary.md"))?);
                Ok(())
            } else {
                anyhow::bail!("No speech model yet; try again once it has downloaded")
            }
        }
        Command::Reprocess {
            bundle,
            out,
            bench,
            live_speed,
            transcriber,
            experiments,
        } => {
            if let Some(engine) = transcriber {
                transcribe::set_override(engine);
            }
            for name in &experiments {
                handoff::enable_experiment(name);
            }
            let (dir, old) = handoff::load_bundle(&bundle)?;
            let video = old
                .video
                .as_ref()
                .map(|v| dir.join(v))
                .filter(|p| p.is_file())
                .with_context(|| {
                    retention::missing_media_reason(&dir)
                        .unwrap_or_else(|| "The bundle has no video to reprocess".to_owned())
                })?;
            let flags: Vec<u64> = old
                .marks
                .iter()
                .filter(|m| m.shape == Shape::Flag)
                .map(|m| m.t0)
                .collect();
            if let Some(iters) = bench {
                let iters = iters.max(1);
                let video_name = video.file_name().context("Bad video name")?.to_owned();
                let prep_iter = |i: u32| -> Result<(PathBuf, PathBuf)> {
                    let iter_out = if i + 1 == iters {
                        out.clone()
                    } else {
                        out.with_file_name(format!("bench-{i}.scrawl"))
                    };
                    let _ = std::fs::remove_dir_all(&iter_out);
                    std::fs::create_dir_all(&iter_out)?;
                    let linked = iter_out.join(&video_name);
                    std::fs::hard_link(&video, &linked)
                        .or_else(|_| std::fs::copy(&video, &linked).map(|_| ()))?;
                    Ok((iter_out, linked))
                };
                let mut runs_ms = Vec::with_capacity(iters as usize);
                if let Some(device) = old.device.clone() {
                    for i in 0..iters {
                        let (iter_out, linked) = prep_iter(i)?;
                        let t0 = std::time::Instant::now();
                        phone::build_movie_bundle(
                            &iter_out,
                            phone::MovieCapture {
                                movie: linked,
                                target: old.target.clone(),
                                device: device.clone(),
                                events: old.events.clone(),
                                strokes: old.strokes.clone(),
                                flags: flags.clone(),
                                note: old.note.clone(),
                                context: old.context.clone(),
                                context_changes: old.context_changes.clone(),
                                screens: old.screens.clone(),
                                narration: None,
                            },
                        )?;
                        let _ = handoff::copy_bundle_to_clipboard(&iter_out);
                        runs_ms.push(t0.elapsed().as_secs_f64() * 1_000.0);
                        if i + 1 != iters {
                            let _ = std::fs::remove_dir_all(&iter_out);
                        }
                    }
                } else {
                    let offset = old.video_offset_ms;
                    let raw_candidates = helper::frames(
                        &video,
                        helper::FrameTimes::Every(220),
                        capture::CANDIDATE_EDGE as u32,
                    )?;
                    let mut candidate_buf =
                        capture::CandidateBuffer::new(capture::CANDIDATE_BUDGET_BYTES);
                    for mut frame in raw_candidates {
                        frame.t_ms += offset;
                        let urgent = old.strokes.iter().any(|s| s.t1.abs_diff(frame.t_ms) <= 150)
                            || old.events.iter().any(|e| match e {
                                InteractionEvent::Click { t, .. }
                                | InteractionEvent::Point { t, .. } => {
                                    t.abs_diff(frame.t_ms) <= 150
                                }
                                InteractionEvent::Drag { t1, .. } => t1.abs_diff(frame.t_ms) <= 150,
                                _ => false,
                            });
                        candidate_buf.push(frame, urgent);
                    }
                    let candidates = candidate_buf.into_frames();
                    let wav_bytes = old
                        .audio
                        .as_ref()
                        .map(|a| dir.join(a))
                        .filter(|p| p.is_file())
                        .map(std::fs::read)
                        .transpose()?;
                    for i in 0..iters {
                        let (iter_out, linked) = prep_iter(i)?;
                        let iter_frames = candidates.clone();
                        let iter_strokes = old.strokes.clone();
                        let iter_events = old.events.clone();
                        let iter_target = old.target.clone();
                        let iter_note = old.note.clone();
                        let mut iter_activity = windows::ActivityLog {
                            windows: old.windows.clone(),
                            cursor: old.cursor.clone(),
                            ..Default::default()
                        };
                        let iter_wav = wav_bytes.clone();
                        let live = match (live_speed, &iter_wav) {
                            (Some(speed), Some(wav)) => {
                                Some(live_transcribe::simulate(wav, speed)?)
                            }
                            _ => None,
                        };
                        let t0 = std::time::Instant::now();
                        let recorded = iter_wav
                            .map(audio::recorded_audio_from_wav)
                            .transpose()?
                            .map(|mut recorded| {
                                recorded.live = live_transcribe::Slot::new(live);
                                recorded
                            });
                        iter_activity.stop_started = Some(t0);
                        iter_activity.stop_ms = Some(t0.elapsed().as_millis() as u64);
                        finalize_capture_bundle(
                            &iter_out,
                            iter_target,
                            capture::ScreenRecording {
                                frames: iter_frames,
                                video: Some(linked),
                                duration_ms: old.duration_ms,
                                video_offset_ms: offset,
                            },
                            iter_strokes,
                            iter_events,
                            recorded,
                            iter_note,
                            iter_activity,
                        )?;
                        let _ = handoff::copy_bundle_to_clipboard(&iter_out);
                        runs_ms.push(t0.elapsed().as_secs_f64() * 1_000.0);
                        if i + 1 != iters {
                            let _ = std::fs::remove_dir_all(&iter_out);
                        }
                    }
                }
                let mut sorted = runs_ms.clone();
                sorted.sort_by(|a, b| a.total_cmp(b));
                let median = sorted[sorted.len() / 2];
                eprintln!(
                    "BENCH_FINISH runs_ms={:?} median_ms={:.1}",
                    runs_ms
                        .iter()
                        .map(|v| (*v * 10.0).round() / 10.0)
                        .collect::<Vec<_>>(),
                    median
                );
                return Ok(());
            }
            ensure!(!out.exists(), "{} already exists", out.display());
            std::fs::create_dir_all(&out)?;
            let copied = out.join(video.file_name().context("Bad video name")?);
            std::fs::copy(&video, &copied)?;
            let timeline_src = dir.join("timeline.json");
            if timeline_src.is_file() {
                let _ = std::fs::copy(&timeline_src, out.join("timeline.json"));
            }
            let summary = if let Some(device) = old.device.clone() {
                phone::build_movie_bundle(
                    &out,
                    phone::MovieCapture {
                        movie: copied,
                        target: old.target,
                        device,
                        events: old.events,
                        strokes: old.strokes,
                        flags,
                        note: old.note,
                        context: old.context,
                        context_changes: old.context_changes,
                        screens: old.screens,
                        narration: None,
                    },
                )?
                .2
            } else {
                if let Some(audio) = old
                    .audio
                    .as_ref()
                    .map(|a| dir.join(a))
                    .filter(|p| p.is_file())
                {
                    std::fs::copy(audio, out.join("audio.wav"))?;
                }
                rebuild_screen_bundle(
                    &out,
                    recover::Unfinished {
                        target: old.target,
                        duration_ms: old.duration_ms,
                        video: copied
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned()),
                        video_offset_ms: old.video_offset_ms,
                        strokes: old.strokes,
                        events: old.events,
                        note: old.note,
                        windows: old.windows,
                        cursor: old.cursor,
                    },
                )?
            };
            print!("{summary}");
            Ok(())
        }
        Command::Recover {
            bundle: Some(bundle),
            ..
        } => {
            ensure!(
                !live::holds(&bundle),
                "{} is still being recorded or built (`scrawl live`)",
                bundle.display()
            );
            print!("{}", recover::rebuild(&bundle, &recover::Media::SYSTEM)?);
            Ok(())
        }
        Command::Recover {
            bundle: None,
            captures,
        } => {
            let captures = captures.unwrap_or_else(handoff::default_captures_dir);
            let results = recover::run(&captures);
            let failed = results.iter().filter(|(_, r)| r.is_err()).count();
            for (dir, result) in results {
                match result {
                    Ok(_) => println!("rebuilt {}", dir.display()),
                    Err(error) => println!("failed  {}: {error:#}", dir.display()),
                }
            }
            ensure!(failed == 0, "{failed} bundle(s) could not be rebuilt");
            Ok(())
        }
        Command::Lab {
            command:
                LabCommand::Pill {
                    scene,
                    trace,
                    repeat,
                    time_scale,
                    no_backdrop,
                },
        } => {
            // Set before the app starts any thread; the lab reads them once.
            unsafe {
                if let Some(trace) = trace {
                    std::env::set_var("SCRAWL_MOTION_TRACE", trace);
                }
                if let Some(scale) = time_scale {
                    std::env::set_var("SCRAWL_TIME_SCALE", scale.to_string());
                }
            }
            ui::run_lab(ui::LabOptions {
                scene,
                repeat,
                backdrop: !no_backdrop,
            });
            Ok(())
        }
        Command::Tune { command } => ui::tune_command(match command.unwrap_or(TuneCommand::List) {
            TuneCommand::List => ui::TuneAction::List,
            TuneCommand::Set { key, value } => ui::TuneAction::Set(key, value),
            TuneCommand::Preset { number } => ui::TuneAction::Preset(number),
            TuneCommand::Reset => ui::TuneAction::Reset,
            TuneCommand::Rust => ui::TuneAction::Rust,
        }),
        Command::Looks { fetch } => studio::looks::command(fetch.as_deref()),
        Command::Studio {
            bundle,
            render,
            at,
            preset,
            describe,
            still,
            sound,
            sound_describe,
            reference,
            mix,
            story,
            no_story,
            front,
            serve,
        } => {
            if serve {
                return studio::editor::serve(&bundle);
            }
            let changes = studio::editor::Changes {
                preset: preset.as_deref(),
                text: describe.as_deref(),
                sound: sound.as_deref(),
                sound_text: sound_describe.as_deref(),
                reference: reference.as_deref(),
                story: (story || no_story).then_some(story),
            };
            if changes.any() {
                println!("{}", studio::editor::change_all(&bundle, &changes)?);
            }
            if let Some(out) = &mix {
                println!("{}", studio::editor::mix(&bundle, out)?);
            }
            if let Some(png) = still {
                studio::editor::still(&bundle, at, &png)?;
                println!("Wrote {}", png.display());
                return Ok(());
            }
            if (changes.any() || mix.is_some()) && render.is_none() {
                return Ok(());
            }
            helper::open_windows_from_shell(front);
            studio::editor::open(&bundle, render.map(|path| (path, at)), || {})
        }
        Command::Film { command } => film_command(command),
        Command::Sound { command } => match command {
            SoundCommand::Analyze { song } => {
                let analysis = helper::analyze_song(&song)?;
                println!("{}", serde_json::to_string_pretty(&analysis)?);
                eprintln!("{}", analysis.summary());
                Ok(())
            }
            SoundCommand::Split { song, out_dir } => {
                std::fs::create_dir_all(&out_dir)?;
                for file in helper::split_audio(&song, &out_dir)? {
                    println!("{}", file.display());
                }
                Ok(())
            }
        },
        Command::Improve {
            bundle,
            text,
            front,
        } => {
            helper::open_windows_from_shell(front);
            let outcome = match text {
                Some(text) => Some(improve::apply(&bundle, &text)?),
                None => improve::edit(&bundle)?,
            };
            match outcome {
                Some(outcome) => println!("{}", outcome.line()),
                None => println!("Cancelled"),
            }
            Ok(())
        }
        Command::Vocab { command } => vocab_command(command.unwrap_or(VocabCommand::List)),
        Command::Parakeet { wav } => parakeet_command(wav),
        Command::Mic {
            command: MicCommand::List,
        } => {
            mic_list();
            Ok(())
        }
        Command::Mic {
            command: MicCommand::Watch,
        } => {
            let _watch = mic::Watch::start(|| {
                println!("[{}]", now_epoch_ms());
                mic_list();
            });
            loop {
                std::thread::park();
            }
        }
        Command::Mic {
            command: MicCommand::Set { id },
        } => {
            let inputs = mic::inputs();
            if id != "default" && inputs.find(&id).is_none() {
                anyhow::bail!("No connected microphone has id {id}; see `scrawl mic list`");
            }
            mic::save_in(&handoff::default_config_path(), &id, &inputs)?;
            mic_list();
            Ok(())
        }
        Command::Hex {
            command: HexCommand::Status,
        } => {
            hex_status();
            Ok(())
        }
        Command::Devices => {
            for device in helper::devices()? {
                println!("{}\t{}", device.name, device.id);
            }
            Ok(())
        }
        Command::SckProbe { watch } => {
            refuse_beside_the_recorder("A ScreenCaptureKit probe");
            let end =
                std::time::Instant::now() + std::time::Duration::from_secs(watch.unwrap_or(0));
            loop {
                let started = std::time::Instant::now();
                let preflight = capture::screen_capture_granted();
                let result = capture::screen_capture_probe();
                let mut line = serde_json::json!({
                    "pid": std::process::id(),
                    "preflight": preflight,
                    "ok": result.is_ok(),
                    "ms": started.elapsed().as_millis() as u64,
                });
                match result {
                    Ok((w, h)) => line["screenshot"] = format!("{w}x{h}").into(),
                    Err(error) => line["error"] = error.into(),
                }
                println!("{line}");
                if std::time::Instant::now() >= end {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Ok(())
        }
        Command::Inspect {
            bundle,
            json,
            marks,
            experiments,
        } => {
            for name in &experiments {
                handoff::enable_experiment(name);
            }
            let (dir, loaded) = handoff::load_bundle(&bundle)?;
            if marks {
                let entries = agent_context::mark_entries(&loaded);
                if json {
                    let list: Vec<_> = entries.iter().map(|e| e.json()).collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else if entries.is_empty() {
                    println!("No marks");
                } else {
                    for entry in &entries {
                        println!("{}", entry.line());
                    }
                }
            } else if json {
                println!("{}", serde_json::to_string_pretty(&loaded)?);
            } else {
                print!("{}", summary_markdown(&loaded, &dir));
            }
            Ok(())
        }
        Command::Clean {
            dry_run,
            captures,
            days_ahead,
        } => {
            let captures = captures.unwrap_or_else(handoff::default_captures_dir);
            let policy = retention::Policy::load();
            let ahead = Duration::from_secs_f64(days_ahead.max(0.0) * 86_400.0);
            let (actions, report) = retention::run_pass(&captures, &policy, dry_run, ahead, true);
            for action in &actions {
                let line = match action {
                    retention::Action::TrashMedia { bundle, .. } => {
                        format!("trash media  {}", bundle.display())
                    }
                    retention::Action::TrashBundle(bundle) => {
                        format!("trash bundle {}", bundle.display())
                    }
                    retention::Action::Shrink { video, .. } => {
                        format!("shrink       {}", video.display())
                    }
                };
                println!("{line}");
            }
            if !dry_run {
                println!(
                    "{} freed; {} is now {}",
                    retention::format_bytes(report.freed),
                    captures.display(),
                    retention::format_bytes(retention::captures_size(&captures))
                );
            }
            Ok(())
        }
        Command::Pin { bundle, off } => {
            let dir = handoff::resolve_bundle_dir(&bundle)?;
            let marker = dir.join(retention::PINNED);
            if off {
                let _ = std::fs::remove_file(&marker);
                println!("Unpinned {}", dir.display());
            } else {
                std::fs::write(&marker, "")?;
                println!("Pinned {}", dir.display());
            }
            Ok(())
        }
        Command::Frames {
            bundle,
            from,
            to,
            fps,
        } => {
            let from_ms =
                parse_clock_ms(&from).with_context(|| format!("invalid --from time: {from}"))?;
            let to_ms = parse_clock_ms(&to).with_context(|| format!("invalid --to time: {to}"))?;
            let extracted = handoff::extract_frames_range(&bundle, from_ms, to_ms, fps)?;
            for path in extracted {
                println!("{}", path.display());
            }
            Ok(())
        }
        Command::Export {
            bundle,
            out,
            crop,
            size,
            zoom,
            no_ink,
            no_clicks,
            hevc,
            fps,
            studio,
        } => {
            let (dir, loaded) = handoff::load_bundle(&bundle)?;
            let options = export::Options {
                out,
                crop,
                size,
                zoom,
                ink: !no_ink,
                clicks: !no_clicks,
                hevc,
                fps,
                background: false,
                studio: studio.then(|| studio::Doc::load(&dir)),
            };
            let mut last = -1;
            let exported = export::export(&dir, &loaded, &options, &mut |fraction| {
                let percent = (fraction * 100.0) as i32;
                if percent != last && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                    last = percent;
                    eprint!("\rExporting {percent}%");
                }
            });
            if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                eprintln!();
            }
            println!("{}", export::describe(&exported?));
            Ok(())
        }
        Command::Zoom {
            bundle,
            at,
            mark,
            frame,
            span,
            frames,
            full,
        } => {
            let (dir, loaded) = handoff::load_bundle(&bundle)?;
            ensure!(span.is_finite() && span > 0.0, "--span must be positive");
            let focus = if let Some(query) = &mark {
                let entry =
                    agent_context::find_mark(&loaded, query, frame).map_err(anyhow::Error::msg)?;
                println!("{}", entry.line());
                zoom::Focus::Mark(entry)
            } else {
                zoom::Focus::At(at.as_deref().context("Pass --at or --mark")?)
            };
            let sheet = zoom::zoom(&dir, &loaded, focus, (span * 1_000.0) as u64, frames, !full)?;
            println!("{}", sheet.path.display());
            println!(
                "{} → {}, {} frames: {}",
                zoom::clock(sheet.from_ms),
                zoom::clock(sheet.to_ms),
                sheet.cells.len(),
                sheet
                    .cells
                    .iter()
                    .map(|(i, t)| format!("#{i} {}", zoom::clock(*t)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if !sheet.said.is_empty() {
                println!("Said: “{}”", sheet.said);
            }
            Ok(())
        }
        Command::Autocrop {
            bundle,
            open,
            serve,
            port,
        } => {
            let (dir, loaded) = handoff::load_bundle(&bundle)?;
            if loaded.windows.is_empty() {
                eprintln!(
                    "No window log in this bundle (record in Screen mode to get one); \
                     the playground falls back to activity only."
                );
            }
            if serve {
                return autocrop_lab::serve(&dir, &loaded, port, open);
            }
            let page = autocrop_lab::export(&dir, &loaded)?;
            println!("{}", page.display());
            if open {
                handoff::open_path(&page)?;
            }
            Ok(())
        }
        Command::Fixture {
            scenario,
            out,
            settings,
        } => {
            let settings = settings
                .map(|p| -> Result<autocrop::Settings> {
                    Ok(serde_json::from_slice(&std::fs::read(p)?)?)
                })
                .transpose()?;
            let dir = autocrop_lab::build_fixture(&scenario, &out, settings)?;
            println!("{}", dir.display());
            Ok(())
        }
        Command::CaptureSim {
            scenario,
            seconds,
            movie,
            legacy,
            out,
        } => {
            let report =
                autocrop_lab::simulate_capture(&scenario, seconds, movie.as_deref(), legacy, &out)?;
            println!("{}", serde_json::to_string(&report)?);
            Ok(())
        }
        Command::AutocropEval {
            bundles,
            settings,
            sweep,
            json,
            export,
        } => {
            let settings: autocrop::Settings = match settings {
                Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
                None => autocrop::Settings::default(),
            };
            let mut dirs = Vec::new();
            for path in bundles {
                if path.join("scrawl.json").is_file() {
                    dirs.push(path);
                } else {
                    let mut found: Vec<PathBuf> = std::fs::read_dir(&path)?
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.join("truth.json").is_file())
                        .collect();
                    found.sort();
                    dirs.extend(found);
                }
            }
            let cases = dirs
                .iter()
                .map(|d| autocrop_lab::load_case(d))
                .collect::<Result<Vec<_>>>()?;
            if let Some(path) = export {
                std::fs::write(path, autocrop_lab::export_cases(&cases)?)?;
            }
            autocrop_lab::print_scores("uncropped", &autocrop_lab::score_uncropped(&cases));
            let scores = autocrop_lab::score_all(&cases, &settings);
            autocrop_lab::print_scores("settings", &scores);
            let scores = if sweep {
                let (best, _) = autocrop_lab::sweep(&cases, &settings);
                let scores = autocrop_lab::score_all(&cases, &best);
                autocrop_lab::print_scores("swept", &scores);
                println!("{}", serde_json::to_string_pretty(&best)?);
                scores
            } else {
                scores
            };
            if let Some(path) = json {
                std::fs::write(path, serde_json::to_vec_pretty(&scores)?)?;
            }
            Ok(())
        }
        Command::Windows { repeat } => {
            // From CoreGraphics alone: ScreenCaptureKit is the recorder's (`recorder`).
            let target = capture::display_target();
            let dock = windows::dock_rect(target.frame);
            let mut cache = std::collections::HashMap::new();
            let started = std::time::Instant::now();
            let mut windows = Vec::new();
            for _ in 0..repeat.max(1) {
                windows = windows::snapshot(target.frame, dock, &mut cache);
            }
            let each = started.elapsed().as_secs_f64() * 1_000.0 / f64::from(repeat.max(1));
            println!("{}", serde_json::to_string_pretty(&windows)?);
            eprintln!(
                "{} windows on display {} ({}×{} pt), {each:.2} ms per snapshot",
                windows.len(),
                target.display_id,
                target.frame.width,
                target.frame.height
            );
            Ok(())
        }
        Command::Send {
            bundle,
            session,
            reroute,
            clipboard,
        } => {
            let dir = handoff::resolve_bundle_dir(&bundle)?;
            if clipboard {
                handoff::copy_bundle_to_clipboard(&dir)?;
                println!("Copied {} to clipboard", dir.display());
            } else {
                let target_session = handoff::send_to_opencode(&dir, session.as_deref(), reroute)?;
                println!(
                    "Sent {} to OpenCode session {target_session}",
                    dir.display()
                );
            }
            Ok(())
        }
        Command::Route {
            url,
            browser,
            explain,
        } => {
            let url = match (url, browser) {
                (Some(url), _) => Some(url),
                (None, Some(browser)) => Some(
                    routing::browser_tab_url(&browser)
                        .with_context(|| format!("Couldn't read the front tab of {browser}"))?,
                ),
                (None, None) => None,
            };
            if let Some(bundle) = explain {
                print!("{}", routing::explain_bundle(&bundle, url.as_deref())?);
                return Ok(());
            }
            let url = url.context("Pass --url or --browser")?;
            match routing::route(&url, &routing::Hooks::default()) {
                Ok(dest) => println!("{}", serde_json::to_string_pretty(&dest)?),
                Err(reason) => println!("{url}: clipboard only ({reason})"),
            }
            Ok(())
        }
        Command::Preview {
            bundle,
            capture_screenshot,
            front,
        } => {
            helper::open_windows_from_shell(front);
            let initial = handoff::load_bundle(&bundle).ok().or_else(|| {
                generate_demo_bundle(None)
                    .ok()
                    .map(|(dir, loaded, _)| (dir, loaded))
            });
            // A review window beside the app, never in its place: the shortcuts and the
            // recording stay the app's, and the app can still start while this is open.
            live::guest();
            ui::run_app(initial, false, false, capture_screenshot);
            Ok(())
        }
        Command::Link {
            scheme,
            urls,
            session,
            port,
        } => {
            let token = handoff::ensure_ingest_token()?;
            let resolved_urls = if urls.is_empty() {
                phone::discover_default_ingest_urls(port)
            } else {
                urls
            };
            ensure!(
                !resolved_urls.is_empty(),
                "Could not discover a Tailscale or LAN IP; pass --url http://<host>:{port}"
            );
            let link =
                phone::format_setup_link(&scheme, &resolved_urls, &token, session.as_deref())?;
            println!("{link}");
            if let Ok(qr) = helper::qr(&link) {
                eprintln!("\n{qr}");
            }
            Ok(())
        }
        Command::Serve {
            port,
            usb,
            no_opencode,
        } => phone::run_ingest_server(port, usb, no_opencode),
        Command::Skill => {
            print!("{SKILL}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_failures_do_not_publish_a_manifest() {
        let root = std::env::temp_dir().join(make_bundle_id());
        let (_, mut bundle, _) = generate_demo_bundle(Some(root.join("demo.scrawl"))).unwrap();
        let frame = RgbaFrame::new(0, 1, 1, vec![20, 30, 40, 255]);
        let mut key = bundle.keyframes[0].clone();
        key.file = "frames/missing/frame.png".into();
        let frame_failure = root.join("frame-failure.scrawl");
        assert!(
            write_bundle_artifacts(
                &frame_failure,
                &bundle,
                &[(key, frame.clone())],
                &frame,
                "summary"
            )
            .is_err()
        );
        assert!(!frame_failure.join("scrawl.json").exists());

        bundle.contact_sheet = "missing/contact-sheet.png".into();
        let sheet_failure = root.join("sheet-failure.scrawl");
        assert!(write_bundle_artifacts(&sheet_failure, &bundle, &[], &frame, "summary").is_err());
        assert!(!sheet_failure.join("scrawl.json").exists());

        bundle.contact_sheet = "contact-sheet.png".into();
        let empty_frames = root.join("empty-frames.scrawl");
        write_bundle_artifacts(&empty_frames, &bundle, &[], &frame, "summary").unwrap();
        assert!(empty_frames.join("scrawl.json").exists());
        assert!(empty_frames.join("contact-sheet.png").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn full_keyframes_match_by_time_and_preserve_partial_decodes() {
        let kf = |index: usize, t: u64| model::Keyframe {
            index,
            t,
            reason: model::KeyframeReason::Click,
            file: format!("frames/frame-{index:02}.png"),
            event: "tap".into(),
            said: None,
            mark_id: None,
            cursor: None,
        };
        let small = |t: u64| RgbaFrame::new(t, 32, 32, vec![10; 32 * 32 * 4]);
        let large = |t: u64| RgbaFrame::new(t, 160, 160, vec![200; 160 * 160 * 4]);

        let selected = vec![
            (kf(1, 1_000), small(1_000)),
            (kf(2, 2_000), small(2_000)),
            (kf(3, 3_000), small(3_000)),
        ];
        // Frame at 2_000 failed to decode and frames arrived out of order (3_000 clamped to 2_999).
        let full = vec![large(2_999), large(1_000)];
        let (merged, matched) = merge_full_keyframes(selected, full);
        assert_eq!(matched, 2);
        assert_eq!(merged[0].1.width, 160);
        assert_eq!(merged[0].1.t_ms, 1_000);
        assert_eq!(merged[1].1.width, 32);
        assert_eq!(merged[1].1.t_ms, 2_000);
        assert_eq!(merged[2].1.width, 160);
        assert_eq!(merged[2].1.t_ms, 3_000);
    }
}
