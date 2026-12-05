//! Improve Transcript: the user fixes a capture's words in `scrawl-helper transcript-editor`
//! (select what was misheard, type what was said), the bundle is rebuilt with them (each
//! keyframe's words, `scrawl.json`, `summary.md`), and the names the fix wrote are learned
//! (`vocabulary::learn`) so the next transcripts get them right. Words that stayed keep their
//! times; replaced ones share the time of what they replace.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::vocabulary::{self, Vocabulary};

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// The words changed (saving the same words changes nothing).
    pub changed: bool,
    /// Names approved by this fix.
    pub learned: Vec<String>,
}

impl Outcome {
    /// One line for the menu bar or the terminal.
    pub fn line(&self) -> String {
        match (self.changed, self.learned.as_slice()) {
            (false, _) => "Transcript unchanged".into(),
            (true, []) => "Transcript fixed".into(),
            (true, names) => format!("Transcript fixed · learned {}", names.join(", ")),
        }
    }
}

/// Opens the editor on a bundle (`latest` works) and applies what the user saved; `Ok(None)` when
/// they cancelled.
pub fn edit(bundle: &Path) -> Result<Option<Outcome>> {
    let (dir, loaded) = crate::handoff::load_bundle(bundle)?;
    let text = vocabulary::editable_text(&loaded.transcript);
    if text.trim().is_empty() {
        bail!("This capture has no words to improve");
    }
    let title = loaded
        .target
        .app
        .clone()
        .or(loaded.target.window_title.clone())
        .unwrap_or_default();
    let input = serde_json::json!({
        "text": text,
        "names": Vocabulary::load().spellings(),
        "title": title,
    });
    match run_editor(&input)? {
        Some(edited) => apply(&dir, &edited).map(Some),
        None => Ok(None),
    }
}

/// Puts `edited` (the whole transcript as the user wants it) in the bundle and learns from it.
pub fn apply(bundle: &Path, edited: &str) -> Result<Outcome> {
    apply_with(bundle, edited, &vocabulary::path())
}

fn apply_with(bundle: &Path, edited: &str, vocabulary_path: &Path) -> Result<Outcome> {
    let (dir, mut loaded) = crate::handoff::load_bundle(bundle)?;
    let before_words = vocabulary::timed_words(&loaded.transcript);
    let before: Vec<&str> = before_words.iter().map(|w| w.text.as_str()).collect();
    let after: Vec<&str> = edited.split_whitespace().collect();
    if before == after {
        return Ok(Outcome::default());
    }
    let learned = Vocabulary::update(vocabulary_path, |vocabulary| {
        let learned = vocabulary::learn(&before, &after, vocabulary);
        (!learned.is_empty(), learned)
    })?;
    let transcript = vocabulary::edited(&loaded.transcript, edited);
    crate::speech_model::rewrite_transcript(&dir, &mut loaded, transcript)?;
    crate::capture::scrawl_log(format!(
        "Improve Transcript: {} words fixed in {}, learned {:?}",
        vocabulary::align(&before, &after)
            .iter()
            .filter(|p| matches!(p, vocabulary::Pair::Changed(..)))
            .count(),
        dir.display(),
        learned
    ));
    Ok(Outcome {
        changed: true,
        learned,
    })
}

/// Shows the editor and waits for it: the text saved, or `None` for Cancel.
fn run_editor(input: &serde_json::Value) -> Result<Option<String>> {
    let mut command = Command::new(crate::helper::path()?);
    let mut child = crate::helper::place(&mut command)
        .arg("transcript-editor")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not open Improve Transcript")?;
    {
        let mut stdin = child.stdin.take().context("No helper stdin")?;
        writeln!(stdin, "{input}")?;
    }
    let stdout = child.stdout.take().context("No helper stdout")?;
    let mut saved = None;
    let mut answered = false;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        match event["action"].as_str() {
            Some("save") => {
                saved = event["text"].as_str().map(str::to_owned);
                answered = true;
            }
            Some("cancel") => {
                saved = None;
                answered = true;
            }
            _ => {}
        }
    }
    let status = child.wait()?;
    if !answered {
        bail!("Improve Transcript closed without an answer ({status})");
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fix_rewrites_the_bundle_and_learns_the_name() {
        let root = std::env::temp_dir().join(format!("scrawl-improve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("capture.scrawl");
        std::fs::create_dir_all(&dir).unwrap();
        let mut bundle: crate::model::ScrawlBundle = serde_json::from_value(serde_json::json!({
            "version": 1, "id": "t", "createdAtMs": 0, "durationMs": 1_000,
            "target": {"mode": "device", "displayId": 0,
                "frame": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0, "scale": 1.0}},
            "transcript": {"source": "test", "text": "", "segments": []},
            "strokes": [], "marks": [], "events": [], "keyframes": [], "contactSheet": "c.png"
        }))
        .unwrap();
        bundle.transcript = crate::model::TranscriptData {
            source: "parakeet".into(),
            text: "Open key walloon now.".into(),
            segments: vec![crate::model::TranscriptSegment {
                t0: 0,
                t1: 900,
                text: "Open key walloon now.".into(),
            }],
            words: ["Open", "key", "walloon", "now."]
                .iter()
                .enumerate()
                .map(|(i, w)| crate::model::WordTiming {
                    t0: i as u64 * 200,
                    t1: i as u64 * 200 + 180,
                    text: (*w).into(),
                })
                .collect(),
            ..Default::default()
        };
        std::fs::write(
            dir.join("scrawl.json"),
            serde_json::to_vec(&bundle).unwrap(),
        )
        .unwrap();
        let vocab = root.join("vocabulary.json");
        let outcome = apply_with(&dir, "Open Keawloon now.", &vocab).unwrap();
        assert_eq!(
            outcome,
            Outcome {
                changed: true,
                learned: vec!["Keawloon".into()]
            }
        );
        let (_, saved) = crate::handoff::load_bundle(&dir).unwrap();
        assert_eq!(saved.transcript.text, "Open Keawloon now.");
        assert_eq!(saved.transcript.words[1].text, "Keawloon");
        assert_eq!(saved.transcript.words[1].t0, 200);
        assert!(
            std::fs::read_to_string(dir.join("summary.md"))
                .unwrap()
                .contains("Keawloon")
        );
        let learned = Vocabulary::load_from(&vocab);
        assert_eq!(learned.names, vec!["Keawloon".to_owned()]);
        assert_eq!(learned.heard[0].heard, "key walloon");
        // Saving the same words again changes nothing.
        assert_eq!(
            apply_with(&dir, "Open Keawloon now.", &vocab).unwrap(),
            Outcome::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
