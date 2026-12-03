//! Names the user wants spelled their way, and what they've said instead (`vocabulary.json`,
//! beside `config.json`).
//!
//! - **Names** are approved spellings: typed in Settings › Vocabulary or `scrawl vocab add`,
//!   approved from a suggestion, or learned from a fix in Improve Transcript. Parakeet spells them
//!   while decoding and Apple Speech gets them as context (`spellings`).
//! - **Heard** pairs are what a transcript said where the user meant a name ("key walloon" →
//!   "Keawloon"), learned from fixes (`learn`).
//! - **Suggested** names were seen on screen during a capture (the app and window title) and
//!   wait for the user's approval; **dismissed** ones are never suggested again.
//!
//! `correct` puts every transcript, whichever engine made it, through the same rules: heard pairs
//! first, then a name wherever words spell it with the spaces or case wrong ("Fluid Audio" →
//! "FluidAudio"), then a name wherever a word that isn't an everyday word sounds and reads close
//! to it ("Setayang" → "Setyang"). Everyday words (lower-case entries of the system word list)
//! are only ever changed by a heard pair, so "scroll" never becomes "Scrawl" by guesswork.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::model::{TranscriptData, TranscriptSegment, WordTiming};

const FILE: &str = "vocabulary.json";
/// A fix longer than this on either side is a rewrite, not a name.
const MOST_WORDS: usize = 5;
/// Windows of up to this many words are compared with a name.
const WINDOW: usize = 3;
/// Suggestions kept waiting, newest last.
const MOST_SUGGESTED: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vocabulary {
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub heard: Vec<Heard>,
    #[serde(default)]
    pub suggested: Vec<String>,
    #[serde(default)]
    pub dismissed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    /// The words as transcribed, lower case without punctuation.
    pub heard: String,
    /// What the user meant, as they wrote it.
    pub meant: String,
}

pub fn path() -> PathBuf {
    crate::handoff::default_config_path().with_file_name(FILE)
}

impl Vocabulary {
    /// The user's vocabulary; tests get an empty one, so a fixture never reads or writes theirs.
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        Self::load_from(&path())
    }

    /// A missing or unreadable file is an empty vocabulary (logged when unreadable).
    pub fn load_from(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                crate::capture::scrawl_log(format!("{FILE}: unreadable, ignored ({error})"));
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        if cfg!(test) {
            return Ok(());
        }
        self.save_to(&path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("Could not write {}", temp.display()))?;
        std::fs::rename(&temp, path).with_context(|| format!("Could not save {}", path.display()))
    }

    /// Loads, changes and saves the file at `path` as one step, so two of the app's writers (a
    /// finished capture's suggestions, Settings, Improve Transcript) never undo each other.
    /// Saves only when `change` says it changed something.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Self) -> (bool, T)) -> Result<T> {
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _writing = WRITING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut vocabulary = Self::load_from(path);
        let (changed, value) = change(&mut vocabulary);
        if changed {
            vocabulary.save_to(path)?;
        }
        Ok(value)
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.heard.is_empty()
    }

    /// Approves `name`; false when it was already there or is blank.
    pub fn add(&mut self, name: &str) -> bool {
        let name = clean(name);
        if name.is_empty() {
            return false;
        }
        self.suggested.retain(|s| !same(s, &name));
        self.dismissed.retain(|s| !same(s, &name));
        if self.names.iter().any(|n| n == &name) {
            return false;
        }
        // A new spelling replaces one that differs only in case.
        self.names.retain(|n| !same(n, &name));
        self.names.push(name);
        true
    }

    /// Forgets `name` and what was heard for it.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = (self.names.len(), self.heard.len(), self.suggested.len());
        self.names.retain(|n| !same(n, name));
        self.heard
            .retain(|h| !same(&h.meant, name) && !same(&h.heard, name));
        self.suggested.retain(|s| !same(s, name));
        before != (self.names.len(), self.heard.len(), self.suggested.len())
    }

    /// Offers `name` for approval unless it's approved, offered or turned down already.
    pub fn suggest(&mut self, name: &str) -> bool {
        let name = clean(name);
        if name.is_empty()
            || self
                .names
                .iter()
                .chain(&self.suggested)
                .chain(&self.dismissed)
                .any(|n| same(n, &name))
        {
            return false;
        }
        self.suggested.push(name);
        true
    }

    pub fn dismiss(&mut self, name: &str) {
        let name = clean(name);
        self.suggested.retain(|s| !same(s, &name));
        if !self.dismissed.iter().any(|d| same(d, &name)) {
            self.dismissed.push(name);
        }
    }

    /// Remembers that `heard` was said where `meant` was meant.
    pub fn hear(&mut self, heard: &str, meant: &str) -> bool {
        let heard = norm_phrase(heard);
        let meant = clean(meant);
        if heard.is_empty() || meant.is_empty() || heard == norm_phrase(&meant) {
            return false;
        }
        if let Some(rule) = self.heard.iter_mut().find(|h| h.heard == heard) {
            let changed = rule.meant != meant;
            rule.meant = meant;
            return changed;
        }
        self.heard.push(Heard { heard, meant });
        true
    }

    /// The spellings engines should know: every name, and every phrase meant for a heard one.
    pub fn spellings(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in self.names.iter().chain(self.heard.iter().map(|h| &h.meant)) {
            if !out.iter().any(|o| o == name) {
                out.push(name.clone());
            }
        }
        out
    }

    /// Writes `spellings` one per line for `scrawl-helper --vocabulary`, or `None` when there
    /// are none.
    pub fn spellings_file(&self) -> Option<tempfile_path::TempFile> {
        let spellings = self.spellings();
        if spellings.is_empty() {
            return None;
        }
        tempfile_path::TempFile::write("scrawl-vocabulary", &spellings.join("\n")).ok()
    }
}

/// A file in the temp dir removed when dropped.
pub mod tempfile_path {
    use std::path::{Path, PathBuf};

    pub struct TempFile(PathBuf);

    impl TempFile {
        pub fn write(stem: &str, text: &str) -> std::io::Result<Self> {
            let path = std::env::temp_dir().join(format!(
                "{stem}-{}-{}.txt",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::write(&path, text)?;
            Ok(Self(path))
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

fn clean(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim()) || a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A word without the punctuation around it, lower case ("Okay," → "okay"; "don't" stays).
fn norm(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn norm_phrase(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .map(norm)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Letters and digits only, lower case: what a phrase spells.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The lower-case words of the system word list (`/usr/share/dict/words`): everyday words, which
/// guesswork never changes. `None` where there's no list, and then names are only fixed when the
/// letters match exactly.
fn everyday() -> Option<&'static HashSet<String>> {
    static WORDS: OnceLock<Option<HashSet<String>>> = OnceLock::new();
    WORDS
        .get_or_init(|| {
            let text = std::fs::read_to_string("/usr/share/dict/words").ok()?;
            Some(
                text.lines()
                    .filter(|w| w.chars().next().is_some_and(char::is_lowercase))
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .as_ref()
}

/// Everyday words newer than the system's word list (Webster's 2nd, 1934).
const MODERN: &[&str] = &[
    "app",
    "apps",
    "boyfriend",
    "girlfriend",
    "fridge",
    "email",
    "online",
    "offline",
    "website",
    "login",
    "logout",
    "signup",
    "laptop",
    "smartphone",
    "okay",
    "wifi",
    "internet",
    "download",
    "upload",
    "screenshot",
    "dashboard",
    "username",
    "inbox",
    "homepage",
    "checkout",
    "sidebar",
    "toolbar",
    "popup",
    "dropdown",
    "checkbox",
    "tooltip",
    "chatbot",
    "podcast",
    "blog",
    "selfie",
    "emoji",
    "hashtag",
    "livestream",
    "playlist",
    "startup",
    "workflow",
    "feedback",
    "backend",
    "frontend",
    "database",
    "software",
    "hardware",
    "keyboard",
    "touchscreen",
    "timestamp",
    "subscription",
    "microwave",
    "barcode",
    "unsubscribe",
    "refund",
    "default",
    "settings",
];

fn is_everyday(word: &str, words: &HashSet<String>) -> bool {
    let word = norm(word);
    if word.is_empty() || words.contains(&word) || MODERN.contains(&word.as_str()) {
        return true;
    }
    let known = |stem: &str| words.contains(stem) || MODERN.contains(&stem);
    // Plurals, possessives and simple endings of everyday words.
    let stems = [
        word.strip_suffix("'s"),
        word.strip_suffix("s"),
        word.strip_suffix("es"),
        word.strip_suffix("ed"),
        word.strip_suffix("ing"),
        word.strip_suffix("ly"),
        word.strip_suffix("d"),
    ];
    if stems.into_iter().flatten().any(known) {
        return true;
    }
    // pricing → price, cities → city, running → run.
    let restored = [
        ("ing", "e"),
        ("ed", "e"),
        ("ies", "y"),
        ("ied", "y"),
        ("er", "e"),
    ];
    if restored.iter().any(|(end, put)| {
        word.strip_suffix(end)
            .is_some_and(|stem| known(&format!("{stem}{put}")))
    }) {
        return true;
    }
    ["ing", "ed", "er"].iter().any(|end| {
        word.strip_suffix(end).is_some_and(|stem| {
            let mut chars = stem.chars().rev();
            matches!((chars.next(), chars.next()), (Some(a), Some(b)) if a == b)
                && stem
                    .char_indices()
                    .last()
                    .is_some_and(|(cut, _)| known(&stem[..cut]))
        })
    })
}

/// Proper nouns the system's word list has (months, countries, common first names), lowercased:
/// any engine spells them, so they aren't suggested.
fn proper_nouns() -> Option<&'static HashSet<String>> {
    static WORDS: OnceLock<Option<HashSet<String>>> = OnceLock::new();
    WORDS
        .get_or_init(|| {
            let text = std::fs::read_to_string("/usr/share/dict/words").ok()?;
            Some(
                text.lines()
                    .filter(|w| w.chars().next().is_some_and(char::is_uppercase))
                    .map(str::to_lowercase)
                    .collect(),
            )
        })
        .as_ref()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let current = row[j + 1];
            row[j + 1] = if ca == cb {
                previous
            } else {
                1 + previous.min(row[j]).min(row[j + 1])
            };
            previous = current;
        }
    }
    row[b.len()]
}

fn similarity(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    1.0 - levenshtein(&a, &b) as f32 / longest as f32
}

/// How a spelling sounds, roughly: its first letter, then its consonants with alike ones merged
/// ("Keawloon" and "KeyWaloon" are both "kln").
fn skeleton(letters: &str) -> String {
    let text = letters
        .replace("sch", "sk")
        .replace("ph", "f")
        .replace("ck", "k")
        .replace("qu", "kw")
        .replace("dg", "j")
        .replace('x', "ks");
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        let mapped = match c {
            'c' if matches!(next, Some('e' | 'i' | 'y')) => 's',
            'c' | 'q' => 'k',
            'z' => 's',
            other => other,
        };
        if i > 0 && "aeiouywh".contains(mapped) {
            continue;
        }
        if out.ends_with(mapped) {
            continue;
        }
        out.push(mapped);
    }
    out
}

/// A replacement of `range` of a word list with `text`.
#[derive(Clone, Debug, PartialEq)]
struct Fix {
    range: Range<usize>,
    text: String,
}

/// The fixes for a list of words, left to right and never overlapping.
fn fixes(words: &[&str], vocabulary: &Vocabulary) -> Vec<Fix> {
    let common = everyday();
    let heard: Vec<(Vec<&str>, &str)> = vocabulary
        .heard
        .iter()
        .map(|h| (h.heard.split(' ').collect(), h.meant.as_str()))
        .collect();
    let names: Vec<(&str, String, String)> = vocabulary
        .names
        .iter()
        .map(|n| {
            let spelled = letters(n);
            let sound = skeleton(&spelled);
            (n.as_str(), spelled, sound)
        })
        .filter(|(_, spelled, _)| !spelled.is_empty())
        .collect();
    let normed: Vec<String> = words.iter().map(|w| norm(w)).collect();
    let mut out = Vec::new();
    let mut i = 0;
    'words: while i < words.len() {
        // What was heard for a name, longest first.
        for (phrase, meant) in &heard {
            let end = i + phrase.len();
            if end <= words.len() && normed[i..end].iter().zip(phrase).all(|(a, b)| a == b) {
                out.push(Fix {
                    range: i..end,
                    text: meant.to_string(),
                });
                i = end;
                continue 'words;
            }
        }
        // A name, spelled out or close to it.
        let mut best: Option<(f32, usize, &str)> = None;
        for size in 1..=WINDOW.min(words.len() - i) {
            let window = &words[i..i + size];
            let joined = window.join(" ");
            let spelled = letters(&joined);
            if spelled.is_empty() {
                break;
            }
            for (name, name_letters, name_sound) in &names {
                let score = if &spelled == name_letters {
                    let exact = window.len() == 1 && norm(window[0]) == norm(name) && {
                        let core = window[0].trim_matches(|c: char| !c.is_alphanumeric());
                        core == *name || common.is_none_or(|common| is_everyday(window[0], common))
                    };
                    if exact { continue } else { 1.0 }
                } else {
                    // Guesswork: only where some word isn't an everyday one.
                    let Some(common) = common else { continue };
                    if name_letters.chars().count() < 5
                        || spelled.chars().count() < 4
                        || window.iter().all(|w| is_everyday(w, common))
                        || window.iter().any(|w| norm(w) == name.to_lowercase())
                    {
                        continue;
                    }
                    let alike = similarity(&spelled, name_letters);
                    let sounds = skeleton(&spelled) == *name_sound;
                    if alike >= 0.75 || (sounds && alike >= 0.6) {
                        alike
                    } else {
                        continue;
                    }
                };
                if best.is_none_or(|(s, n, _)| score > s || (score == s && size < n)) {
                    best = Some((score, size, name));
                }
            }
        }
        if let Some((_, size, name)) = best {
            out.push(Fix {
                range: i..i + size,
                text: name.to_string(),
            });
            i += size;
        } else {
            i += 1;
        }
    }
    out
}

/// `text` in place of `words`, keeping the punctuation before the first and after the last.
fn dress(words: &[&str], text: &str) -> String {
    let first = words.first().copied().unwrap_or("");
    let last = words.last().copied().unwrap_or("");
    let lead: String = first.chars().take_while(|c| !c.is_alphanumeric()).collect();
    let trail: String = {
        let mut t: Vec<char> = last
            .chars()
            .rev()
            .take_while(|c| !c.is_alphanumeric())
            .collect();
        t.reverse();
        t.into_iter().collect()
    };
    format!("{lead}{text}{trail}")
}

fn fix_line(line: &str, vocabulary: &Vocabulary) -> (String, usize) {
    let words: Vec<&str> = line.split_whitespace().collect();
    let fixes = fixes(&words, vocabulary);
    if fixes.is_empty() {
        return (line.to_owned(), 0);
    }
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    for fix in &fixes {
        out.extend(words[at..fix.range.start].iter().map(|w| w.to_string()));
        out.push(dress(&words[fix.range.clone()], &fix.text));
        at = fix.range.end;
    }
    out.extend(words[at..].iter().map(|w| w.to_string()));
    (out.join(" "), fixes.len())
}

/// Puts the vocabulary through a transcript: its words (a fixed run of them becomes the new
/// words, sharing their time), each segment's text and the whole text. Returns how many fixes
/// the words (or, without words, the segments) took.
pub fn correct(transcript: &mut TranscriptData, vocabulary: &Vocabulary) -> usize {
    if vocabulary.is_empty() {
        return 0;
    }
    let joined_before = transcript
        .segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let text_follows_segments = transcript.text == joined_before;
    let count;
    let mut segment_count = 0;
    for segment in &mut transcript.segments {
        let (text, n) = fix_line(&segment.text, vocabulary);
        segment.text = text;
        segment_count += n;
    }
    if !transcript.words.is_empty() {
        let texts: Vec<String> = transcript.words.iter().map(|w| w.text.clone()).collect();
        // Words can hold more than one word ("Okay, so."), so fixes are found over their pieces.
        let mut pieces: Vec<(&str, usize)> = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            for piece in text.split_whitespace() {
                pieces.push((piece, index));
            }
        }
        let flat: Vec<&str> = pieces.iter().map(|(p, _)| *p).collect();
        let found = fixes(&flat, vocabulary);
        if !found.is_empty() {
            let mut words: Vec<WordTiming> = Vec::new();
            let mut at = 0;
            let emit_pieces = |range: Range<usize>, words: &mut Vec<WordTiming>| {
                // Pieces outside fixes keep their own word (rebuilt from its pieces).
                let mut i = range.start;
                while i < range.end {
                    let index = pieces[i].1;
                    let mut j = i;
                    while j < range.end && pieces[j].1 == index {
                        j += 1;
                    }
                    let source = &transcript.words[index];
                    words.push(WordTiming {
                        t0: source.t0,
                        t1: source.t1,
                        text: flat[i..j].join(" "),
                    });
                    i = j;
                }
            };
            for fix in &found {
                emit_pieces(at..fix.range.start, &mut words);
                let first = &transcript.words[pieces[fix.range.start].1];
                let last = &transcript.words[pieces[fix.range.end - 1].1];
                words.push(WordTiming {
                    t0: first.t0,
                    t1: last.t1.max(first.t0),
                    text: dress(&flat[fix.range.clone()], &fix.text),
                });
                at = fix.range.end;
            }
            emit_pieces(at..flat.len(), &mut words);
            transcript.words = words;
        }
        count = found.len();
    } else {
        count = segment_count;
    }
    if text_follows_segments {
        transcript.text = transcript
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
    } else {
        transcript.text = fix_line(&transcript.text, vocabulary).0;
    }
    count
}

/// Words of the edited and original text paired up: equal words, and the runs between them.
#[derive(Clone, Debug, PartialEq)]
pub enum Pair {
    Same(usize, usize),
    /// Original words replaced by edited words (either may be empty).
    Changed(Range<usize>, Range<usize>),
}

/// Lines up `before` and `after` by their longest common run of words (compared without case or
/// punctuation).
pub fn align(before: &[&str], after: &[&str]) -> Vec<Pair> {
    let a: Vec<String> = before.iter().map(|w| norm(w)).collect();
    let b: Vec<String> = after.iter().map(|w| norm(w)).collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] && !a[i].is_empty() {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut from_i, mut from_j) = (0, 0);
    let flush = |pairs: &mut Vec<Pair>, fi: usize, i: usize, fj: usize, j: usize| {
        if fi < i || fj < j {
            pairs.push(Pair::Changed(fi..i, fj..j));
        }
    };
    while i < n && j < m {
        if a[i] == b[j] && !a[i].is_empty() && lcs[i][j] == lcs[i + 1][j + 1] + 1 {
            flush(&mut pairs, from_i, i, from_j, j);
            pairs.push(Pair::Same(i, j));
            i += 1;
            j += 1;
            from_i = i;
            from_j = j;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    flush(&mut pairs, from_i, n, from_j, m);
    pairs
}

/// Whether a word the user wrote is a name: it has a capital past its first letter
/// ("VoiceInk"), letters and digits, isn't an everyday word, or is capitalized away from a
/// sentence's start where the transcript had other letters.
fn name_like(word: &str, starts_sentence: bool, heard_other_letters: bool) -> bool {
    let core = word.trim_matches(|c: char| !c.is_alphanumeric());
    if core.chars().count() < 2 || !core.chars().any(char::is_alphabetic) {
        return false;
    }
    if core.chars().skip(1).any(char::is_uppercase)
        || (core.chars().any(|c| c.is_ascii_digit()) && core.chars().any(char::is_alphabetic))
    {
        return true;
    }
    let capital = core.chars().next().is_some_and(char::is_uppercase);
    match everyday() {
        Some(common) if is_everyday(core, common) => {
            capital && !starts_sentence && heard_other_letters
        }
        Some(_) => true,
        // Without a word list, only capitals say it's a name.
        None => capital && !starts_sentence,
    }
}

/// What a fix taught: heard pairs to remember and names to approve. Only changes that write a
/// name are learned; fixing "their" to "there" just fixes that transcript.
pub fn learn(before: &[&str], after: &[&str], vocabulary: &mut Vocabulary) -> Vec<String> {
    let mut learned = Vec::new();
    for pair in align(before, after) {
        let Pair::Changed(was, now) = pair else {
            continue;
        };
        if was.is_empty() || now.is_empty() || was.len() > MOST_WORDS || now.len() > MOST_WORDS {
            continue;
        }
        let heard = before[was.clone()].join(" ");
        let meant_words = &after[now.clone()];
        let other_letters = letters(&heard) != letters(&meant_words.join(" "));
        let names: Vec<&str> = meant_words
            .iter()
            .enumerate()
            .filter(|(k, word)| {
                let index = now.start + k;
                let starts = index == 0
                    || after[index - 1]
                        .trim_end()
                        .ends_with(|c| matches!(c, '.' | '?' | '!'));
                name_like(word, starts, other_letters)
            })
            .map(|(_, word)| *word)
            .collect();
        if names.is_empty() {
            continue;
        }
        let meant = meant_words
            .iter()
            .map(|w| w.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let meant = meant
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_owned();
        // A phrase of names ("Claude Code") is one name; else each name word on its own.
        if names.len() == meant_words.len() && meant_words.len() > 1 {
            vocabulary.add(&meant);
            learned.push(meant.clone());
        } else {
            for name in &names {
                let name = name.trim_matches(|c: char| !c.is_alphanumeric());
                vocabulary.add(name);
                learned.push(name.to_owned());
            }
        }
        // An everyday word on its own ("scroll") is said for itself far more often than for the
        // name, so it is never a heard pair; the name, approved, still steers the engines.
        let everyday_alone = was.len() == 1
            && everyday().is_some_and(|common| is_everyday(before[was.start], common));
        if (other_letters || was.len() != now.len()) && !everyday_alone {
            vocabulary.hear(&heard, &meant);
        }
    }
    learned
}

/// Suggests the names on screen: words that aren't everyday English or a dictionary proper
/// noun, from the recorded app and window title, or an iPhone recording's app (never the phone's
/// own name). A lowercase word counts only when it stands alone in the title (`aaomm: stock…`).
pub fn suggest_from_screen(
    bundle: &crate::model::ScrawlBundle,
    vocabulary: &mut Vocabulary,
) -> bool {
    let (Some(common), Some(proper)) = (everyday(), proper_nouns()) else {
        return false;
    };
    let before = vocabulary.suggested.clone();
    let target = &bundle.target;
    let phone = bundle.device.as_ref().map(|device| device.name.as_str());
    let app = (target.mode != crate::model::CaptureMode::Device)
        .then_some(target.app.as_deref())
        .flatten()
        .filter(|app| Some(*app) != phone);
    let device_app = bundle
        .device
        .as_ref()
        .and_then(|device| device.app.as_deref());
    for text in [app, target.window_title.as_deref(), device_app]
        .into_iter()
        .flatten()
    {
        for (word, alone) in screen_words(text) {
            let lowercase = word.chars().all(char::is_lowercase);
            if (alone || !lowercase)
                && !is_everyday(word, common)
                && !proper.contains(&word.to_lowercase())
                && !phone.is_some_and(|phone| phone.contains(word))
            {
                vocabulary.suggest(word);
            }
        }
    }
    let extra = vocabulary.suggested.len().saturating_sub(MOST_SUGGESTED);
    vocabulary.suggested.drain(..extra);
    vocabulary.suggested != before
}

/// Words of four or more letters that could be names, without a trailing possessive, each with
/// whether it is a part of the title on its own (between ` · `, `: `, ` — `, ` | `…). A word cut
/// off with "…" is skipped.
fn screen_words(text: &str) -> Vec<(&str, bool)> {
    let mut words = Vec::new();
    for part in text.split([':', '·', '—', '–', '|']) {
        let part = part.trim();
        let alone = !part.contains(char::is_whitespace);
        for word in part.split(|c: char| c.is_whitespace() || "-/()[]\"".contains(c)) {
            if word.ends_with('…') || word.ends_with("...") {
                continue;
            }
            let core = word.trim_matches(|c: char| !c.is_alphanumeric());
            let core = core
                .strip_suffix("’s")
                .or(core.strip_suffix("'s"))
                .unwrap_or(core);
            if core.chars().count() >= 4 && core.chars().all(char::is_alphabetic) {
                words.push((core, alone));
            }
        }
    }
    words
}

/// Rebuilds a transcript from the user's edit of its words: words that stayed keep their time,
/// replaced runs share the time of what they replace, and each segment keeps its time with the
/// words that fall in it.
pub fn edited(transcript: &TranscriptData, after: &str) -> TranscriptData {
    let before = timed_words(transcript);
    let before_text: Vec<&str> = before.iter().map(|w| w.text.as_str()).collect();
    let after_words: Vec<&str> = after.split_whitespace().collect();
    let mut words: Vec<WordTiming> = Vec::new();
    for pair in align(&before_text, &after_words) {
        match pair {
            Pair::Same(i, j) => words.push(WordTiming {
                t0: before[i].t0,
                t1: before[i].t1,
                text: after_words[j].to_owned(),
            }),
            Pair::Changed(was, now) if !now.is_empty() => {
                let (t0, t1) = if was.is_empty() {
                    let t = words
                        .last()
                        .map(|w| w.t1)
                        .unwrap_or_else(|| before.get(was.start).map(|w| w.t0).unwrap_or_default());
                    (t, t)
                } else {
                    (before[was.start].t0, before[was.end - 1].t1)
                };
                let n = now.len() as u64;
                for (k, word) in after_words[now].iter().enumerate() {
                    let k = k as u64;
                    words.push(WordTiming {
                        t0: t0 + (t1 - t0) * k / n,
                        t1: t0 + (t1 - t0) * (k + 1) / n,
                        text: (*word).to_owned(),
                    });
                }
            }
            Pair::Changed(..) => {}
        }
    }
    // Each word goes to the last segment starting at or before it.
    let mut segments: Vec<TranscriptSegment> = if transcript.segments.is_empty() {
        vec![TranscriptSegment {
            t0: words.first().map(|w| w.t0).unwrap_or_default(),
            t1: words.last().map(|w| w.t1).unwrap_or_default(),
            text: String::new(),
        }]
    } else {
        transcript
            .segments
            .iter()
            .map(|s| TranscriptSegment {
                t0: s.t0,
                t1: s.t1,
                text: String::new(),
            })
            .collect()
    };
    for word in &words {
        let index = segments.iter().rposition(|s| s.t0 <= word.t0).unwrap_or(0);
        let segment = &mut segments[index];
        if !segment.text.is_empty() {
            segment.text.push(' ');
        }
        segment.text.push_str(&word.text);
        segment.t1 = segment.t1.max(word.t1);
    }
    segments.retain(|s| !s.text.is_empty());
    TranscriptData {
        source: transcript.source.clone(),
        model: transcript.model.clone(),
        text: after_words.join(" "),
        segments,
        words: if transcript.words.is_empty() {
            Vec::new()
        } else {
            words
        },
        estimated: transcript.estimated,
        missing: None,
    }
}

/// The transcript's words one by one with times: its timed words split on spaces, or without
/// them each segment's words spread over the segment.
pub fn timed_words(transcript: &TranscriptData) -> Vec<WordTiming> {
    let mut out = Vec::new();
    if !transcript.words.is_empty() {
        for word in &transcript.words {
            let parts: Vec<&str> = word.text.split_whitespace().collect();
            let n = parts.len().max(1) as u64;
            for (k, part) in parts.iter().enumerate() {
                let k = k as u64;
                out.push(WordTiming {
                    t0: word.t0 + (word.t1.saturating_sub(word.t0)) * k / n,
                    t1: word.t0 + (word.t1.saturating_sub(word.t0)) * (k + 1) / n,
                    text: (*part).to_owned(),
                });
            }
        }
        return out;
    }
    let segments: Vec<TranscriptSegment> = if transcript.segments.is_empty() {
        vec![TranscriptSegment {
            t0: 0,
            t1: 0,
            text: transcript.text.clone(),
        }]
    } else {
        transcript.segments.clone()
    };
    for segment in segments {
        let parts: Vec<&str> = segment.text.split_whitespace().collect();
        let n = parts.len().max(1) as u64;
        let span = segment.t1.saturating_sub(segment.t0);
        for (k, part) in parts.iter().enumerate() {
            let k = k as u64;
            out.push(WordTiming {
                t0: segment.t0 + span * k / n,
                t1: segment.t0 + span * (k + 1) / n,
                text: (*part).to_owned(),
            });
        }
    }
    out
}

/// The text Improve Transcript shows: the words as said.
pub fn editable_text(transcript: &TranscriptData) -> String {
    timed_words(transcript)
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_names_on_screen_but_not_the_phone() {
        let mut bundle: crate::model::ScrawlBundle = serde_json::from_value(serde_json::json!({
            "version": 1, "id": "t", "createdAtMs": 0, "durationMs": 1_000,
            "target": {"mode": "device", "displayId": 0, "app": "Tobias Goulden Schultz’s iPhone",
                "frame": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0, "scale": 1.0}},
            "device": {"name": "Tobias Goulden Schultz’s iPhone", "capture": "scrawlkit",
                "width": 10, "height": 10, "app": "Keawloon"},
            "transcript": {"source": "test", "text": "", "segments": []},
            "strokes": [], "marks": [], "events": [], "keyframes": [], "contactSheet": "c.png"
        }))
        .unwrap();
        let mut vocabulary = Vocabulary::default();
        if everyday().is_none() {
            return;
        }
        assert!(suggest_from_screen(&bundle, &mut vocabulary));
        assert_eq!(vocabulary.suggested, ["Keawloon"]);
        bundle.target.mode = crate::model::CaptureMode::Window;
        bundle.device = None;
        bundle.target.app = Some("Ghostty".into());
        bundle.target.window_title = Some("FluidAudio — Models (Window) · aaomm · Keawlo…".into());
        suggest_from_screen(&bundle, &mut vocabulary);
        assert_eq!(
            vocabulary.suggested,
            ["Keawloon", "Ghostty", "FluidAudio", "aaomm"]
        );
        // Months, everyday words the 1934 list lacks, and lowercase words inside a sentence aren't.
        bundle.target.window_title =
            Some("Pricing: TV, fridge and boyfriend · Thai cooking for November".into());
        assert!(!suggest_from_screen(&bundle, &mut vocabulary));
    }

    fn vocab(names: &[&str]) -> Vocabulary {
        Vocabulary {
            names: names.iter().map(|n| n.to_string()).collect(),
            ..Default::default()
        }
    }

    fn fixed(line: &str, vocabulary: &Vocabulary) -> String {
        fix_line(line, vocabulary).0
    }

    fn transcript(words: &[(u64, u64, &str)]) -> TranscriptData {
        let words: Vec<WordTiming> = words
            .iter()
            .map(|&(t0, t1, text)| WordTiming {
                t0,
                t1,
                text: text.into(),
            })
            .collect();
        let text = words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        TranscriptData {
            source: "parakeet".into(),
            text: text.clone(),
            segments: vec![TranscriptSegment {
                t0: words.first().map(|w| w.t0).unwrap_or(0),
                t1: words.last().map(|w| w.t1).unwrap_or(0),
                text,
            }],
            words,
            ..Default::default()
        }
    }

    #[test]
    fn names_spelled_with_wrong_spaces_or_case_are_joined() {
        let v = vocab(&["FluidAudio", "VoiceInk", "Keawloon"]);
        assert_eq!(
            fixed("use Parakeet from Fluid Audio, like Voice Ink does.", &v),
            "use Parakeet from FluidAudio, like VoiceInk does."
        );
        assert_eq!(fixed("open keawloon now", &v), "open Keawloon now");
    }

    #[test]
    fn close_spellings_of_a_name_are_fixed_but_everyday_words_never_guessed() {
        if everyday().is_none() {
            return;
        }
        let v = vocab(&["Keawloon", "Setyang", "Scrawl"]);
        assert_eq!(
            fixed("Open KeyWaloon and the Setayang app.", &v),
            "Open Keawloon and the Setyang app."
        );
        // Every word everyday: only a heard pair (learned from a fix) changes these.
        assert_eq!(fixed("Open Key Walloon", &v), "Open Key Walloon");
        // "scroll" is an everyday word: only a heard pair may change it.
        assert_eq!(fixed("then scroll down", &v), "then scroll down");
        assert_eq!(
            fixed("send it through Scrawl", &v),
            "send it through Scrawl"
        );
    }

    #[test]
    fn heard_pairs_win_and_keep_punctuation() {
        let mut v = vocab(&["Scrawl"]);
        v.hear("through scroll", "through Scrawl");
        assert_eq!(
            fixed("send it through scroll. Then scroll down.", &v),
            "send it through Scrawl. Then scroll down."
        );
    }

    #[test]
    fn correcting_merges_word_times_and_rebuilds_the_text() {
        let v = vocab(&["FluidAudio"]);
        let mut t = transcript(&[
            (0, 200, "from"),
            (200, 500, "Fluid"),
            (500, 900, "Audio."),
            (1000, 1200, "Done"),
        ]);
        assert_eq!(correct(&mut t, &v), 1);
        assert_eq!(t.text, "from FluidAudio. Done");
        assert_eq!(t.segments[0].text, "from FluidAudio. Done");
        assert_eq!(
            t.words[1],
            WordTiming {
                t0: 200,
                t1: 900,
                text: "FluidAudio.".into()
            }
        );
        assert_eq!(t.words.len(), 3);
    }

    #[test]
    fn an_empty_vocabulary_changes_nothing() {
        let mut t = transcript(&[(0, 100, "fluid"), (100, 200, "audio")]);
        let before = t.clone();
        assert_eq!(correct(&mut t, &Vocabulary::default()), 0);
        assert_eq!(t, before);
    }

    #[test]
    fn learning_keeps_names_and_what_was_heard_but_not_everyday_fixes() {
        let mut v = Vocabulary::default();
        let before: Vec<&str> = "open key walloon then their app and send through scroll"
            .split(' ')
            .collect();
        let after: Vec<&str> = "open Keawloon then there app and send through Scrawl"
            .split(' ')
            .collect();
        let learned = learn(&before, &after, &mut v);
        assert!(learned.contains(&"Keawloon".to_owned()), "{learned:?}");
        assert!(v.names.contains(&"Keawloon".to_owned()));
        assert!(!v.names.iter().any(|n| n == "there"));
        assert!(v.heard.contains(&Heard {
            heard: "key walloon".into(),
            meant: "Keawloon".into()
        }));
        if everyday().is_some() {
            assert!(v.names.contains(&"Scrawl".to_owned()));
            // An everyday word alone is never a heard pair.
            assert!(!v.heard.iter().any(|h| h.heard == "scroll"), "{v:?}");
        }
        // What it learned fixes the next transcript, and "scroll" stays a word.
        assert_eq!(
            fixed("Open key walloon, then scroll down.", &v),
            "Open Keawloon, then scroll down."
        );
    }

    #[test]
    fn a_capital_at_a_sentence_start_is_not_a_name() {
        let mut v = Vocabulary::default();
        learn(&["ok.", "their", "app"], &["ok.", "There", "app"], &mut v);
        assert!(v.names.is_empty() && v.heard.is_empty(), "{v:?}");
    }

    #[test]
    fn editing_keeps_times_of_kept_words_and_shares_replaced_ones() {
        let t = transcript(&[
            (0, 100, "open"),
            (100, 300, "key"),
            (300, 500, "walloon"),
            (600, 700, "now."),
        ]);
        let e = edited(&t, "Open Keawloon right now.");
        assert_eq!(e.text, "Open Keawloon right now.");
        assert_eq!(
            e.words,
            vec![
                WordTiming {
                    t0: 0,
                    t1: 100,
                    text: "Open".into()
                },
                WordTiming {
                    t0: 100,
                    t1: 300,
                    text: "Keawloon".into()
                },
                WordTiming {
                    t0: 300,
                    t1: 500,
                    text: "right".into()
                },
                WordTiming {
                    t0: 600,
                    t1: 700,
                    text: "now.".into()
                },
            ]
        );
        assert_eq!(e.segments.len(), 1);
        assert_eq!(e.segments[0].text, "Open Keawloon right now.");
    }

    #[test]
    fn suggestions_skip_approved_and_dismissed_names() {
        let mut v = vocab(&["Keawloon"]);
        assert!(!v.suggest("keawloon"));
        assert!(v.suggest("Setyang"));
        assert!(!v.suggest("Setyang"));
        v.dismiss("Setyang");
        assert!(v.suggested.is_empty());
        assert!(!v.suggest("Setyang"));
        assert!(v.add("Setyang"));
        assert!(v.dismissed.is_empty());
        assert!(v.remove("setyang"));
        assert_eq!(v.names, vec!["Keawloon".to_owned()]);
    }

    #[test]
    fn the_file_round_trips_and_a_bad_one_is_empty() {
        let dir = std::env::temp_dir().join(format!("scrawl-vocab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let mut v = vocab(&["Keawloon"]);
        v.hear("key walloon", "Keawloon");
        v.save_to(&path).unwrap();
        assert_eq!(Vocabulary::load_from(&path), v);
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(Vocabulary::load_from(&path), Vocabulary::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skeletons_hear_alike_spellings_alike() {
        assert_eq!(skeleton("keawloon"), skeleton("keywaloon"));
        assert_eq!(skeleton("setyang"), skeleton("setiang"));
        assert_ne!(skeleton("keawloon"), skeleton("setyang"));
    }
}
