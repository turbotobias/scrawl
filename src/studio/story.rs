//! A story cut from a recording (Studio's Create story). Its moments come from everything that
//! was recorded: the words, the ink, the clicks, the marks and where the screen moves. The quiet
//! between moments is cut and the busy stretches are sped through. The cut has the video
//! template's shape: a steady line, one break and a landing that holds. The break is the
//! largest change, and it gets the strongest devices: the camera's punch in, the only zooms
//! and the music's drop.
//!
//! Everything stays in the order it happened, because a screen recording explains itself in
//! order. Times are on the video clock unless a name says story time.

use serde::{Deserialize, Serialize};

use crate::model::{InteractionEvent, KeyframeReason, ScrawlBundle};

/// A piece of the video in the story: `from_ms..to_ms` (video clock) played over `length_ms`.
/// When `length_ms` matches the span it plays in real time and its sound is kept. When it is
/// shorter the piece is sped through without sound. When `from == to` that frame is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub from_ms: u64,
    pub to_ms: u64,
    pub length_ms: u64,
}

impl Segment {
    fn span(&self) -> u64 {
        self.to_ms.saturating_sub(self.from_ms)
    }

    /// Times faster than real time (0 for a held frame).
    pub fn speed(&self) -> f64 {
        self.span() as f64 / self.length_ms.max(1) as f64
    }

    /// Played in real time, so its sound plays too.
    pub fn voiced(&self) -> bool {
        self.span() > 0 && self.length_ms.abs_diff(self.span()) <= 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BeatKind {
    /// The first moment: what this is about.
    Open,
    /// The steady stretch the viewer learns to predict.
    Line,
    /// The largest change.
    Break,
    /// The rest after it, ending on a hold.
    Landing,
}

/// One part of the story's shape, in story time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub kind: BeatKind,
    pub from_ms: u64,
    pub to_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Story {
    pub segments: Vec<Segment>,
    pub beats: Vec<Beat>,
    /// The break on the video clock. Only the zooms inside it are kept.
    pub break_video: [u64; 2],
}

/// How long the last frame is held at the end.
const LANDING_HOLD_MS: u64 = 1_500;

impl Story {
    pub fn length_ms(&self) -> u64 {
        self.segments.iter().map(|s| s.length_ms).sum()
    }

    pub fn beat(&self, kind: BeatKind) -> Option<Beat> {
        self.beats.iter().copied().find(|b| b.kind == kind)
    }

    /// The video time shown at story time `t`.
    pub fn to_video(&self, t: f64) -> f64 {
        let mut at = 0.0;
        for s in &self.segments {
            let length = s.length_ms as f64;
            if t < at + length {
                let f = ((t - at) / length.max(1.0)).clamp(0.0, 1.0);
                return s.from_ms as f64 + f * s.span() as f64;
            }
            at += length;
        }
        self.segments.last().map_or(t, |s| s.to_ms as f64)
    }

    /// When video time `v` is shown in the story, if it is (a cut leaves it out).
    pub fn to_story(&self, v: f64) -> Option<f64> {
        let mut at = 0.0;
        for s in &self.segments {
            let (from, to) = (s.from_ms as f64, s.to_ms as f64);
            if s.span() > 0 && v >= from && v <= to {
                return Some(at + (v - from) / s.span() as f64 * s.length_ms as f64);
            }
            at += s.length_ms as f64;
        }
        None
    }

    /// Story time for video time `v`: where it is shown, or the next thing shown after a cut.
    pub fn to_story_near(&self, v: f64) -> f64 {
        if let Some(t) = self.to_story(v) {
            return t;
        }
        let mut at = 0.0;
        for s in &self.segments {
            if s.from_ms as f64 >= v {
                return at;
            }
            at += s.length_ms as f64;
        }
        at
    }

    /// The video's pieces in story order as rows `[from, to, length]`, for the helper.
    pub fn rows(&self) -> Vec<[u64; 3]> {
        self.segments
            .iter()
            .map(|s| [s.from_ms, s.to_ms, s.length_ms])
            .collect()
    }

    /// The pieces played in real time as `[from, to, story time]`, for cutting the voice.
    pub fn voiced(&self) -> Vec<[u64; 3]> {
        let mut at = 0;
        let mut out = Vec::new();
        for s in &self.segments {
            if s.voiced() {
                out.push([s.from_ms, s.to_ms, at]);
            }
            at += s.length_ms;
        }
        out
    }

    /// How the story moves the 3D camera at story time `t`: `[distance ×, turn °, lift °]`. The
    /// line is a steady push in from the scene's framing that the viewer can predict. The break
    /// cuts to a close, low angle and creeps closer. The landing eases back out and holds still.
    pub fn camera_shape(&self, t: f64) -> [f32; 3] {
        let length = self.length_ms().max(1) as f64;
        let Some(brk) = self.beat(BeatKind::Break) else {
            let u = (t / length).clamp(0.0, 1.0) as f32;
            return [1.0 + 0.2 * (1.0 - smooth(u)), -5.0 * (1.0 - u), 0.0];
        };
        let (b0, b1) = (brk.from_ms as f64, brk.to_ms as f64);
        // Where the break leaves the camera, and where the landing settles. The line starts at
        // the scene's own framing and ends clearly closer, so the screen reads more and more and
        // the push is one a viewer learns to expect.
        let close = |u: f32| [0.56 - 0.05 * smooth(u), 14.0 + 3.0 * u, -3.0];
        let wide = [1.02_f32, 5.0, 2.0];
        if t < b0 {
            let u = (t / b0.max(1.0)).clamp(0.0, 1.0) as f32;
            return [1.0 - 0.16 * smooth(u), -6.0 * (1.0 - smooth(u)), 0.0];
        }
        if t < b1 {
            let u = ((t - b0) / (b1 - b0).max(1.0)) as f32;
            return close(u);
        }
        let from = close(1.0);
        let u = ((t - b1) / 1_600.0).clamp(0.0, 1.0) as f32;
        let e = smooth(u);
        [
            from[0] + (wide[0] - from[0]) * e,
            from[1] + (wide[1] - from[1]) * e,
            from[2] + (wide[2] - from[2]) * e,
        ]
    }
}

fn smooth(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
}

/// What a story is made from, on the video clock.
#[derive(Clone, Debug, Default)]
pub struct Input {
    /// The part of the video it may use.
    pub start_ms: u64,
    pub end_ms: u64,
    /// Where someone speaks.
    pub speech: Vec<(u64, u64)>,
    /// Ink: start, end.
    pub strokes: Vec<(u64, u64)>,
    /// Clicks, drags, keys and scrolls.
    pub events: Vec<u64>,
    /// Marks and scene changes: time and weight (a scene change 1, a mark 0.7).
    pub marks: Vec<(u64, f32)>,
    /// How much the screen changes, sampled: time and mean difference (0–1).
    pub motion: Vec<(u64, f32)>,
    /// The longest the story should run.
    pub budget_ms: u64,
}

/// The default length budget: about half the recording, from 15 s up to a minute.
pub fn budget(span_ms: u64) -> u64 {
    (span_ms / 2).clamp(15_000, 60_000).min(span_ms)
}

/// What a story is made from: a capture's words, ink, input and marks, with `motion` sampled
/// from its video (`helper::motion`), within `start..end`.
pub fn gather(
    bundle: &ScrawlBundle,
    motion: Vec<(u64, f32)>,
    (start_ms, end_ms): (u64, u64),
) -> Input {
    let offset = bundle.video_offset_ms;
    let video = |t: u64| t.checked_sub(offset);
    let speech = bundle
        .transcript
        .segments
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .filter_map(|s| Some((s.t0.saturating_sub(offset), video(s.t1)?)))
        .collect();
    let strokes = bundle
        .strokes
        .iter()
        .filter_map(|s| Some((video(s.t0)?, video(s.t1.max(s.t0))?)))
        .collect();
    let events = bundle
        .events
        .iter()
        .filter_map(|e| match e {
            InteractionEvent::Click { t, .. }
            | InteractionEvent::Drag { t, .. }
            | InteractionEvent::Key { t, .. }
            | InteractionEvent::Scroll { t, .. } => video(*t),
            _ => None,
        })
        .collect();
    let marks = bundle
        .keyframes
        .iter()
        .filter_map(|k| {
            let weight = match k.reason {
                KeyframeReason::SceneChange => 1.0,
                KeyframeReason::Mark | KeyframeReason::Laser => 0.7,
                KeyframeReason::Click => 0.5,
                KeyframeReason::Speech | KeyframeReason::Initial => return None,
            };
            Some((video(k.t)?, weight))
        })
        .collect();
    Input {
        start_ms,
        end_ms,
        speech,
        strokes,
        events,
        marks,
        motion,
        budget_ms: budget(end_ms.saturating_sub(start_ms)),
    }
}

/// A story for a capture: what it recorded within `trim`, and how its screen moves (read from
/// `video` once, then kept in the caches folder).
pub fn create(
    video: &std::path::Path,
    duration_ms: u64,
    bundle: &ScrawlBundle,
    trim: Option<[u64; 2]>,
) -> Story {
    let range = trim.map_or((0, duration_ms), |[a, b]| (a, b.min(duration_ms)));
    make(&gather(bundle, motion(video), range))
}

/// `helper::motion` for `video`, cached by its path, size and time. Without it the story still
/// has the words, ink and marks.
pub fn motion(video: &std::path::Path) -> Vec<(u64, f32)> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(video).ok();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    video.hash(&mut hasher);
    meta.as_ref().map(std::fs::Metadata::len).hash(&mut hasher);
    meta.as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .hash(&mut hasher);
    let cache = std::env::var_os("HOME").map(|home| {
        std::path::PathBuf::from(home)
            .join("Library/Caches/scrawl/motion")
            .join(format!("{:016x}.json", hasher.finish()))
    });
    if let Some(samples) = cache
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        return samples;
    }
    match crate::helper::motion(video) {
        Ok(samples) => {
            if let Some(path) = &cache
                && let Some(dir) = path.parent()
                && std::fs::create_dir_all(dir).is_ok()
                && let Ok(bytes) = serde_json::to_vec(&samples)
            {
                let _ = std::fs::write(path, bytes);
            }
            samples
        }
        Err(error) => {
            crate::capture::scrawl_log(format!("Studio story: no motion read: {error:#}"));
            Vec::new()
        }
    }
}

impl Story {
    /// One line: how long, from what, and where the break is.
    pub fn summary(&self, video_ms: u64) -> String {
        let secs = |ms: u64| format!("{:.1} s", ms as f64 / 1_000.0);
        let clock = |ms: u64| format!("{}:{:02}", ms / 60_000, ms / 1_000 % 60);
        let real = self.segments.iter().filter(|s| s.voiced()).count();
        let sped = self
            .segments
            .iter()
            .filter(|s| s.span() > 0 && !s.voiced())
            .count();
        let fastest = self.segments.iter().map(Segment::speed).fold(0.0, f64::max);
        let mut line = format!(
            "Story: {} from {} · {real} in real time, {sped} sped through (up to {fastest:.0}×)",
            secs(self.length_ms()),
            secs(video_ms),
        );
        if let Some(brk) = self.beat(BeatKind::Break) {
            line.push_str(&format!(
                " · the break at {} (video {}–{})",
                secs(brk.from_ms),
                clock(self.break_video[0]),
                clock(self.break_video[1]),
            ));
        }
        line
    }
}

/// A stretch of the video worth showing in real time.
#[derive(Clone, Copy, Debug)]
struct Piece {
    from: u64,
    to: u64,
    /// What happens in it that a viewer sees change: ink, marks, input, cuts on screen.
    strength: f32,
    /// How much is said in it, in seconds.
    words: f32,
}

impl Piece {
    fn length(&self) -> u64 {
        self.to - self.from
    }

    fn worth(&self) -> f32 {
        (self.strength + self.words * 0.25) / (self.length().max(1) as f32 / 1_000.0)
    }
}

/// The screen moving in a sample: above twice the usual change (and a floor).
fn thresholds(motion: &[(u64, f32)]) -> (f32, f32) {
    let mut values: Vec<f32> = motion.iter().map(|m| m.1).collect();
    values.sort_by(f32::total_cmp);
    let median = values.get(values.len() / 2).copied().unwrap_or(0.0);
    let busy = (median * 2.0).max(0.004);
    let spike = (median * 6.0).max(0.03);
    (busy, spike)
}

/// Cuts a story from `input`.
pub fn make(input: &Input) -> Story {
    let (start, end) = (input.start_ms, input.end_ms.max(input.start_ms + 1));
    let inside = |t: u64| t >= start && t < end;
    let (busy_at, spike_at) = thresholds(&input.motion);

    // Sentences: words less than 1.2 s apart belong together.
    let mut speech: Vec<(u64, u64)> = input
        .speech
        .iter()
        .map(|&(a, b)| (a.max(start), b.min(end)))
        .filter(|(a, b)| b > a)
        .collect();
    speech.sort_unstable();
    let mut sentences: Vec<(u64, u64)> = Vec::new();
    for (a, b) in speech {
        match sentences.last_mut() {
            Some(last) if a <= last.1 + 1_200 => last.1 = last.1.max(b),
            _ => sentences.push((a, b)),
        }
    }

    // What a viewer sees happen, each with the time around it that shows it.
    let mut happenings: Vec<(u64, u64, f32)> = Vec::new();
    for &(a, b) in &input.strokes {
        happenings.push((a, b, 1.5));
    }
    for &t in &input.events {
        happenings.push((t, t, 0.8));
    }
    for &(t, w) in &input.marks {
        happenings.push((t, t, w * 3.0));
    }
    // A short burst of change is the screen switching: a moment. A long one (scrolling, a video
    // playing) is sped through, not shown in real time.
    let mut run: Option<(u64, u64, u64, f32)> = None;
    let mut bursts = |run: Option<(u64, u64, u64, f32)>| {
        if let Some((a, b, peak_t, peak)) = run
            && b - a <= 800
            && peak >= spike_at
        {
            happenings.push((peak_t, peak_t, 0.6));
        }
    };
    for &(t, change) in &input.motion {
        if change >= busy_at {
            run = Some(match run {
                Some((a, _, pt, p)) if change <= p => (a, t, pt, p),
                Some((a, ..)) => (a, t, t, change),
                None => (t, t, t, change),
            });
        } else {
            bursts(run.take());
        }
    }
    bursts(run);
    let mut pieces: Vec<Piece> = sentences
        .iter()
        .map(|&(a, b)| Piece {
            from: a.saturating_sub(150).max(start),
            to: (b + 250).min(end),
            strength: 0.0,
            words: (b - a) as f32 / 1_000.0,
        })
        .collect();
    for &(a, b, w) in happenings.iter().filter(|h| inside(h.0) || inside(h.1)) {
        pieces.push(Piece {
            from: a.saturating_sub(600).max(start),
            to: (b + 900).min(end),
            strength: w,
            words: 0.0,
        });
    }
    pieces.sort_by_key(|p| p.from);
    // Overlapping pieces are one.
    let mut merged: Vec<Piece> = Vec::new();
    for p in pieces {
        match merged.last_mut() {
            Some(last) if p.from <= last.to => {
                last.to = last.to.max(p.to);
                last.strength += p.strength;
                last.words += p.words;
            }
            _ => merged.push(p),
        }
    }
    let mut pieces = merged;
    if pieces.is_empty() {
        // Nothing marks a moment: the whole of it, sped to fit.
        let span = end - start;
        let length = span.min(input.budget_ms.max(1_000));
        let story = Story {
            segments: vec![
                Segment {
                    from_ms: start,
                    to_ms: end,
                    length_ms: length,
                },
                Segment {
                    from_ms: end,
                    to_ms: end,
                    length_ms: LANDING_HOLD_MS,
                },
            ],
            beats: Vec::new(),
            break_video: [start, start],
        };
        return shaped(story, None);
    }

    // The break: the strongest change, best about 60 % of the way in. With three moments or more
    // it is never the first (the opening) or the last (nothing would land after it).
    let total: u64 = pieces.iter().map(Piece::length).sum();
    let mut before = 0;
    let mut best: Option<(usize, f32)> = None;
    let n = pieces.len();
    for (i, p) in pieces.iter().enumerate() {
        let position = (before as f32 + p.length() as f32 / 2.0) / total.max(1) as f32;
        before += p.length();
        if n >= 3 && (i == 0 || i == n - 1) {
            continue;
        }
        let place = (1.0 - (position - 0.62).abs() * 1.6).clamp(0.15, 1.0);
        let score = (p.strength + 0.05) * place;
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((i, score));
        }
    }
    let mut brk = best.map_or(0, |b| b.0);

    // Within the budget: the least worth a second goes first, never the opening, the break or the
    // last moment. Gaps between moments cost about half a second each.
    let estimate = |pieces: &[Piece]| -> u64 {
        pieces.iter().map(Piece::length).sum::<u64>()
            + 500 * pieces.len().saturating_sub(1) as u64
            + LANDING_HOLD_MS
    };
    while estimate(&pieces) > input.budget_ms && pieces.len() > 3 {
        let last = pieces.len() - 1;
        let Some((drop, _)) = pieces
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 0 && *i != brk && *i != last)
            .min_by(|a, b| a.1.worth().total_cmp(&b.1.worth()))
        else {
            break;
        };
        pieces.remove(drop);
        if drop < brk {
            brk -= 1;
        }
    }

    let busy = |a: u64, b: u64| -> f32 {
        let samples: Vec<f32> = input
            .motion
            .iter()
            .filter(|m| m.0 >= a && m.0 < b)
            .map(|m| m.1)
            .collect();
        if samples.is_empty() {
            return 0.0;
        }
        samples.iter().filter(|&&c| c >= busy_at).count() as f32 / samples.len() as f32
    };

    // The cut: each moment in real time; between them a short gap plays, a busy one is sped
    // through and a still one is left out. The story begins on its first moment.
    let mut segments: Vec<Segment> = Vec::new();
    let push = |segments: &mut Vec<Segment>, s: Segment| {
        if let Some(last) = segments.last_mut()
            && last.voiced()
            && s.voiced()
            && last.to_ms == s.from_ms
        {
            last.to_ms = s.to_ms;
            last.length_ms += s.length_ms;
            return;
        }
        segments.push(s);
    };
    let mut break_story = (0, 0);
    let mut at = 0;
    for (i, p) in pieces.iter().enumerate() {
        if i > 0 {
            let from = pieces[i - 1].to;
            let gap = p.from.saturating_sub(from);
            if gap > 0 && gap <= 900 {
                push(
                    &mut segments,
                    Segment {
                        from_ms: from,
                        to_ms: p.from,
                        length_ms: gap,
                    },
                );
                at += gap;
            } else if gap > 900 && busy(from, p.from) > 0.15 {
                let length = (gap / 8).clamp(500, 1_600).max(gap / 24);
                push(
                    &mut segments,
                    Segment {
                        from_ms: from,
                        to_ms: p.from,
                        length_ms: length,
                    },
                );
                at += length;
            }
        }
        if i == brk {
            break_story = (at, at + p.length());
        }
        push(
            &mut segments,
            Segment {
                from_ms: p.from,
                to_ms: p.to,
                length_ms: p.length(),
            },
        );
        at += p.length();
    }
    let last = pieces.last().map_or(end, |p| p.to);
    segments.push(Segment {
        from_ms: last,
        to_ms: last,
        length_ms: LANDING_HOLD_MS,
    });
    let first = pieces[0];
    let story = Story {
        segments,
        beats: Vec::new(),
        break_video: [pieces[brk].from, pieces[brk].to],
    };
    shaped(story, Some((first.length(), break_story)))
}

/// The beats from where the opening ends and where the break is (story time).
fn shaped(mut story: Story, at: Option<(u64, (u64, u64))>) -> Story {
    let length = story.length_ms();
    let (open_end, (b0, b1)) = at.unwrap_or_else(|| {
        let b0 = length * 6 / 10;
        (length / 10, (b0, (b0 + 2_500).min(length)))
    });
    let open_end = open_end.min(b0);
    let mut beats = Vec::new();
    if open_end > 0 {
        beats.push(Beat {
            kind: BeatKind::Open,
            from_ms: 0,
            to_ms: open_end,
        });
    }
    if b0 > open_end {
        beats.push(Beat {
            kind: BeatKind::Line,
            from_ms: open_end,
            to_ms: b0,
        });
    }
    beats.push(Beat {
        kind: BeatKind::Break,
        from_ms: b0,
        to_ms: b1,
    });
    beats.push(Beat {
        kind: BeatKind::Landing,
        from_ms: b1,
        to_ms: length,
    });
    story.beats = beats;
    story
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording() -> Input {
        // Two minutes: talking early, ink and a scene change at 80 s, a still stretch, more words.
        Input {
            start_ms: 0,
            end_ms: 120_000,
            speech: vec![
                (5_000, 9_000),
                (9_500, 12_000),
                (30_000, 34_000),
                (50_000, 53_000),
                (78_000, 82_000),
                (100_000, 104_000),
            ],
            strokes: vec![(79_000, 80_500), (81_000, 81_600)],
            events: vec![],
            marks: vec![(80_000, 1.0), (20_000, 0.7)],
            // Still, except scrolling from 60 to 70 s.
            motion: (0..1_200)
                .map(|i| {
                    let t = i * 100;
                    (
                        t,
                        if (60_000..70_000).contains(&t) {
                            0.05
                        } else {
                            0.001
                        },
                    )
                })
                .collect(),
            budget_ms: 60_000,
        }
    }

    #[test]
    fn a_story_keeps_the_words_in_real_time_and_in_order() {
        let story = make(&recording());
        for &(a, b) in &recording().speech {
            let (Some(sa), Some(sb)) = (story.to_story(a as f64), story.to_story(b as f64)) else {
                // Left out whole for the budget, never cut through.
                assert!(story.to_story(((a + b) / 2) as f64).is_none());
                continue;
            };
            assert!(
                (sb - sa - (b - a) as f64).abs() < 2.0,
                "{a}..{b} plays in real time"
            );
        }
        let mut last = 0;
        for s in &story.segments {
            assert!(s.from_ms >= last, "in the order it happened");
            last = s.to_ms;
        }
    }

    #[test]
    fn the_quiet_is_cut_and_the_busy_sped_through() {
        let story = make(&recording());
        assert!(story.length_ms() <= 60_000 + LANDING_HOLD_MS);
        assert!(story.length_ms() < 40_000, "{}", story.length_ms());
        // The scrolling between 53 s and 78 s is sped through.
        let sped = story
            .segments
            .iter()
            .find(|s| s.from_ms <= 65_000 && s.to_ms >= 65_000);
        let sped = sped.expect("the scroll is in the story");
        assert!(sped.speed() > 4.0, "{sped:?}");
        assert!(!sped.voiced());
        // The still stretch from 34 s to 50 s is left out (nothing between them moves).
        assert!(story.to_story(42_000.0).is_none());
        // It begins on the first words, not on the silence before them.
        assert!(story.segments[0].from_ms >= 4_800);
    }

    #[test]
    fn the_break_is_the_biggest_change_and_the_end_holds() {
        let story = make(&recording());
        assert!(story.break_video[0] <= 80_000 && story.break_video[1] >= 80_500);
        let kinds: Vec<BeatKind> = story.beats.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BeatKind::Open,
                BeatKind::Line,
                BeatKind::Break,
                BeatKind::Landing
            ]
        );
        let brk = story.beat(BeatKind::Break).unwrap();
        let shown = story.to_story(80_000.0).unwrap();
        assert!(brk.from_ms as f64 <= shown && shown <= brk.to_ms as f64);
        let hold = story.segments.last().unwrap();
        assert_eq!(
            (hold.from_ms, hold.length_ms),
            (hold.to_ms, LANDING_HOLD_MS)
        );
        assert_eq!(story.beats.last().unwrap().to_ms, story.length_ms());
    }

    #[test]
    fn story_and_video_clocks_map_both_ways() {
        let story = make(&recording());
        for s in story.segments.iter().filter(|s| s.voiced()) {
            let mid = (s.from_ms + s.to_ms) as f64 / 2.0;
            let t = story.to_story(mid).unwrap();
            assert!((story.to_video(t) - mid).abs() < 1.0);
        }
        assert_eq!(
            story.to_video(1e12),
            story.segments.last().unwrap().to_ms as f64
        );
        let voiced = story.voiced();
        assert!(voiced.iter().all(|v| v[1] > v[0]));
        assert!(
            voiced
                .windows(2)
                .all(|w| w[1][2] >= w[0][2] + (w[0][1] - w[0][0]))
        );
    }

    #[test]
    fn the_camera_pushes_in_steadily_then_cuts_close_at_the_break() {
        let story = make(&recording());
        let brk = story.beat(BeatKind::Break).unwrap();
        let line: Vec<f32> = (0..20)
            .map(|i| story.camera_shape(brk.from_ms as f64 * i as f64 / 20.0)[0])
            .collect();
        assert!(line.windows(2).all(|w| w[1] <= w[0] + 1e-6), "steady push");
        let before = story.camera_shape(brk.from_ms as f64 - 34.0)[0];
        let after = story.camera_shape(brk.from_ms as f64 + 1.0)[0];
        assert!(before - after > 0.25, "a cut close: {before} → {after}");
        let end = story.camera_shape(story.length_ms() as f64);
        assert!(end[0] > 1.0, "lands wide");
    }

    #[test]
    fn a_recording_with_nothing_marked_is_sped_to_fit() {
        let story = make(&Input {
            start_ms: 0,
            end_ms: 200_000,
            budget_ms: 60_000,
            ..Default::default()
        });
        assert_eq!(story.length_ms(), 60_000 + LANDING_HOLD_MS);
        assert!(story.beat(BeatKind::Break).is_some());
    }
}
