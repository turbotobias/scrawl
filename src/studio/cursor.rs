//! The pointer as Studio draws it.
//!
//! A Studio recording leaves the pointer out of the video and writes it down instead:
//! `cursor.json` (60 samples a second, each with the shape shown) and `cursors/N.png`, the shapes
//! as macOS drew them. `frames` turns that track into what the renderer draws on each frame:
//! a path smoothed both ways in time (so it never lags), pinned exactly onto each click, faded out
//! while it rests, and pressed in on a click. `draw_into` puts it back into keyframes, so a
//! bundle's pictures look as they always did.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::RgbaFrame;

pub const FILE: &str = "cursor.json";
pub const SHAPES_DIR: &str = "cursors";

/// What a recording wrote down about the pointer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// Samples a second while recording.
    pub hz: u32,
    /// The capture's size in points, to size the shapes.
    pub frame: [f32; 2],
    /// Kept when the pointer moved or changed shape; it holds still in between.
    pub samples: Vec<Sample>,
    pub shapes: Vec<Shape>,
}

/// `[t, x, y, shape]`: capture-clock ms, position normalized to the capture (outside 0..1 when
/// the pointer is off it), index into `Track::shapes` (`u16::MAX` when unknown).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample(pub u64, pub f32, pub f32, pub u16);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shape {
    /// `cursors/N.png`, relative to the bundle.
    pub file: String,
    /// Size and hot spot in points.
    pub size: [f32; 2],
    pub hotspot: [f32; 2],
}

impl Track {
    pub fn load(dir: &Path) -> Option<Self> {
        let text = std::fs::read(dir.join(FILE)).ok()?;
        serde_json::from_slice::<Self>(&text)
            .ok()
            .filter(|t| !t.samples.is_empty())
    }
}

/// How the pointer is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Style {
    pub show: bool,
    /// Times the size it was on screen.
    pub size: f32,
    /// 0 draws the path as recorded; 1 glides between actions.
    pub smoothing: f32,
    pub hide_when_idle: bool,
    /// Presses in on a click.
    pub click_effect: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            show: true,
            size: 1.5,
            smoothing: 0.5,
            hide_when_idle: true,
            click_effect: true,
        }
    }
}

/// Rows the renderer draws come at this rate.
pub const STEP_MS: f64 = 1_000.0 / 60.0;
/// Smoothing 1 is a spring this long (each way).
const MAX_SMOOTH_S: f64 = 0.32;
/// A click pulls the drawn pointer onto it within this window.
const PIN_MS: f64 = 140.0;
/// Resting this long hides the pointer.
const IDLE_MS: f64 = 2_000.0;
const FADE_OUT_MS: f64 = 400.0;
const FADE_IN_MS: f64 = 120.0;
/// Moves smaller than this (capture fractions) don't count as moving.
const STILL: f32 = 0.0008;

/// Where the recorded pointer is at `t` (video clock): it holds still between samples further
/// apart than two ticks, and moves over the last tick before the next one.
fn raw_at(samples: &[(f64, f32, f32, u16)], tick: f64, t: f64) -> (f32, f32, u16) {
    let after = samples.partition_point(|s| s.0 <= t);
    if after == 0 {
        let s = samples[0];
        return (s.1, s.2, s.3);
    }
    let prev = samples[after - 1];
    let Some(&next) = samples.get(after) else {
        return (prev.1, prev.2, prev.3);
    };
    let gap = next.0 - prev.0;
    let from = if gap > 2.0 * tick {
        next.0 - tick
    } else {
        prev.0
    };
    if t <= from {
        return (prev.1, prev.2, prev.3);
    }
    let f = ((t - from) / (next.0 - from).max(1e-6)) as f32;
    (
        prev.1 + (next.1 - prev.1) * f,
        prev.2 + (next.2 - prev.2) * f,
        prev.3,
    )
}

/// One critically damped spring pass over `values` (`dt` seconds apart).
fn spring_pass(values: &mut [f64], omega: f64, dt: f64, reverse: bool) {
    let n = values.len();
    if n == 0 {
        return;
    }
    let index = |i: usize| if reverse { n - 1 - i } else { i };
    let (mut x, mut v) = (values[index(0)], 0.0_f64);
    let decay = (-omega * dt).exp();
    for i in 0..n {
        let target = values[index(i)];
        let d = x - target;
        let c = v + omega * d;
        x = target + (d + c * dt) * decay;
        v = (v - omega * c * dt) * decay;
        values[index(i)] = x;
    }
}

fn smoothstep(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// The pointer on each frame, `[t, x, y, shape, alpha, scale]` with `t` on the video clock,
/// thinned to where something changes. `clicks` are `(t, x, y)` on the video clock; `offset` is
/// when the video starts on the capture clock.
pub fn frames(
    track: &Track,
    clicks: &[(u64, f32, f32)],
    style: &Style,
    offset: u64,
    duration_ms: u64,
) -> Vec<[f64; 6]> {
    if track.samples.is_empty() || !style.show {
        return Vec::new();
    }
    let tick = 1_000.0 / f64::from(track.hz.max(1));
    let samples: Vec<(f64, f32, f32, u16)> = track
        .samples
        .iter()
        .map(|s| (s.0 as f64 - offset as f64, s.1, s.2, s.3))
        .collect();
    let steps = (duration_ms as f64 / STEP_MS).ceil() as usize + 1;
    let times: Vec<f64> = (0..steps).map(|k| k as f64 * STEP_MS).collect();
    let raw: Vec<(f32, f32, u16)> = times.iter().map(|&t| raw_at(&samples, tick, t)).collect();
    let mut xs: Vec<f64> = raw.iter().map(|r| f64::from(r.0)).collect();
    let mut ys: Vec<f64> = raw.iter().map(|r| f64::from(r.1)).collect();

    // Forward then backward: smooth with no lag, so the pointer arrives when the real one did.
    let seconds = f64::from(style.smoothing.clamp(0.0, 1.0)) * MAX_SMOOTH_S;
    if seconds > 0.01 {
        let omega = 2.0 * std::f64::consts::PI / (1.2 * seconds);
        let dt = STEP_MS / 1_000.0;
        for values in [&mut xs, &mut ys] {
            spring_pass(values, omega, dt, false);
            spring_pass(values, omega, dt, true);
        }
    }
    // Every click lands exactly where it happened.
    for &(tc, cx, cy) in clicks {
        let tc = tc as f64;
        let first = ((tc - PIN_MS) / STEP_MS).floor().max(0.0) as usize;
        let last = (((tc + PIN_MS) / STEP_MS).ceil() as usize).min(steps.saturating_sub(1));
        for k in first..=last {
            let w = smoothstep(1.0 - (times[k] - tc).abs() / PIN_MS);
            xs[k] += (f64::from(cx) - xs[k]) * w;
            ys[k] += (f64::from(cy) - ys[k]) * w;
        }
    }

    let mut rows = Vec::with_capacity(steps);
    let mut alpha = 1.0_f64;
    let mut last_move = f64::NEG_INFINITY;
    let mut previous: Option<(f32, f32)> = None;
    for k in 0..steps {
        let t = times[k];
        let (rx, ry, shape) = raw[k];
        if previous.is_none_or(|(px, py)| (rx - px).abs() > STILL || (ry - py).abs() > STILL) {
            last_move = t;
        }
        previous = Some((rx, ry));
        let on_capture = (-0.01..=1.01).contains(&rx) && (-0.01..=1.01).contains(&ry);
        let resting = style.hide_when_idle
            && t - last_move > IDLE_MS
            && !clicks
                .iter()
                .any(|c| (c.0 as f64 - t).abs() < IDLE_MS / 2.0);
        let target = if on_capture && !resting { 1.0 } else { 0.0 };
        if k == 0 {
            alpha = target;
        } else if target > alpha {
            alpha = (alpha + STEP_MS / FADE_IN_MS).min(target);
        } else {
            alpha = (alpha - STEP_MS / FADE_OUT_MS).max(target);
        }
        let mut scale = 1.0_f64;
        if style.click_effect {
            for &(tc, _, _) in clicks {
                let u = t - tc as f64;
                if (-60.0..260.0).contains(&u) {
                    let press = if u < 0.0 {
                        smoothstep((u + 60.0) / 60.0)
                    } else {
                        1.0 - smoothstep(u / 260.0)
                    };
                    scale = scale.min(1.0 - 0.18 * press);
                }
            }
        }
        rows.push([
            (t * 10.0).round() / 10.0,
            round5(xs[k]),
            round5(ys[k]),
            f64::from(shape),
            (alpha * 1_000.0).round() / 1_000.0,
            (scale * 1_000.0).round() / 1_000.0,
        ]);
    }
    thin(rows)
}

fn round5(v: f64) -> f64 {
    (v * 100_000.0).round() / 100_000.0
}

fn thin(rows: Vec<[f64; 6]>) -> Vec<[f64; 6]> {
    let same = |a: &[f64; 6], b: &[f64; 6]| a[1..].iter().zip(&b[1..]).all(|(x, y)| x == y);
    let mut out: Vec<[f64; 6]> = Vec::with_capacity(rows.len());
    for i in 0..rows.len() {
        let flat = i > 0
            && i + 1 < rows.len()
            && same(&rows[i - 1], &rows[i])
            && same(&rows[i], &rows[i + 1]);
        if !flat {
            out.push(rows[i]);
        }
    }
    out
}

/// A shape's picture, decoded once.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn load_picture(path: &Path) -> Option<Picture> {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => bytes.to_vec(),
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => bytes
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return None,
    };
    Some(Picture {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Draws the recorded pointer into a keyframe taken at capture time `frame.t_ms`, the size it was
/// on screen (`frame.width` pixels across `track.frame[0]` points).
pub fn draw_into(frame: &mut RgbaFrame, track: &Track, pictures: &[Option<Picture>]) {
    if track.samples.is_empty() || track.frame[0] <= 0.0 {
        return;
    }
    let tick = 1_000.0 / f64::from(track.hz.max(1));
    let samples: Vec<(f64, f32, f32, u16)> = track
        .samples
        .iter()
        .map(|s| (s.0 as f64, s.1, s.2, s.3))
        .collect();
    let (x, y, shape) = raw_at(&samples, tick, frame.t_ms as f64);
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return;
    }
    let (Some(info), Some(Some(picture))) = (
        track.shapes.get(usize::from(shape)),
        pictures.get(usize::from(shape)),
    ) else {
        return;
    };
    let k = frame.width as f32 / track.frame[0];
    let (w, h) = (info.size[0] * k, info.size[1] * k);
    let left = x * frame.width as f32 - info.hotspot[0] * k;
    let top = y * frame.height as f32 - info.hotspot[1] * k;
    blit(frame, picture, left, top, w, h);
}

/// Bilinear, alpha-blended copy of `picture` into the rectangle `left, top, w, h` of `frame`.
fn blit(frame: &mut RgbaFrame, picture: &Picture, left: f32, top: f32, w: f32, h: f32) {
    if w < 1.0 || h < 1.0 || picture.width == 0 || picture.height == 0 {
        return;
    }
    let (pw, ph) = (picture.width as f32, picture.height as f32);
    let x0 = left.floor().max(0.0) as i64;
    let y0 = top.floor().max(0.0) as i64;
    let x1 = ((left + w).ceil() as i64).min(i64::from(frame.width));
    let y1 = ((top + h).ceil() as i64).min(i64::from(frame.height));
    let texel = |x: i64, y: i64| -> [f32; 4] {
        let x = x.clamp(0, i64::from(picture.width) - 1) as usize;
        let y = y.clamp(0, i64::from(picture.height) - 1) as usize;
        let i = (y * picture.width as usize + x) * 4;
        let p = &picture.rgba[i..i + 4];
        [
            f32::from(p[0]),
            f32::from(p[1]),
            f32::from(p[2]),
            f32::from(p[3]),
        ]
    };
    for py in y0..y1 {
        for px in x0..x1 {
            let u = ((px as f32 + 0.5 - left) / w * pw - 0.5).clamp(0.0, pw - 1.0);
            let v = ((py as f32 + 0.5 - top) / h * ph - 0.5).clamp(0.0, ph - 1.0);
            let (ui, vi) = (u.floor() as i64, v.floor() as i64);
            let (fu, fv) = (u - ui as f32, v - vi as f32);
            let (a, b, c, d) = (
                texel(ui, vi),
                texel(ui + 1, vi),
                texel(ui, vi + 1),
                texel(ui + 1, vi + 1),
            );
            // Premultiply before mixing so transparent texels don't bleed their colour.
            let mut src = [0.0_f32; 4];
            for (weight, t) in [
                ((1.0 - fu) * (1.0 - fv), a),
                (fu * (1.0 - fv), b),
                ((1.0 - fu) * fv, c),
                (fu * fv, d),
            ] {
                let alpha = t[3] / 255.0;
                for ch in 0..3 {
                    src[ch] += weight * t[ch] * alpha;
                }
                src[3] += weight * alpha;
            }
            if src[3] <= 0.001 {
                continue;
            }
            let i = ((py as usize) * frame.width as usize + px as usize) * 4;
            let dst = &mut frame.rgba[i..i + 4];
            for ch in 0..3 {
                let value = src[ch] + f32::from(dst[ch]) * (1.0 - src[3]);
                dst[ch] = value.round().clamp(0.0, 255.0) as u8;
            }
            let alpha = src[3] * 255.0 + f32::from(dst[3]) * (1.0 - src[3]);
            dst[3] = alpha.round().clamp(0.0, 255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(samples: Vec<Sample>) -> Track {
        Track {
            hz: 60,
            frame: [1000.0, 600.0],
            samples,
            shapes: vec![Shape {
                file: "cursors/0.png".into(),
                size: [4.0, 4.0],
                hotspot: [0.0, 0.0],
            }],
        }
    }

    fn at(rows: &[[f64; 6]], t: f64) -> [f64; 6] {
        let i = rows.partition_point(|r| r[0] <= t);
        rows[i.max(1) - 1]
    }

    #[test]
    fn a_resting_pointer_holds_still_until_it_moves() {
        // Still at the left for 3 s, then one quick move right.
        let t = track(vec![
            Sample(0, 0.1, 0.5, 0),
            Sample(3_000, 0.12, 0.5, 0),
            Sample(3_016, 0.5, 0.5, 0),
            Sample(3_033, 0.9, 0.5, 0),
        ]);
        let style = Style {
            smoothing: 0.0,
            hide_when_idle: false,
            ..Style::default()
        };
        let rows = frames(&t, &[], &style, 0, 4_000);
        assert!(
            (at(&rows, 2_900.0)[1] - 0.1).abs() < 1e-4,
            "no drift while resting"
        );
        assert!((at(&rows, 3_500.0)[1] - 0.9).abs() < 1e-4);
    }

    #[test]
    fn smoothing_removes_jitter_without_lagging_behind() {
        // A steady move right with a zigzag of noise.
        let samples: Vec<Sample> = (0..=120)
            .map(|i| {
                let noise = if i % 2 == 0 { 0.004 } else { -0.004 };
                Sample(i * 16, 0.2 + 0.005 * i as f32, 0.5 + noise, 0)
            })
            .collect();
        let rows = frames(&track(samples), &[], &Style::default(), 0, 1_920);
        let mid: Vec<f64> = rows
            .iter()
            .filter(|r| (300.0..1_600.0).contains(&r[0]))
            .map(|r| r[2])
            .collect();
        let wobble = mid.iter().map(|y| (y - 0.5).abs()).fold(0.0, f64::max);
        assert!(wobble < 0.0015, "jitter left: {wobble}");
        // Zero-phase: halfway through, the smoothed x is where the real one was.
        let r = at(&rows, 960.0);
        assert!((r[1] - (0.2 + 0.005 * 60.0)).abs() < 0.004, "lags: {r:?}");
    }

    #[test]
    fn a_click_lands_exactly_where_it_happened() {
        let samples: Vec<Sample> = (0..=60)
            .map(|i| Sample(i * 16, 0.2 + 0.01 * i as f32, 0.5, 0))
            .collect();
        let style = Style {
            smoothing: 1.0,
            ..Style::default()
        };
        let rows = frames(&track(samples), &[(480, 0.5, 0.5)], &style, 0, 1_000);
        let r = rows.iter().find(|r| r[0] >= 480.0).unwrap();
        assert!(
            (r[1] - 0.5).abs() < 1e-3 && (r[2] - 0.5).abs() < 1e-3,
            "{r:?}"
        );
        assert!(r[5] < 0.9, "pressed in: {}", r[5]);
        assert_eq!(at(&rows, 900.0)[5], 1.0, "released");
    }

    #[test]
    fn a_resting_pointer_fades_out_and_back_in() {
        let t = track(vec![
            Sample(0, 0.5, 0.5, 0),
            Sample(5_000, 0.51, 0.5, 0),
            Sample(5_016, 0.6, 0.5, 0),
        ]);
        let rows = frames(&t, &[], &Style::default(), 0, 6_000);
        assert_eq!(at(&rows, 1_000.0)[4], 1.0);
        assert_eq!(at(&rows, 3_000.0)[4], 0.0, "hidden while resting");
        assert_eq!(at(&rows, 5_400.0)[4], 1.0, "back when it moves");
    }

    #[test]
    fn the_video_clock_starts_at_the_offset() {
        let t = track(vec![Sample(1_000, 0.3, 0.3, 0), Sample(1_016, 0.7, 0.7, 0)]);
        let style = Style {
            smoothing: 0.0,
            ..Style::default()
        };
        let rows = frames(&t, &[], &style, 1_000, 500);
        assert!((at(&rows, 100.0)[1] - 0.7).abs() < 1e-4);
    }

    #[test]
    fn keyframes_get_the_pointer_drawn_back_in() {
        let t = Track {
            frame: [100.0, 60.0],
            ..track(vec![Sample(0, 0.5, 0.5, 0)])
        };
        let picture = Picture {
            width: 2,
            height: 2,
            rgba: vec![0, 0, 0, 255].repeat(4),
        };
        let mut frame = RgbaFrame {
            t_ms: 10,
            width: 100,
            height: 60,
            rgba: vec![255; 100 * 60 * 4],
            badge_top_right: false,
        };
        draw_into(&mut frame, &t, &[Some(picture)]);
        let px = |x: usize, y: usize| frame.rgba[(y * 100 + x) * 4];
        assert_eq!(px(51, 31), 0, "drawn from the hot spot");
        assert_eq!(px(48, 28), 255, "not before it");
        assert_eq!(px(10, 10), 255, "nothing else changes");
    }
}
