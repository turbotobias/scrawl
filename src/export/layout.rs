//! What's on screen, read from the recording's pixels: the blocks its design is made of
//! (windows, panels, cards, rows, lines) and the gutters and rules between them, so the Studio
//! camera frames whole things with room around them instead of slicing through them.
//!
//! Each sampled frame is cut recursively along its empty gutters and its full-length rules
//! (XY-cut, as document layout analysis does). A piece trimmed to what's drawn in it is a block,
//! and the blocks cut out of it are its children, one `depth` deeper. Anything drawn is a pixel
//! whose luminance differs from a neighbour's by `INK`; soft shadows and gradients don't count,
//! text, icons, borders and the edges of panels do.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::autocrop::Rect;
use crate::model::RgbaFrame;

pub const FILE: &str = "layout.json";
const VERSION: u32 = 2;
/// A frame is read this often…
const EVERY_MS: u64 = 1_000;
/// …but no more than this many over the recording…
const MAX_PAGES: u64 = 240;
/// …at this long edge, in pixels. The constants below are in these pixels.
pub const EDGE_PX: u32 = 640;
/// Luminance difference (0–255) to a neighbouring pixel that counts as drawn.
const INK: i16 = 10;
/// A gutter is at least this wide.
const MIN_GAP: usize = 4;
/// A rule (a border or separator line) is at most this thick, and spans this much of its piece.
const RULE_PX: usize = 3;
const RULE_SPAN: f32 = 0.92;
/// Pieces smaller than this on either side aren't cut further.
const MIN_SIDE: usize = 8;
const MAX_DEPTH: u8 = 7;
/// Blocks kept per page, the largest first.
const MAX_BLOCKS: usize = 1_500;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    /// `[x0, y0, x1, y1]` normalized to the frame (the capture).
    pub rect: Rect,
    /// 1 for the screen's top-level pieces, one more for each piece inside.
    pub depth: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Video ms.
    pub t: u64,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    pub pages: Vec<Page>,
}

impl Layout {
    /// The page read nearest `t`.
    pub fn page(&self, t: u64) -> Option<&Page> {
        self.pages.iter().min_by_key(|p| p.t.abs_diff(t))
    }

    /// The bundle's saved layout, if it's current.
    pub fn load(dir: &Path) -> Option<Self> {
        let layout: Self = serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()?;
        (layout.version == VERSION && !layout.pages.is_empty()).then_some(layout)
    }

    /// Reads the layout of `video` (`duration_ms` long) and saves it in `dir`.
    pub fn read(dir: &Path, video: &Path, duration_ms: u64) -> anyhow::Result<Self> {
        let every = EVERY_MS.max(duration_ms / MAX_PAGES);
        let started = std::time::Instant::now();
        let frames =
            crate::helper::frames(video, crate::helper::FrameTimes::Every(every), EDGE_PX)?;
        let layout = Self {
            version: VERSION,
            pages: frames
                .iter()
                .map(|frame| Page {
                    t: frame.t_ms,
                    blocks: analyze(frame),
                })
                .collect(),
        };
        anyhow::ensure!(!layout.pages.is_empty(), "no frames to read");
        crate::capture::scrawl_log(format!(
            "Studio layout: {} pages, {} blocks in {} ms",
            layout.pages.len(),
            layout.pages.iter().map(|p| p.blocks.len()).sum::<usize>(),
            started.elapsed().as_millis()
        ));
        if let Ok(json) = serde_json::to_vec(&layout) {
            let _ = std::fs::write(dir.join(FILE), json);
        }
        Ok(layout)
    }
}

/// The frame's luminance.
struct Luma {
    w: usize,
    px: Vec<u8>,
}

/// Which pixels of a region differ from its background by `INK`, counted over any rectangle in
/// constant time.
struct Drawn {
    x0: usize,
    y0: usize,
    w: usize,
    sums: Vec<u32>,
}

impl Drawn {
    fn new(image: &Luma, [x0, y0, x1, y1]: [usize; 4], bg: i16) -> Self {
        let (w, h) = (x1 - x0, y1 - y0);
        let mut sums = vec![0_u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0_u32;
            let line = &image.px[(y0 + y) * image.w + x0..(y0 + y) * image.w + x1];
            for (x, &v) in line.iter().enumerate() {
                row += u32::from((i16::from(v) - bg).abs() >= INK);
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        Self { x0, y0, w, sums }
    }

    /// Drawn pixels in `[x0, x1) × [y0, y1)`, frame coordinates inside the region.
    fn count(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> u32 {
        let at = |x: usize, y: usize| self.sums[(y - self.y0) * (self.w + 1) + (x - self.x0)];
        at(x1, y1) + at(x0, y0) - at(x0, y1) - at(x1, y0)
    }

    /// What's drawn in `[x0, y0, x1, y1]`, trimmed to it.
    fn trim(&self, [x0, y0, x1, y1]: [usize; 4]) -> Option<[usize; 4]> {
        let top = (y0..y1).find(|&y| self.count(x0, y, x1, y + 1) > 0)?;
        let bottom = (top..y1)
            .rev()
            .find(|&y| self.count(x0, y, x1, y + 1) > 0)?
            + 1;
        let left = (x0..x1).find(|&x| self.count(x, top, x + 1, bottom) > 0)?;
        let right = (left..x1)
            .rev()
            .find(|&x| self.count(x, top, x + 1, bottom) > 0)?
            + 1;
        Some([left, top, right, bottom])
    }
}

/// A region's background: what a ring just inside its edge (inside a border, in the padding) is
/// almost all of, so a filled panel is drawn in its parent and background inside itself; else
/// its parent's.
fn background(image: &Luma, [x0, y0, x1, y1]: [usize; 4], parent: i16) -> i16 {
    let inset = 4.min((x1 - x0) / 4).min((y1 - y0) / 4);
    let (a, b, c, d) = (x0 + inset, y0 + inset, x1 - inset - 1, y1 - inset - 1);
    if c <= a || d <= b {
        return parent;
    }
    let mut histogram = [0_u32; 64];
    let mut n = 0;
    let mut add = |x: usize, y: usize| {
        histogram[usize::from(image.px[y * image.w + x] >> 2)] += 1;
        n += 1;
    };
    for x in a..=c {
        add(x, b);
        add(x, d);
    }
    for y in b + 1..d {
        add(a, y);
        add(c, y);
    }
    let (bin, count) = histogram
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| **n)
        .map_or((0, 0), |(i, n)| (i, *n));
    if count * 20 >= n * 17 {
        bin as i16 * 4 + 2
    } else {
        parent
    }
}

/// The blocks of one frame, largest first. The frame itself isn't one.
pub fn analyze(frame: &RgbaFrame) -> Vec<Block> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w < MIN_SIDE || h < MIN_SIDE || frame.rgba.len() < w * h * 4 {
        return Vec::new();
    }
    let image = Luma {
        w,
        px: frame
            .rgba
            .chunks_exact(4)
            .map(|p| {
                ((u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) >> 8) as u8
            })
            .collect(),
    };
    let mut histogram = [0_u32; 64];
    for &v in &image.px {
        histogram[usize::from(v >> 2)] += 1;
    }
    let screen = histogram
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| **n)
        .map_or(0, |(i, _)| i as i16 * 4 + 2);
    let mut found = Vec::new();
    cut(&image, [0, 0, w, h], 0, screen, &mut found);
    found.retain(|&([x0, y0, x1, y1], _)| (x1 - x0) * 20 < w * 19 || (y1 - y0) * 20 < h * 19);
    found.sort_by_key(|&([x0, y0, x1, y1], _)| std::cmp::Reverse((x1 - x0) * (y1 - y0)));
    found.truncate(MAX_BLOCKS);
    found
        .into_iter()
        .map(|([x0, y0, x1, y1], depth)| Block {
            rect: [
                x0 as f32 / w as f32,
                y0 as f32 / h as f32,
                x1 as f32 / w as f32,
                y1 as f32 / h as f32,
            ],
            depth,
        })
        .collect()
}

/// A run of rows (or columns) a piece can be cut along, with how many of the rows at each end
/// are a rule.
#[derive(Clone, Copy, Debug)]
struct Run {
    from: usize,
    to: usize,
    lead: usize,
    trail: usize,
}

/// Runs a piece can be cut along: empty for `MIN_GAP` or more, or holding a rule (a run of
/// full-span rows no thicker than `RULE_PX`; a thicker one is a solid bar). Offsets into
/// `profile`.
fn cuts(profile: &[u32], across: usize) -> Vec<Run> {
    let noise = (across / 200) as u32;
    let full = ((across as f32 * RULE_SPAN) as u32).max(1);
    let n = profile.len();
    let mut rule = vec![false; n];
    let mut i = 0;
    while i < n {
        let start = i;
        while i < n && profile[i] >= full {
            i += 1;
        }
        if i > start && i - start <= RULE_PX {
            rule[start..i].fill(true);
        }
        i = i.max(start + 1);
    }
    let open = |i: usize| profile[i] <= noise || rule[i];
    let mut runs = Vec::new();
    let mut i = 0;
    while i < n {
        if !open(i) {
            i += 1;
            continue;
        }
        let from = i;
        while i < n && open(i) {
            i += 1;
        }
        let lead = rule[from..i].iter().take_while(|&&r| r).count();
        let trail = rule[from..i].iter().rev().take_while(|&&r| r).count();
        if i - from >= MIN_GAP || rule[from..i].contains(&true) {
            runs.push(Run {
                from,
                to: i,
                lead,
                trail,
            });
        }
    }
    runs
}

/// The pieces between `runs` along `span`; a rule at a run's end goes with the piece it bounds.
fn pieces(runs: &[Run], span: (usize, usize)) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = span.0;
    for run in runs {
        let (a, b) = (run.from + span.0, run.to + span.0);
        let all_rule = run.lead == run.to - run.from;
        let (first, last) = (a == span.0, b == span.1);
        // The rows that stay with the piece before and the piece after.
        let (keep_before, keep_after) = match (all_rule, first, last) {
            (true, true, _) => (0, run.lead),
            (true, _, true) => (run.lead, 0),
            (true, false, false) => (0, 0),
            _ => (run.lead, run.trail),
        };
        if a + keep_before > from {
            out.push((from, a + keep_before));
        }
        from = b - keep_after;
    }
    if from < span.1 {
        out.push((from, span.1));
    }
    out
}

/// Where two fills meet along (nearly) the whole of `region` with no gutter or rule between
/// them, such as a panel against the next: offsets of the rows (`rows`) or columns where, across
/// `RULE_SPAN` of it, the shade two pixels back differs by `INK` and each side is flat (so a
/// photo or a texture has none).
fn seams(image: &Luma, [x0, y0, x1, y1]: [usize; 4], rows: bool) -> Vec<usize> {
    let (n, across) = if rows {
        (y1 - y0, x1 - x0)
    } else {
        (x1 - x0, y1 - y0)
    };
    if n < 5 {
        return Vec::new();
    }
    // The shade `k` steps along the seam's axis from offset `i`, at position `j` across it.
    let at = |i: usize, k: isize, j: usize| {
        let i = (i as isize + k) as usize;
        let (x, y) = if rows {
            (x0 + j, y0 + i)
        } else {
            (x0 + i, y0 + j)
        };
        i16::from(image.px[y * image.w + x])
    };
    let profile: Vec<u32> = (0..n)
        .map(|i| {
            if i < 3 || i + 1 >= n {
                return 0;
            }
            (0..across)
                .filter(|&j| {
                    let (before, after) = (at(i, -2, j), at(i, 0, j));
                    (after - before).abs() >= INK
                        && (before - at(i, -3, j)).abs() < INK
                        && (at(i, 1, j) - after).abs() < INK
                })
                .count() as u32
        })
        .collect();
    let full = ((across as f32 * RULE_SPAN) as u32).max(1);
    let mut out = Vec::new();
    let mut i = 3;
    while i < n {
        if profile[i] < full {
            i += 1;
            continue;
        }
        let from = i;
        while i < n && profile[i] >= full {
            i += 1;
        }
        // The pair of offsets either side of a sharp change is one seam, at its first.
        out.push((from + i - 1) / 2);
    }
    out
}

/// Adds `seams` to `runs` as cuts of no width, except where a run is already within two pixels.
fn add_seams(runs: &mut Vec<Run>, seams: &[usize]) {
    for &at in seams {
        if runs.iter().any(|r| r.from <= at + 2 && at <= r.to + 2) {
            continue;
        }
        runs.push(Run {
            from: at,
            to: at,
            lead: 0,
            trail: 0,
        });
    }
    runs.sort_by_key(|r| r.from);
}

/// `region` is a block (trimmed by its parent); its children are what its own gutters and
/// rules separate inside it.
fn cut(image: &Luma, region: [usize; 4], depth: u8, parent: i16, out: &mut Vec<([usize; 4], u8)>) {
    out.push((region, depth));
    let [x0, y0, x1, y1] = region;
    if x1 - x0 < MIN_SIDE || y1 - y0 < MIN_SIDE || depth >= MAX_DEPTH {
        return;
    }
    let bg = if depth == 0 {
        parent
    } else {
        background(image, region, parent)
    };
    let drawn = Drawn::new(image, region, bg);
    let Some(inner) = drawn.trim(region) else {
        return;
    };
    // Inside its own padding the content is a layer of its own.
    if inner != region {
        cut(image, inner, depth + 1, bg, out);
        return;
    }
    let [left, top, right, bottom] = inner;
    let (w, h) = (right - left, bottom - top);
    let row_profile: Vec<u32> = (top..bottom)
        .map(|y| drawn.count(left, y, right, y + 1))
        .collect();
    let col_profile: Vec<u32> = (left..right)
        .map(|x| drawn.count(x, top, x + 1, bottom))
        .collect();
    let mut across_rows = cuts(&row_profile, w);
    let mut across_cols = cuts(&col_profile, h);
    add_seams(&mut across_rows, &seams(image, inner, true));
    add_seams(&mut across_cols, &seams(image, inner, false));
    let widest = |runs: &[Run]| {
        runs.iter()
            .map(|r| (r.to - r.from).max(MIN_GAP))
            .max()
            .unwrap_or(0)
    };
    let horizontal = match (across_rows.is_empty(), across_cols.is_empty()) {
        (true, true) => return,
        (false, true) => true,
        (true, false) => false,
        _ => widest(&across_rows) >= widest(&across_cols),
    };
    let piece = |(a, b): (usize, usize), horizontal: bool| {
        if horizontal {
            [left, a, right, b]
        } else {
            [a, top, b, bottom]
        }
    };
    let mut next: Vec<[usize; 4]> = if horizontal {
        pieces(&across_rows, (top, bottom))
            .into_iter()
            .map(|p| piece(p, true))
            .collect()
    } else {
        pieces(&across_cols, (left, right))
            .into_iter()
            .map(|p| piece(p, false))
            .collect()
    };
    // Only its own border to cut along: the inside of the border is the next layer.
    if next == [inner] {
        let edge = |runs: &[Run], n: usize| {
            let lead = runs.first().filter(|r| r.from == 0).map_or(0, |r| r.lead);
            let trail = runs.last().filter(|r| r.to == n).map_or(0, |r| r.trail);
            (lead, trail)
        };
        let (t, b) = edge(&across_rows, h);
        let (l, r) = edge(&across_cols, w);
        if t + b + l + r == 0 || l + r >= w || t + b >= h {
            return;
        }
        next = vec![[left + l, top + t, right - r, bottom - b]];
    }
    for p in next {
        if let Some(child) = drawn.trim(p)
            && child != region
        {
            cut(image, child, depth + 1, bg, out);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A white frame `w × h` with dark rectangles `[x0, y0, x1, y1]` drawn on it.
    pub fn frame(w: u32, h: u32, shapes: &[([u32; 4], u8)]) -> RgbaFrame {
        let mut rgba = vec![255_u8; (w * h * 4) as usize];
        for &([x0, y0, x1, y1], shade) in shapes {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 3].fill(shade);
                }
            }
        }
        RgbaFrame {
            t_ms: 0,
            width: w,
            height: h,
            rgba,
            badge_top_right: false,
        }
    }

    /// A 1 px outline of `[x0, y0, x1, y1]`.
    pub fn outline([x0, y0, x1, y1]: [u32; 4], shade: u8) -> [([u32; 4], u8); 4] {
        [
            ([x0, y0, x1, y0 + 1], shade),
            ([x0, y1 - 1, x1, y1], shade),
            ([x0, y0, x0 + 1, y1], shade),
            ([x1 - 1, y0, x1, y1], shade),
        ]
    }

    /// Whether `blocks` has one within a pixel of `want` (edges are found where the drawn and
    /// undrawn pixels meet, so either side of the line).
    fn has(blocks: &[Block], w: f32, h: f32, want: [i32; 4]) -> Option<Block> {
        blocks
            .iter()
            .find(|b| {
                px(b, w, h)
                    .iter()
                    .zip(want)
                    .all(|(a, b)| (a - b).abs() <= 1)
            })
            .copied()
    }

    fn px(b: &Block, w: f32, h: f32) -> [i32; 4] {
        [
            (b.rect[0] * w).round() as i32,
            (b.rect[1] * h).round() as i32,
            (b.rect[2] * w).round() as i32,
            (b.rect[3] * h).round() as i32,
        ]
    }

    #[test]
    fn finds_cards_and_the_lines_in_them() {
        // Two bordered cards side by side, each with three lines of "text".
        let mut shapes = Vec::new();
        for (x0, x1) in [(20, 300), (340, 620)] {
            shapes.extend(outline([x0, 40, x1, 260], 200));
            for (i, y) in [70, 110, 150].into_iter().enumerate() {
                shapes.push(([x0 + 20, y, x1 - 20 - 40 * i as u32, y + 12], 40));
            }
        }
        let blocks = analyze(&frame(640, 400, &shapes));
        let found: Vec<[i32; 4]> = blocks.iter().map(|b| px(b, 640.0, 400.0)).collect();
        let card = has(&blocks, 640.0, 400.0, [20, 40, 300, 260]);
        let line = has(&blocks, 640.0, 400.0, [40, 70, 280, 82]);
        assert!(card.is_some(), "left card: {found:?}");
        assert!(
            has(&blocks, 640.0, 400.0, [340, 40, 620, 260]).is_some(),
            "right card: {found:?}"
        );
        assert!(line.is_some(), "a line in the left card: {found:?}");
        assert!(line.unwrap().depth > card.unwrap().depth);
    }

    #[test]
    fn a_rule_splits_a_sidebar_from_the_content() {
        let shapes = [
            ([160, 0, 161, 400], 120), // the separator
            ([20, 30, 140, 42], 40),   // sidebar items
            ([20, 60, 120, 72], 40),
            ([200, 30, 600, 300], 90), // content
        ];
        let blocks = analyze(&frame(640, 400, &shapes));
        let found: Vec<[i32; 4]> = blocks.iter().map(|b| px(b, 640.0, 400.0)).collect();
        assert!(
            has(&blocks, 640.0, 400.0, [20, 30, 140, 72]).is_some(),
            "sidebar: {found:?}"
        );
        assert!(
            has(&blocks, 640.0, 400.0, [200, 30, 600, 300]).is_some(),
            "content: {found:?}"
        );
    }

    #[test]
    fn panels_that_touch_are_cut_where_their_fills_meet() {
        // A mid-grey panel and a darker one side by side, edge to edge, with no gutter: the
        // left one's line of text runs up to the edge.
        let f = frame(
            640,
            400,
            &[
                ([0, 0, 400, 400], 70),
                ([400, 0, 640, 400], 58),
                ([40, 60, 398, 72], 200),
                ([440, 60, 600, 72], 200),
            ],
        );
        let blocks = analyze(&f);
        let found: Vec<[i32; 4]> = blocks.iter().map(|b| px(b, 640.0, 400.0)).collect();
        for want in [[400, 0, 640, 400], [40, 60, 398, 72], [440, 60, 600, 72]] {
            assert!(
                has(&blocks, 640.0, 400.0, want).is_some(),
                "{want:?} in {found:?}"
            );
        }
    }

    #[test]
    fn a_photo_is_one_block() {
        // Noise everywhere inside: nothing to cut along.
        let mut f = frame(320, 200, &[]);
        for y in 50..150 {
            for x in 60..260 {
                let i = ((y * 320 + x) * 4) as usize;
                let v = ((x * 37 + y * 91) % 200) as u8;
                f.rgba[i..i + 3].fill(v);
            }
        }
        let blocks = analyze(&f);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        assert!(
            has(&blocks, 320.0, 200.0, [60, 50, 260, 150]).is_some(),
            "{blocks:?}"
        );
    }

    #[test]
    fn a_layout_reads_back_and_finds_the_nearest_page() {
        let layout = Layout {
            version: VERSION,
            pages: vec![
                Page {
                    t: 0,
                    blocks: Vec::new(),
                },
                Page {
                    t: 1_000,
                    blocks: vec![Block {
                        rect: [0.1, 0.1, 0.2, 0.2],
                        depth: 1,
                    }],
                },
            ],
        };
        assert_eq!(layout.page(800).unwrap().t, 1_000);
        assert_eq!(layout.page(400).unwrap().t, 0);
        let dir = std::env::temp_dir().join(format!("scrawl-layout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), serde_json::to_vec(&layout).unwrap()).unwrap();
        assert_eq!(Layout::load(&dir), Some(layout));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
