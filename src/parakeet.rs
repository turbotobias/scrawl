//! NVIDIA's Parakeet models as FluidAudio keeps them on this Mac (VoiceInk's downloads, in
//! `~/Library/Application Support/FluidAudio/Models`), run by `scrawl-helper parakeet` with
//! Core ML (`helper/Parakeet.swift`). `"transcriber": "parakeet"` picks this engine and
//! `"parakeetModel"` a model by its folder name; without one the strongest installed model is
//! used (`STRENGTH`). Word times come from the model's own frames, so they aren't estimates.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::model::{TranscriptData, TranscriptSegment, WordTiming};

/// Folder names, strongest first; anything else that looks like a Parakeet model comes after.
const STRENGTH: [&str; 4] = [
    "parakeet-unified-en-0.6b",
    "parakeet-ultra",
    "parakeet-tdt-0.6b-v3-coreml",
    "parakeet-tdt-0.6b-v2-coreml",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// The folder name, as `"parakeetModel"` names it.
    pub id: String,
    pub title: String,
    pub dir: PathBuf,
}

pub fn models_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("SCRAWL_PARAKEET_MODELS") {
        return Some(PathBuf::from(dir));
    }
    dirs::home_dir().map(|home| home.join("Library/Application Support/FluidAudio/Models"))
}

/// The Parakeet models installed, strongest first.
pub fn installed() -> Vec<Model> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    models_dir()
        .map(|dir| installed_in(&dir))
        .unwrap_or_default()
}

pub fn installed_in(dir: &Path) -> Vec<Model> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut models: Vec<Model> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| runnable(path))
        .filter_map(|path| {
            let id = path.file_name()?.to_str()?.to_owned();
            Some(Model {
                title: title(&id),
                id,
                dir: path,
            })
        })
        .collect();
    models.sort_by_key(|model| {
        (
            STRENGTH
                .iter()
                .position(|name| *name == model.id)
                .unwrap_or(STRENGTH.len()),
            model.id.clone(),
        )
    });
    models
}

/// A folder with the encoder, decoder and joint the helper runs, and a vocabulary.
fn runnable(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_lowercase))
        .collect();
    let compiled = |part: &str, not: &str| {
        names
            .iter()
            .any(|n| n.ends_with(".mlmodelc") && n.contains(part) && !n.contains(not))
    };
    compiled("encoder", "streaming")
        && compiled("decoder", "joint")
        && compiled("joint", "\0")
        && names
            .iter()
            .any(|n| n.contains("vocab") && n.ends_with(".json"))
}

/// `parakeet-unified-en-0.6b` → `Parakeet Unified EN 0.6B` (as the helper names it).
pub fn title(id: &str) -> String {
    id.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            if part.len() <= 3 || part.starts_with(|c: char| c.is_ascii_digit()) {
                part.to_uppercase()
            } else {
                let mut chars = part.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The configured model when it's installed, else the strongest one.
pub fn pick(models: &[Model], configured: Option<&str>) -> Option<Model> {
    configured
        .and_then(|id| models.iter().find(|model| model.id == id))
        .or_else(|| models.first())
        .cloned()
}

pub fn chosen() -> Option<Model> {
    pick(&installed(), crate::handoff::parakeet_model().as_deref())
}

#[derive(Deserialize)]
struct Output {
    engine: String,
    text: String,
    segments: Vec<TranscriptSegment>,
    words: Vec<WordTiming>,
    #[serde(default)]
    timing: Option<serde_json::Value>,
}

/// Transcribes `wav` with `model`, spelling `vocabulary`'s names.
pub fn transcribe(
    wav: &Path,
    model: &Model,
    vocabulary: &crate::vocabulary::Vocabulary,
) -> Result<TranscriptData> {
    let names = vocabulary.spellings_file();
    let mut args = vec![
        std::ffi::OsStr::new("parakeet"),
        wav.as_os_str(),
        std::ffi::OsStr::new("--model"),
        model.dir.as_os_str(),
    ];
    if let Some(names) = &names {
        args.push(std::ffi::OsStr::new("--vocabulary"));
        args.push(names.path().as_os_str());
    }
    // The first run compiles the encoder for the Neural Engine, which takes a while once.
    let output: Output = crate::helper::run_json(&args, Duration::from_secs(300))
        .with_context(|| format!("{} failed", model.title))?;
    if let Some(timing) = &output.timing {
        crate::capture::scrawl_log(format!("{}: {timing}", output.engine));
    }
    if output.words.is_empty() && !output.text.trim().is_empty() {
        bail!("{} gave text without words", model.title);
    }
    Ok(TranscriptData {
        source: "parakeet".into(),
        model: Some(output.engine),
        text: output.text,
        segments: output.segments,
        words: output.words,
        estimated: false,
        missing: None,
    })
}

/// Loads the chosen model once in the background, so the first recording after launch (or
/// after choosing it) doesn't wait for Core ML to compile it.
pub fn warm() {
    if crate::transcribe::Engine::preferred() != crate::transcribe::Engine::Parakeet {
        return;
    }
    let Some(model) = chosen() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("scrawl-parakeet-warm".into())
        .spawn(move || {
            let args = [
                std::ffi::OsStr::new("parakeet"),
                std::ffi::OsStr::new("--warm"),
                std::ffi::OsStr::new("--model"),
                model.dir.as_os_str(),
            ];
            match crate::helper::run_json::<serde_json::Value>(&args, Duration::from_secs(300)) {
                Ok(done) => crate::capture::scrawl_log(format!("Parakeet ready: {done}")),
                Err(error) => crate::capture::scrawl_log(format!(
                    "Parakeet couldn't load {}: {error:#}",
                    model.title
                )),
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(root: &Path, name: &str, files: &[&str]) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for file in files {
            if file.ends_with(".mlmodelc") {
                std::fs::create_dir_all(dir.join(file)).unwrap();
            } else {
                std::fs::write(dir.join(file), "{}").unwrap();
            }
        }
    }

    #[test]
    fn finds_runnable_models_strongest_first() {
        let root = std::env::temp_dir().join(format!("scrawl-parakeet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        folder(
            &root,
            "parakeet-ultra",
            &[
                "Preprocessor.mlmodelc",
                "Encoder.mlmodelc",
                "Decoder.mlmodelc",
                "JointDecisionv3.mlmodelc",
                "parakeet_v3_vocab.json",
            ],
        );
        folder(
            &root,
            "parakeet-unified-en-0.6b",
            &[
                "parakeet_unified_decoder.mlmodelc",
                "parakeet_unified_encoder_int8.mlmodelc",
                "parakeet_unified_encoder_streaming_70_7_7_int8.mlmodelc",
                "parakeet_unified_joint_decision_single_step.mlmodelc",
                "vocab.json",
            ],
        );
        // VAD only, and a model with just a streaming encoder: not runnable.
        folder(
            &root,
            "silero-vad",
            &["silero-vad-unified-256ms-v6.2.1.mlmodelc"],
        );
        folder(
            &root,
            "parakeet-eou",
            &[
                "streaming_encoder.mlmodelc",
                "decoder.mlmodelc",
                "joint.mlmodelc",
                "vocab.json",
            ],
        );
        let models = installed_in(&root);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["parakeet-unified-en-0.6b", "parakeet-ultra"]);
        assert_eq!(models[0].title, "Parakeet Unified EN 0.6B");
        assert_eq!(
            pick(&models, Some("parakeet-ultra")).unwrap().id,
            "parakeet-ultra"
        );
        assert_eq!(
            pick(&models, Some("gone")).unwrap().id,
            "parakeet-unified-en-0.6b"
        );
        assert_eq!(pick(&[], None), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn titles_read_like_the_helpers() {
        assert_eq!(title("parakeet-ultra"), "Parakeet Ultra");
        assert_eq!(
            title("parakeet-tdt-0.6b-v3-coreml"),
            "Parakeet TDT 0.6B V3 Coreml"
        );
    }
}
