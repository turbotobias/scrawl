//! The auto-zoom camera for video export: bundle events in, camera rectangles out.
//!
//! Pure and deterministic. `plan` turns the activity of a recording (clicks, drags, marks, laser
//! points, and the cursor's path) into a rectangle per frame; the helper only renders them.
//!
//! The approach follows ScreenDemon's click zoom (`sd-composition/src/lib.rs`, see the constants
//! below) with Kit's motion rules on top:
//!
//! - Nearby activity shares one zoom, focused on its bounding box; a zoom is held until
//!   `HOLD_MS` after the last activity, then eases back out (ScreenDemon: 1.5 s hold, 2.2 s
//!   cluster gap, 0.30 span; here 2.5 s for both, since a shareable video reads slower).
//! - The camera is critically damped springs on the view's scale and offset, not on the focus
//!   point, so a zoom travels toward its target as one move (ScreenDemon's `zoom_offset`:
//!   `offset = 0.5 − scale · focus`). No bounce. A retarget keeps position and velocity.
//! - Inside a zoom the focus follows the cursor only once it leaves a central safe zone
//!   (ScreenDemon's `follow_axis`, 0.22 / scale), so small movements don't drift the view.
//! - A zoom never starts while the cursor is travelling fast; it begins when the cursor arrives
//!   (or at the activity itself), and the follow pauses during fast travel.
//!
//! `Follow::Ahead` (Studio's default) replaces the springs and the follow with a plan made from
//! where the pointer goes: still while it stays in view, eased moves that start before it leaves
//! for somewhere that isn't (`ahead`).

use serde::{Deserialize, Serialize};

use crate::autocrop::Rect;

/// Zoom for a click or other small activity (ScreenDemon `CLICK_ZOOM_SCALE`).
pub const ZOOM_SCALE: f32 = 1.8;
/// Activity needing a wider view than this scale allows is left unzoomed.
pub const MIN_ZOOM_SCALE: f32 = 1.5;
/// The activity may fill this much of the zoomed view.
pub const FIT_FRACTION: f32 = 0.7;
/// The zoom starts this long before the activity so it has arrived when it happens.
pub const LEAD_MS: u64 = 350;
/// How long a zoom is held after the last activity before easing out.
pub const HOLD_MS: u64 = 2_500;
/// Spring visual duration in seconds (Kit's `camera` row, 1.0–1.8 / 0, a little quicker for a
/// screen recording). ω = 2π / (1.2 · duration), ScreenDemon's Motion conversion.
pub const VISUAL_DURATION_S: f64 = 0.9;
/// Follow dead zone, as a fraction of the crop at scale 1 (ScreenDemon `margin = 0.22 / scale`).
pub const FOLLOW_SAFE: f32 = 0.22;
/// Cursor speed (crop widths per second) above which it is "travelling".
pub const FAST_TRAVEL: f32 = 0.9;
/// Samples further apart than this are not one movement.
const MAX_SAMPLE_GAP_MS: u64 = 400;
/// Travel stays "fast" this long after the last quick sample.
const TRAVEL_PAD_MS: u64 = 120;
/// Camera rectangles come out at this rate; the helper interpolates between them.
pub const STEP_MS: f64 = 1_000.0 / 60.0;

/// Activity at a time: a click, a drag, a mark, a laser trail. `rect` is normalized to the
/// capture, and times are on the video's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    pub t0: u64,
    pub t1: u64,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraKey {
    pub t_ms: f64,
    /// `[x0, y0, x1, y1]` normalized to the capture; always inside the crop and with the crop's
    /// aspect.
    pub rect: Rect,
}

pub struct Input<'a> {
    pub duration_ms: u64,
    /// The export's crop: the camera never leaves it.
    pub crop: Rect,
    /// Capture width over height, to measure cursor distances.
    pub aspect: f32,
    /// The picture's width over height when it differs from the crop's (a 9:16 video of a wide
    /// screen): the widest view of that shape inside the crop is the camera at scale 1, and it
    /// follows the cursor along the axis it can't show whole.
    pub out_aspect: Option<f32>,
    pub focuses: &'a [Focus],
    /// `(t, x, y)` while the cursor moves, normalized to the capture.
    pub cursor: &'a [(u64, f32, f32)],
    /// When the user scrolled, for `Params::zoom_out_on_scroll`.
    pub scrolls: &'a [u64],
    /// What's on screen (`layout`), for `Follow::Ahead` to frame whole things.
    pub layout: Option<&'a super::layout::Layout>,
}

/// How the camera keeps the cursor in view while zoomed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Follow {
    /// Moves only once the cursor leaves a central safe zone (`Params::safe`).
    #[default]
    DeadZone,
    /// Keeps the cursor in the middle, smoothed by the camera's spring.
    Center,
    /// Holds still on what the zoom was for.
    Still,
    /// Planned from where the pointer is going, not where it was: holds still while what the
    /// pointer goes to stays well inside the view, and moves to frame the next place it rests or
    /// acts a little before it leaves (`ahead`).
    Ahead,
}

/// The camera's behaviour; `Default` is what `scrawl export --zoom` has always done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Zoom for a click or other small activity.
    pub zoom: f32,
    pub hold_ms: u64,
    pub lead_ms: u64,
    /// Spring visual duration in seconds: how long a camera move takes.
    pub duration_s: f64,
    pub follow: Follow,
    /// Follow dead zone, as a fraction of the view at scale 1.
    pub safe: f32,
    /// A scroll ends a zoom, so the camera shows the page moving whole.
    pub zoom_out_on_scroll: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            zoom: ZOOM_SCALE,
            hold_ms: HOLD_MS,
            lead_ms: LEAD_MS,
            duration_s: VISUAL_DURATION_S,
            follow: Follow::DeadZone,
            safe: FOLLOW_SAFE,
            zoom_out_on_scroll: false,
        }
    }
}

/// One zoom on the timeline: the camera eases in from `start`, holds, and starts easing out at
/// `end` unless the next zoom has begun.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zoom {
    pub start: u64,
    pub end: u64,
    /// 1.0 keeps the view wide (activity too spread out to zoom into).
    pub scale: f32,
    /// What the zoom is centred on, normalized to the capture.
    pub center: [f32; 2],
    /// The time of the activity an automatic zoom came from; names it across edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<u64>,
}

/// Crop-space rectangle of one focus: `[x0, y0, x1, y1]`.
fn to_crop(crop: Rect, r: Rect) -> Rect {
    let (cw, ch) = ((crop[2] - crop[0]).max(1e-6), (crop[3] - crop[1]).max(1e-6));
    [
        ((r[0] - crop[0]) / cw).clamp(0.0, 1.0),
        ((r[1] - crop[1]) / ch).clamp(0.0, 1.0),
        ((r[2] - crop[0]) / cw).clamp(0.0, 1.0),
        ((r[3] - crop[1]) / ch).clamp(0.0, 1.0),
    ]
}

fn center_in(crop: Rect, r: Rect) -> bool {
    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    cx >= crop[0] && cx <= crop[2] && cy >= crop[1] && cy <= crop[3]
}

fn span(r: Rect) -> f32 {
    (r[2] - r[0]).max(r[3] - r[1])
}

fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Where the cursor moves fast, as `[from, to]` ms ranges.
fn fast_travel(input: &Input) -> Vec<(u64, u64)> {
    let crop_w = ((input.crop[2] - input.crop[0]) * input.aspect).max(1e-6);
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for pair in input.cursor.windows(2) {
        let ((t0, x0, y0), (t1, x1, y1)) = (pair[0], pair[1]);
        let dt = t1.saturating_sub(t0);
        if dt == 0 || dt > MAX_SAMPLE_GAP_MS {
            continue;
        }
        let dist = ((x1 - x0) * input.aspect).hypot(y1 - y0) / crop_w;
        if dist / (dt as f32 / 1_000.0) <= FAST_TRAVEL {
            continue;
        }
        let end = t1 + TRAVEL_PAD_MS;
        match ranges.last_mut() {
            Some(last) if t0 <= last.1 => last.1 = last.1.max(end),
            _ => ranges.push((t0, end)),
        }
    }
    ranges
}

/// The zooms the activity calls for, with `params`.
pub fn auto_zooms(input: &Input, params: &Params) -> Vec<Zoom> {
    let travel = fast_travel(input);
    let mut focuses: Vec<(u64, u64, Rect)> = input
        .focuses
        .iter()
        .filter(|f| center_in(input.crop, f.rect))
        .map(|f| (f.t0, f.t1.max(f.t0), to_crop(input.crop, f.rect)))
        .collect();
    focuses.sort_by_key(|f| f.0);
    let scrolled = |from: u64, to: u64| {
        params
            .zoom_out_on_scroll
            .then(|| input.scrolls.iter().copied().find(|&s| from <= s && s < to))
            .flatten()
    };

    let max_span = FIT_FRACTION / MIN_ZOOM_SCALE.min(params.zoom).max(1.0);
    let (cw, ch) = (input.crop[2] - input.crop[0], input.crop[3] - input.crop[1]);
    let mut out = Vec::new();
    let mut i = 0;
    while i < focuses.len() {
        let (t0, mut end, mut rect) = focuses[i];
        i += 1;
        while i < focuses.len() {
            let (next_t0, next_t1, next_rect) = focuses[i];
            let merged = union(rect, next_rect);
            if next_t0.saturating_sub(end) > params.hold_ms
                || span(merged) > max_span
                || scrolled(end, next_t0).is_some()
            {
                break;
            }
            rect = merged;
            end = end.max(next_t1);
            i += 1;
        }
        let zoomable = span(rect) <= max_span && params.zoom > 1.0;
        let scale = if zoomable {
            params
                .zoom
                .min(FIT_FRACTION / span(rect).max(1e-3))
                .max(1.0)
        } else {
            1.0
        };
        // Planned ahead, the zoom starts early enough to have mostly arrived at the activity, and
        // it frames where the pointer is going even while it travels there.
        let ahead = params.follow == Follow::Ahead;
        let lead = if ahead {
            params.lead_ms + (params.duration_s * 500.0) as u64
        } else {
            params.lead_ms
        };
        let mut start = if zoomable {
            t0.saturating_sub(lead)
        } else {
            t0
        };
        // Otherwise a zoom waits for the cursor to arrive, but never past the activity itself.
        if !ahead
            && let Some(&(_, arrives)) = travel.iter().find(|&&(a, b)| a <= start && start < b)
        {
            start = arrives.min(t0);
        }
        let release = end + params.hold_ms;
        let center = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
        out.push(Zoom {
            start,
            end: scrolled(end, release).unwrap_or(release).max(start + 1),
            scale,
            center: [
                input.crop[0] + center[0] * cw,
                input.crop[1] + center[1] * ch,
            ],
            anchor: Some(t0),
        });
    }
    out
}

/// Where the cursor is at `t` in crop space (it holds its last position between samples).
fn cursor_at(input: &Input, t: u64) -> Option<[f32; 2]> {
    let samples = input.cursor;
    let after = samples.partition_point(|s| s.0 <= t);
    let sample = |s: &(u64, f32, f32)| to_crop(input.crop, [s.1, s.2, s.1, s.2]);
    if after == 0 {
        return None;
    }
    let prev = samples[after - 1];
    let Some(next) = samples.get(after) else {
        let p = sample(&prev);
        return Some([p[0], p[1]]);
    };
    if next.0.saturating_sub(prev.0) > MAX_SAMPLE_GAP_MS {
        let p = sample(&prev);
        return Some([p[0], p[1]]);
    }
    let f = (t - prev.0) as f32 / (next.0 - prev.0).max(1) as f32;
    let (a, b) = (sample(&prev), sample(next));
    Some([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f])
}

fn follow_axis(focus: f32, pointer: f32, margin: f32) -> f32 {
    let delta = pointer - focus;
    if delta.abs() <= margin {
        focus
    } else {
        (pointer - margin.copysign(delta)).clamp(0.0, 1.0)
    }
}

/// One critically damped spring step of `dt` seconds toward a constant target; exact.
fn spring(x: &mut f64, v: &mut f64, target: f64, omega: f64, dt: f64) {
    let d = *x - target;
    let c = *v + omega * d;
    let decay = (-omega * dt).exp();
    *x = target + (d + c * dt) * decay;
    *v = (*v - omega * c * dt) * decay;
}

fn in_ranges(ranges: &[(u64, u64)], t: u64) -> bool {
    ranges.iter().any(|&(a, b)| a <= t && t < b)
}

/// The camera path for a recording: a rectangle every `STEP_MS`, with runs of identical
/// rectangles reduced to their ends (interpolating the result reproduces the path).
pub fn plan(input: &Input) -> Vec<CameraKey> {
    let params = Params::default();
    plan_with(input, &params, &auto_zooms(input, &params))
}

/// The camera path through `zooms` (sorted by start), moving as `params` says.
pub fn plan_with(input: &Input, params: &Params, zooms: &[Zoom]) -> Vec<CameraKey> {
    thin(dense(input, params, zooms))
}

/// The view at scale 1 as fractions of the crop: the whole crop, or for another picture shape
/// the widest view of that shape inside it.
pub fn base_view(input: &Input) -> [f32; 2] {
    let (cw, ch) = (input.crop[2] - input.crop[0], input.crop[3] - input.crop[1]);
    let crop_aspect = (cw * input.aspect / ch.max(1e-6)).max(1e-6);
    match input.out_aspect {
        Some(r) if r > 0.0 && (r - crop_aspect).abs() > 1e-3 => {
            if r < crop_aspect {
                [r / crop_aspect, 1.0]
            } else {
                [1.0, crop_aspect / r]
            }
        }
        _ => [1.0, 1.0],
    }
}

/// The view rectangle (capture space) for `x_view = k · x + o` per axis in crop space.
fn view_rect(input: &Input, kx: f64, ky: f64, ox: f64, oy: f64) -> Rect {
    let (cx, cy, cw, ch) = (
        input.crop[0] as f64,
        input.crop[1] as f64,
        (input.crop[2] - input.crop[0]) as f64,
        (input.crop[3] - input.crop[1]) as f64,
    );
    let (vx0, vy0) = (-ox / kx, -oy / ky);
    let (vx1, vy1) = (vx0 + 1.0 / kx, vy0 + 1.0 / ky);
    [
        (cx + vx0 * cw) as f32,
        (cy + vy0 * ch) as f32,
        (cx + vx1 * cw) as f32,
        (cy + vy1 * ch) as f32,
    ]
}

fn dense(input: &Input, params: &Params, zooms: &[Zoom]) -> Vec<CameraKey> {
    if params.follow == Follow::Ahead {
        return ahead(input, params, zooms);
    }
    let travel = fast_travel(input);
    let omega = 2.0 * std::f64::consts::PI / (1.2 * params.duration_s.max(0.05));
    let dt = STEP_MS / 1_000.0;
    let steps = (input.duration_ms as f64 / STEP_MS).ceil() as usize + 1;
    let base = base_view(input);
    let (bw, bh) = (base[0] as f64, base[1] as f64);

    // View state in crop space, per axis: x_view = (scale / base) · x + offset, 0..1 on screen.
    let (mut s, mut vs) = (1.0_f64, 0.0_f64);
    let (mut ox, mut vox) = (0.0_f64, 0.0_f64);
    let (mut oy, mut voy) = (0.0_f64, 0.0_f64);
    let mut active: Option<usize> = None;
    let mut focus = [0.5_f32, 0.5];
    let mut started = false;
    let mut rects: Vec<CameraKey> = Vec::with_capacity(steps);

    for k in 0..steps {
        let t_ms = k as f64 * STEP_MS;
        let t = t_ms as u64;
        let current = zooms
            .iter()
            .rposition(|z| z.start <= t)
            .filter(|&i| t < zooms[i].end);
        if current != active {
            active = current;
            if let Some(i) = current {
                let c = to_crop(
                    input.crop,
                    [
                        zooms[i].center[0],
                        zooms[i].center[1],
                        zooms[i].center[0],
                        zooms[i].center[1],
                    ],
                );
                focus = [c[0], c[1]];
            }
        }
        let zoom = current.map(|i| &zooms[i]).filter(|z| z.scale > 1.0);
        if !in_ranges(&travel, t)
            && let Some(p) = cursor_at(input, t)
        {
            for axis in 0..2 {
                let b = base[axis];
                let margin = match (zoom, params.follow) {
                    (Some(_), Follow::Still | Follow::Ahead) => None,
                    (Some(_), Follow::Center) => Some(0.0),
                    (Some(z), Follow::DeadZone) => Some(params.safe * b / z.scale),
                    (None, _) if b < 0.999 => Some(params.safe * b),
                    (None, _) => None,
                };
                if let Some(margin) = margin {
                    focus[axis] = follow_axis(focus[axis], p[axis], margin);
                }
            }
        }
        let target_scale = zoom.map_or(1.0, |z| z.scale as f64);
        let offset = |f: f32, b: f64| {
            // A zoom under 1× (a hand-edited studio.json) is the whole view, not a panic.
            let k = (target_scale / b).max(1.0);
            (0.5 - k * f as f64).clamp(1.0 - k, 0.0)
        };
        let (tx, ty) = (offset(focus[0], bw), offset(focus[1], bh));
        if !started {
            // Start where the first target is, so a 9:16 view doesn't glide in from the side.
            (ox, oy, started) = (tx, ty, true);
        }
        spring(&mut s, &mut vs, target_scale, omega, dt);
        spring(&mut ox, &mut vox, tx, omega, dt);
        spring(&mut oy, &mut voy, ty, omega, dt);
        if s < 1.0 {
            (s, vs) = (1.0, 0.0);
        }
        let (kx, ky) = (s / bw, s / bh);
        ox = ox.clamp(1.0 - kx, 0.0);
        oy = oy.clamp(1.0 - ky, 0.0);
        if target_scale == 1.0
            && (s - 1.0).abs() < 0.002
            && (ox - tx).abs() < 0.002
            && (oy - ty).abs() < 0.002
        {
            (s, vs, ox, vox, oy, voy) = (1.0, 0.0, tx, 0.0, ty, 0.0);
        }
        let (kx, ky) = (s / bw, s / bh);
        rects.push(CameraKey {
            t_ms,
            rect: view_rect(input, kx, ky, ox, oy),
        });
    }
    rects
}

/// A destination is framed well enough to stay put while it sits in this central part of the
/// view (per axis, as a fraction of the view).
const COMFORT: f32 = 0.7;
/// Destinations framed together may spread over this much of the view.
const GROUP_FIT: f32 = 0.85;
/// Inside this much of the view a destination is in sight, if not comfortably.
const VISIBLE: f32 = 0.9;
/// A visit shorter than this to a destination in sight doesn't move the camera.
const BRIEF_MS: u64 = 1_200;
/// The pointer resting this long within `STOP_RADIUS` is somewhere it went.
const DWELL_MS: u64 = 250;
/// In crop heights.
const STOP_RADIUS: f32 = 0.02;
/// A pointer moving without stopping gets a destination this often, so a long slow move is
/// framed ahead in steps rather than left to drift out of view.
const WAYPOINT_MS: u64 = 900;
/// Destinations this soon after one are framed with it while they fit.
const GROUP_MS: u64 = 1_500;
/// A move never starts this soon after the user acted where the camera is.
const AFTER_ACTION_MS: u64 = 150;
/// The pointer is looked at this often to find where it stops.
const GRID_MS: u64 = 50;

/// Somewhere the pointer goes: where it rests or acts, or a point along a long move. Crop space.
#[derive(Clone, Copy, Debug)]
struct Dest {
    arrive: u64,
    depart: u64,
    rect: Rect,
    /// When the user acted there (a click, drag or mark ended).
    acted: Option<u64>,
}

fn crop_aspect(input: &Input) -> f32 {
    let (cw, ch) = (input.crop[2] - input.crop[0], input.crop[3] - input.crop[1]);
    (cw * input.aspect / ch.max(1e-6)).max(1e-6)
}

fn centre(r: Rect) -> [f32; 2] {
    [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
}

/// How long the pointer stays near `at` from `from`, up to `BRIEF_MS`.
fn stay(input: &Input, at: [f32; 2], from: u64) -> u64 {
    let ca = crop_aspect(input);
    (from..from + BRIEF_MS)
        .step_by(GRID_MS as usize)
        .find(|&t| {
            cursor_at(input, t)
                .is_some_and(|p| ((p[0] - at[0]) * ca).hypot(p[1] - at[1]) > 3.0 * STOP_RADIUS)
        })
        .map_or(BRIEF_MS, |t| t - from)
}

/// Where the pointer goes, in time order: its stops, the activity, and waypoints on long moves.
fn destinations(input: &Input) -> Vec<Dest> {
    let ca = crop_aspect(input);
    let grid: Vec<(u64, [f32; 2])> = (0..=input.duration_ms / GRID_MS)
        .filter_map(|k| cursor_at(input, k * GRID_MS).map(|p| (k * GRID_MS, p)))
        .collect();
    let mut stops: Vec<Dest> = Vec::new();
    let mut i = 0;
    while i < grid.len() {
        let (t0, p0) = grid[i];
        let (mut sum, mut n) = (p0, 1.0_f32);
        let mut j = i + 1;
        while let Some(&(_, p)) = grid.get(j) {
            let mean = [sum[0] / n, sum[1] / n];
            if ((p[0] - mean[0]) * ca).hypot(p[1] - mean[1]) > STOP_RADIUS {
                break;
            }
            sum = [sum[0] + p[0], sum[1] + p[1]];
            n += 1.0;
            j += 1;
        }
        let t1 = grid[j - 1].0;
        if t1 - t0 >= DWELL_MS {
            let c = [sum[0] / n, sum[1] / n];
            stops.push(Dest {
                arrive: t0,
                depart: t1,
                rect: [c[0], c[1], c[0], c[1]],
                acted: None,
            });
            i = j;
        } else {
            i += 1;
        }
    }
    let mut out = stops.clone();
    if let (Some(&(first, _)), Some(&(last, _))) = (grid.first(), grid.last()) {
        let mut from = first;
        let rests = stops.iter().map(|s| (s.arrive, s.depart));
        for (arrive, depart) in rests.chain(std::iter::once((last, last))) {
            let mut t = from + WAYPOINT_MS;
            while t + WAYPOINT_MS / 3 < arrive {
                if let Some(p) = cursor_at(input, t) {
                    out.push(Dest {
                        arrive: t,
                        depart: t,
                        rect: [p[0], p[1], p[0], p[1]],
                        acted: None,
                    });
                }
                t += WAYPOINT_MS;
            }
            from = depart;
        }
    }
    for f in input
        .focuses
        .iter()
        .filter(|f| center_in(input.crop, f.rect))
    {
        let t1 = f.t1.max(f.t0);
        out.push(Dest {
            arrive: f.t0,
            depart: t1,
            rect: to_crop(input.crop, f.rect),
            acted: Some(t1),
        });
    }
    out.sort_by_key(|d| d.arrive);
    out
}

/// Minimum-jerk ease: no velocity or acceleration at either end.
fn ease(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * u * (10.0 - u * (15.0 - 6.0 * u))
}

/// One change of a camera value, eased over `dur` ms from `start` (0 is a cut). A value is the
/// sum of its steps, so a move that begins before the last one ends blends into it without a
/// jolt.
#[derive(Clone, Copy, Debug)]
struct Step {
    start: f64,
    dur: f64,
    delta: f64,
}

fn value(initial: f64, steps: &[Step], t: f64) -> f64 {
    steps.iter().fold(initial, |v, s| {
        let u = if s.dur <= 0.0 {
            if t >= s.start { 1.0 } else { 0.0 }
        } else {
            ease((t - s.start) / s.dur)
        };
        v + s.delta * u
    })
}

/// A long pan pulls back by `depth` (log scale) at its middle and none at its ends, so both
/// places stay in sight on the way.
#[derive(Clone, Copy, Debug)]
struct Dip {
    start: f64,
    dur: f64,
    depth: f64,
}

fn dip(dips: &[Dip], t: f64) -> f64 {
    dips.iter()
        .map(|d| {
            let u = ((t - d.start) / d.dur).clamp(0.0, 1.0);
            d.depth * (4.0 * u * (1.0 - u)).powi(3)
        })
        .sum()
}

/// Room kept around a framed block, as a fraction of the view.
const ROOM: f32 = 0.06;
/// The view may widen to this much of the zoom (scale × 0.85) to take in one more layer around
/// what it frames.
const WIDEN: f32 = 0.85;
/// How far the view may be nudged so its edges fall in gutters, as a fraction of the view.
const NUDGE: f32 = 0.12;
/// How far it may move to take in what's left between it and the recording's edge (a toolbar,
/// a tab bar, the menu bar), as a fraction of the view.
const EDGE_REACH: f32 = 0.3;

fn within(c: [f32; 2], r: Rect, h: [f32; 2], fraction: f32) -> bool {
    (0..2).all(|a| {
        (r[a] - c[a]).abs() <= fraction * h[a] && (r[a + 2] - c[a]).abs() <= fraction * h[a]
    })
}

fn contains(outer: Rect, inner: Rect) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

fn area(r: &Rect) -> f32 {
    (r[2] - r[0]) * (r[3] - r[1])
}

/// How a view frames something: where it's centred (crop space), what part of the zoom's scale
/// it uses (1, or down to `WIDEN` to take in more), and what it frames.
#[derive(Clone, Copy, Debug)]
struct Shot {
    focus: [f32; 2],
    factor: f32,
    framed: Rect,
}

/// `c` moved so a view of half size `h` around it stays inside the crop; a view as large as the
/// crop is centred (`f32::clamp` panics when `h` is over half).
fn inside(c: f32, h: f32) -> f32 {
    if h < 0.5 { c.clamp(h, 1.0 - h) } else { 0.5 }
}

/// How to frame `target` (crop space) at `t` with a view of half size `h`. With the recording's
/// layout: on the largest block around it that fits with `ROOM` to spare, or the next one out if
/// widening to `WIDEN` takes it in; then each axis nudged (up to `NUDGE`) so the view's edges fall
/// in gutters rather than through blocks, with room between them and what's kept, and onto the
/// recording's own edge when that's close.
fn compose(input: &Input, t: u64, target: Rect, h: [f32; 2]) -> Shot {
    let clamp = |c: [f32; 2], h: [f32; 2]| [inside(c[0], h[0]), inside(c[1], h[1])];
    let plain = Shot {
        focus: clamp(centre(target), h),
        factor: 1.0,
        framed: target,
    };
    // Without the recording's layout, only where the pointer goes.
    let Some(layout) = input.layout else {
        return plain;
    };
    let blocks: Vec<Rect> = layout
        .page(t)
        .map(|page| page.blocks.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|b| to_crop(input.crop, b.rect))
        .filter(|r| r[2] - r[0] > 1e-4 && r[3] - r[1] > 1e-4)
        .collect();
    let view = [2.0 * h[0], 2.0 * h[1]];
    // The part of the zoom a block needs to fit with room around it.
    let needs = |b: &Rect| {
        (0..2)
            .map(|a| (view[a] * (1.0 - 2.0 * ROOM) / (b[a + 2] - b[a]).max(1e-6)).min(1.0))
            .fold(1.0_f32, f32::min)
    };
    let c = centre(target);
    let mut around: Vec<&Rect> = blocks
        .iter()
        .filter(|b| b[0] <= c[0] && c[0] <= b[2] && b[1] <= c[1] && c[1] <= b[3])
        .collect();
    around.sort_by(|a, b| area(a).total_cmp(&area(b)));
    let pick = match around.iter().rposition(|b| needs(b) >= 1.0) {
        Some(i) => around
            .get(i + 1)
            .filter(|b| needs(b) >= WIDEN)
            .or(around.get(i)),
        None => around.first().filter(|b| needs(b) >= WIDEN),
    };
    // Never wider than the widest view of the picture's shape: a 1:1 or 9:16 picture of a wide
    // recording is already as tall as the crop at scale 1, so a tall block can't widen it more.
    let base = base_view(input);
    let widest = (h[0] / (0.5 * base[0]))
        .max(h[1] / (0.5 * base[1]))
        .min(1.0);
    let mut shot = plain;
    if let Some(&&b) = pick {
        let factor = needs(&b).max(widest);
        let wider = [h[0] / factor, h[1] / factor];
        let focus = clamp(centre(b), wider);
        if within(focus, target, wider, VISIBLE) {
            shot = Shot {
                focus,
                factor,
                framed: union(b, target),
            };
        }
    }

    let hv = [h[0] / shot.factor, h[1] / shot.factor];
    let view = [2.0 * hv[0], 2.0 * hv[1]];
    for axis in 0..2 {
        let other = 1 - axis;
        let aim = shot.focus;
        let (olo, ohi) = (aim[other] - hv[other], aim[other] + hv[other]);
        let (near_lo, near_hi) = (
            aim[axis] - hv[axis] - NUDGE * view[axis],
            aim[axis] + hv[axis] + NUDGE * view[axis],
        );
        // Blocks along this axis's edges that could be kept whole or left out.
        let edges: Vec<(f32, f32, f32)> = blocks
            .iter()
            .filter(|b| b[axis + 2] - b[axis] < 0.9 * view[axis])
            .filter(|b| b[axis + 2] > near_lo && b[axis] < near_hi)
            .filter_map(|b| {
                let overlap = b[other + 2].min(ohi) - b[other].max(olo);
                (overlap > 0.0).then_some((b[axis], b[axis + 2], overlap / view[other]))
            })
            .collect();
        let pad = 0.015 * view[axis];
        let cost = |at: f32| {
            let (lo, hi) = (at - hv[axis], at + hv[axis]);
            let mut cost = 0.25 * (at - aim[axis]).abs() / view[axis];
            for &(a, z, weight) in &edges {
                let (a, z) = (a - pad, z + pad);
                for edge in [lo, hi] {
                    if a < edge && edge < z {
                        cost += weight * ((edge - a).min(z - edge) / view[axis] + 0.02);
                    }
                }
            }
            // What's left out between the view and the recording's edge, when that's near
            // where it's aimed.
            let near = [aim[axis] - hv[axis], 1.0 - aim[axis] - hv[axis]]
                .map(|sliver| sliver < EDGE_REACH * view[axis]);
            for (sliver, near) in [lo, 1.0 - hi].into_iter().zip(near) {
                if near && sliver > 1e-4 {
                    cost += sliver / view[axis] + 0.02;
                }
            }
            cost
        };
        const STEPS: i32 = 24;
        let best = (-STEPS..=STEPS)
            .map(|k| {
                inside(
                    aim[axis] + NUDGE * view[axis] * k as f32 / STEPS as f32,
                    hv[axis],
                )
            })
            .chain([inside(0.0, hv[axis]), inside(1.0, hv[axis])])
            .filter(|&at| (at - aim[axis]).abs() <= EDGE_REACH * view[axis] + 1e-6)
            .filter(|&at| {
                let mut v = aim;
                v[axis] = at;
                within(v, target, hv, VISIBLE)
            })
            .min_by(|a, b| cost(*a).total_cmp(&cost(*b)));
        if let Some(at) = best {
            shot.focus[axis] = at;
        }
    }
    shot
}

/// The moves planned so far, as eased steps.
struct Moves {
    focus: [Vec<Step>; 2],
    /// The view's share of the zoom, in log scale (0, or negative to widen).
    widen: Vec<Step>,
    dips: Vec<Dip>,
    cur: [f32; 2],
    factor: f32,
    framed: Rect,
}

impl Moves {
    /// Moves to `shot` over `(start, dur)`; `half` is the zoom's view and `scale` its scale.
    fn to(&mut self, shot: Shot, (start, dur): (f64, f64), half: [f32; 2], scale: f32) {
        self.framed = shot.framed;
        let change = f64::from(shot.factor).ln() - f64::from(self.factor).ln();
        if change.abs() > 1e-3 {
            self.widen.push(Step {
                start,
                dur,
                delta: change,
            });
            self.factor = shot.factor;
        }
        let delta = [shot.focus[0] - self.cur[0], shot.focus[1] - self.cur[1]];
        if delta.iter().all(|d| d.abs() < 1e-4) {
            return;
        }
        for axis in 0..2 {
            self.focus[axis].push(Step {
                start,
                dur,
                delta: f64::from(delta[axis]),
            });
        }
        let views = (delta[0].abs() / (2.0 * half[0])).max(delta[1].abs() / (2.0 * half[1]));
        if dur > 0.0 && scale > 1.0 && views > 0.9 {
            self.dips.push(Dip {
                start,
                dur,
                depth: (0.5 * f64::from(1.0 + views).ln()).min(f64::from(scale).ln()),
            });
        }
        self.cur = shot.focus;
    }
}

/// `Follow::Ahead`. The whole recording is known, so the camera is planned from where the
/// pointer is going: it holds still while each place the pointer rests or acts stays in the
/// central `COMFORT` of the view (or inside what the view framed), and when one won't, it frames
/// that place (with whatever comes within `GROUP_MS` that fits, and the design around it:
/// `compose`) in a move that starts `lead_ms` before the pointer leaves and lasts about as long
/// as its trip, at least 0.75 and at most 1.75 of `duration_s`.
fn ahead(input: &Input, params: &Params, zooms: &[Zoom]) -> Vec<CameraKey> {
    let base = base_view(input);
    let (bw, bh) = (base[0] as f64, base[1] as f64);
    let move_ms = params.duration_s.max(0.05) * 1_000.0;
    let scale_of = |t: u64| {
        zooms
            .iter()
            .rposition(|z| z.start <= t)
            .filter(|&i| t < zooms[i].end)
            .map_or(1.0, |i| zooms[i].scale.max(1.0))
    };
    // The zoom eases in log space, so zooming in and out read as the same speed.
    let mut scale_steps = Vec::new();
    let mut level = 0.0_f64;
    let mut changes: Vec<u64> = zooms.iter().flat_map(|z| [z.start, z.end]).collect();
    changes.sort_unstable();
    changes.dedup();
    for t in changes {
        let target = f64::from(scale_of(t)).ln();
        if (target - level).abs() > 1e-6 {
            scale_steps.push(Step {
                start: t as f64,
                dur: move_ms,
                delta: target - level,
            });
            level = target;
        }
    }
    let half = |t: u64| {
        let s = scale_of(t);
        [0.5 * base[0] / s, 0.5 * base[1] / s]
    };
    let wide = |h: [f32; 2]| h[0] >= 0.4999 && h[1] >= 0.4999;
    let frame = |c: [f32; 2], h: [f32; 2]| [inside(c[0], h[0]), inside(c[1], h[1])];
    let full_base = base[0] >= 0.999 && base[1] >= 0.999;

    let dests = destinations(input);
    let first = dests
        .first()
        .map(|d| centre(d.rect))
        .or_else(|| cursor_at(input, 0))
        .unwrap_or([0.5, 0.5]);
    let initial = frame(first, half(0));
    let mut moves = Moves {
        focus: [Vec::new(), Vec::new()],
        widen: Vec::new(),
        dips: Vec::new(),
        cur: initial,
        factor: 1.0,
        framed: [initial[0], initial[1], initial[0], initial[1]],
    };
    let mut zone_start = 0_u64;
    // Destinations framed with an earlier one need no move of their own.
    let mut framed_to = 0_usize;

    // When to move for the pointer arriving at `arrive` (the `i`th destination or later): a
    // little before it leaves the last place, never while the user is still acting there, never
    // before `floor`, and for about as long as its trip.
    let timing = |i: usize, arrive: u64, floor: u64| {
        let before = &dests[..i];
        let left = before
            .iter()
            .map(|e| e.depart)
            .filter(|&t| t <= arrive)
            .max()
            .unwrap_or(0);
        let acted = before
            .iter()
            .filter_map(|e| e.acted)
            .filter(|&t| t <= arrive)
            .max();
        let mut start = left.saturating_sub(params.lead_ms).max(floor);
        if let Some(acted) = acted {
            start = start.max(acted + AFTER_ACTION_MS);
        }
        let start = start.min(arrive) as f64;
        let dur = (arrive as f64 - start).clamp(0.75 * move_ms, 1.75 * move_ms);
        (start, dur)
    };

    // Zoom starts come before destinations at the same time.
    let mut events: Vec<(u64, bool, usize)> = zooms
        .iter()
        .enumerate()
        .map(|(i, z)| (z.start, false, i))
        .chain(dests.iter().enumerate().map(|(i, d)| (d.arrive, true, i)))
        .collect();
    events.sort_by_key(|e| (e.0, e.1));
    for (t, is_dest, i) in events {
        let h = half(t);
        if wide(h) {
            continue;
        }
        if !is_dest {
            let floor = zone_start;
            zone_start = t;
            let z = zooms[i];
            let c = to_crop(
                input.crop,
                [z.center[0], z.center[1], z.center[0], z.center[1]],
            );
            let point = [c[0], c[1], c[0], c[1]];
            // From the whole picture, the focus doesn't show: start the zoom on its place.
            let cut = full_base && value(0.0, &scale_steps, t as f64).exp() < 1.002;
            // From another zoom, pan as for the pointer getting there.
            let to = frame([c[0], c[1]], h);
            let arrival = dests
                .iter()
                .enumerate()
                .filter(|(_, d)| d.arrive + GROUP_MS >= t && d.arrive < z.end)
                .find(|(_, d)| within(to, d.rect, h, COMFORT));
            let when = match arrival {
                _ if cut => (t as f64, 0.0),
                Some((j, d)) => timing(j, d.arrive, floor),
                None => (t as f64, move_ms),
            };
            let seen = arrival.map_or(t, |(_, d)| d.arrive.max(t));
            moves.to(compose(input, seen, point, h), when, h, scale_of(t));
            continue;
        }
        let d = dests[i];
        let hv = [h[0] / moves.factor, h[1] / moves.factor];
        let settled = within(moves.cur, d.rect, hv, COMFORT)
            || (i <= framed_to && within(moves.cur, d.rect, hv, GROUP_FIT))
            || (contains(moves.framed, d.rect) && within(moves.cur, d.rect, hv, VISIBLE));
        // A short visit to something already in view isn't worth a move either.
        if settled
            || (within(moves.cur, d.rect, hv, VISIBLE)
                && stay(input, centre(d.rect), d.arrive) < BRIEF_MS)
        {
            continue;
        }
        let mut group = d.rect;
        framed_to = i;
        for (j, e) in dests.iter().enumerate().skip(i + 1) {
            if e.arrive > d.arrive + GROUP_MS || scale_of(e.arrive) != scale_of(d.arrive) {
                break;
            }
            let u = union(group, e.rect);
            if u[2] - u[0] > 2.0 * GROUP_FIT * h[0] || u[3] - u[1] > 2.0 * GROUP_FIT * h[1] {
                break;
            }
            (group, framed_to) = (u, j);
        }
        let when = timing(i, d.arrive, zone_start);
        moves.to(compose(input, d.arrive, group, h), when, h, scale_of(t));
    }

    let frames = (input.duration_ms as f64 / STEP_MS).ceil() as usize + 1;
    (0..frames)
        .map(|k| {
            let t_ms = k as f64 * STEP_MS;
            let s = (value(0.0, &scale_steps, t_ms) + value(0.0, &moves.widen, t_ms)
                - dip(&moves.dips, t_ms))
            .exp()
            .max(1.0);
            let fx = value(f64::from(initial[0]), &moves.focus[0], t_ms);
            let fy = value(f64::from(initial[1]), &moves.focus[1], t_ms);
            let (kx, ky) = (s / bw, s / bh);
            let ox = (0.5 - kx * fx).clamp(1.0 - kx, 0.0);
            let oy = (0.5 - ky * fy).clamp(1.0 - ky, 0.0);
            CameraKey {
                t_ms,
                rect: view_rect(input, kx, ky, ox, oy),
            }
        })
        .collect()
}

/// Drops a key whose rectangle equals both neighbours'.
fn thin(keys: Vec<CameraKey>) -> Vec<CameraKey> {
    let same = |a: &Rect, b: &Rect| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let mut out: Vec<CameraKey> = Vec::with_capacity(keys.len());
    for (i, key) in keys.iter().enumerate() {
        let flat = i > 0
            && i + 1 < keys.len()
            && same(&keys[i - 1].rect, &key.rect)
            && same(&key.rect, &keys[i + 1].rect);
        if !flat {
            out.push(*key);
        }
    }
    out
}

/// The rectangle at `t_ms`, interpolating between keys (what the helper does per frame).
#[cfg(test)]
pub fn rect_at(keys: &[CameraKey], t_ms: f64) -> Rect {
    let after = keys.partition_point(|k| k.t_ms <= t_ms);
    if after == 0 {
        return keys[0].rect;
    }
    let Some(next) = keys.get(after) else {
        return keys[after - 1].rect;
    };
    let prev = keys[after - 1];
    let f = ((t_ms - prev.t_ms) / (next.t_ms - prev.t_ms)) as f32;
    std::array::from_fn(|i| prev.rect[i] + (next.rect[i] - prev.rect[i]) * f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Rect = [0.0, 0.0, 1.0, 1.0];

    fn click(t: u64, x: f32, y: f32) -> Focus {
        Focus {
            t0: t,
            t1: t,
            rect: [x, y, x, y],
        }
    }

    fn input<'a>(
        duration_ms: u64,
        crop: Rect,
        focuses: &'a [Focus],
        cursor: &'a [(u64, f32, f32)],
    ) -> Input<'a> {
        Input {
            duration_ms,
            crop,
            aspect: 16.0 / 9.0,
            out_aspect: None,
            focuses,
            cursor,
            scrolls: &[],
            layout: None,
        }
    }

    fn scale_at(keys: &[CameraKey], t: f64) -> f32 {
        let r = rect_at(keys, t);
        1.0 / (r[2] - r[0])
    }

    fn centre_at(keys: &[CameraKey], t: f64) -> [f32; 2] {
        let r = rect_at(keys, t);
        [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
    }

    #[test]
    fn zooms_in_on_a_click_holds_and_eases_out() {
        let focuses = [click(5_000, 0.7, 0.3)];
        let keys = plan(&input(14_000, FULL, &focuses, &[]));
        assert!((scale_at(&keys, 0.0) - 1.0).abs() < 1e-4);
        assert!(
            (scale_at(&keys, 4_000.0) - 1.0).abs() < 0.02,
            "no zoom early"
        );
        let mid = scale_at(&keys, 5_000.0);
        assert!(
            mid > 1.2 && mid < ZOOM_SCALE,
            "zoom is under way at the click: {mid}"
        );
        assert!(scale_at(&keys, 6_500.0) > ZOOM_SCALE - 0.02, "arrived");
        let at_hold = scale_at(&keys, 7_400.0);
        assert!(
            at_hold > ZOOM_SCALE - 0.02,
            "held until the hold ends: {at_hold}"
        );
        let c = centre_at(&keys, 6_500.0);
        assert!(
            (c[0] - 0.7).abs() < 0.03 && (c[1] - 0.3).abs() < 0.05,
            "centred on the click: {c:?}"
        );
        assert!(scale_at(&keys, 8_500.0) < ZOOM_SCALE - 0.1, "easing out");
        assert!(
            (scale_at(&keys, 13_000.0) - 1.0).abs() < 1e-3,
            "back to the full crop"
        );
        assert_eq!(rect_at(&keys, 13_900.0), FULL);
    }

    #[test]
    fn nearby_activity_shares_one_zoom_until_after_the_last() {
        let focuses = [
            click(5_000, 0.50, 0.50),
            click(6_800, 0.55, 0.52),
            click(8_500, 0.52, 0.48),
        ];
        let keys = plan(&input(16_000, FULL, &focuses, &[]));
        let floor = (6_000..11_000)
            .step_by(100)
            .map(|t| scale_at(&keys, t as f64))
            .fold(f32::MAX, f32::min);
        assert!(
            floor > ZOOM_SCALE - 0.02,
            "never eases out between clicks: {floor}"
        );
        assert!(scale_at(&keys, 13_500.0) < 1.15, "eases out after the last");
    }

    #[test]
    fn distant_activity_retargets_without_zooming_out() {
        let focuses = [click(5_000, 0.2, 0.3), click(7_000, 0.8, 0.7)];
        let keys = plan(&input(14_000, FULL, &focuses, &[]));
        let floor = (6_000..9_000)
            .step_by(50)
            .map(|t| scale_at(&keys, t as f64))
            .fold(f32::MAX, f32::min);
        assert!(
            floor > MIN_ZOOM_SCALE,
            "stays zoomed while panning across: {floor}"
        );
        let c = centre_at(&keys, 9_000.0);
        assert!(c[0] > 0.65, "ends on the second click: {c:?}");
    }

    #[test]
    fn spread_out_activity_is_left_unzoomed() {
        let focuses = [Focus {
            t0: 3_000,
            t1: 5_000,
            rect: [0.05, 0.1, 0.95, 0.9],
        }];
        let keys = plan(&input(9_000, FULL, &focuses, &[]));
        assert!(keys.iter().all(|k| k.rect == FULL));
    }

    #[test]
    fn a_wide_gesture_pulls_a_held_zoom_back_out() {
        let focuses = [
            click(3_000, 0.5, 0.5),
            Focus {
                t0: 4_000,
                t1: 4_500,
                rect: [0.05, 0.1, 0.95, 0.9],
            },
        ];
        let keys = plan(&input(12_000, FULL, &focuses, &[]));
        assert!(scale_at(&keys, 3_900.0) > 1.6);
        assert!(
            scale_at(&keys, 6_500.0) < 1.05,
            "wide again for the wide activity"
        );
    }

    #[test]
    fn does_not_zoom_while_the_cursor_travels_fast() {
        // Sweeping from the left edge to the click in 0.8 s (≈ 1.1 crop widths per second).
        let cursor: Vec<(u64, f32, f32)> = (0..=12)
            .map(|i| (2_300 + i * 67, 0.1 + 0.8 * i as f32 / 12.0, 0.5))
            .collect();
        let focuses = [click(3_100, 0.9, 0.5)];
        let keys = plan(&input(9_000, FULL, &focuses, &cursor));
        for t in (2_300..3_100).step_by(50) {
            assert!(
                scale_at(&keys, t as f64) < 1.02,
                "zoomed at {t} ms during fast travel: {}",
                scale_at(&keys, t as f64)
            );
        }
        assert!(
            scale_at(&keys, 4_800.0) > ZOOM_SCALE - 0.05,
            "zooms once there"
        );

        // The same click with a slow approach zooms ahead of it.
        let slow: Vec<(u64, f32, f32)> = (0..=12)
            .map(|i| (2_300 + i * 67, 0.85 + 0.05 * i as f32 / 12.0, 0.5))
            .collect();
        let keys = plan(&input(9_000, FULL, &focuses, &slow));
        assert!(scale_at(&keys, 3_100.0) > 1.3, "zoom leads a calm click");
    }

    #[test]
    fn follows_the_cursor_only_outside_the_safe_zone() {
        let focuses = [click(2_000, 0.5, 0.5)];
        let fidget: Vec<(u64, f32, f32)> = (0..30)
            .map(|i| (2_500 + i * 66, 0.5 + 0.02 * (i as f32 * 0.7).sin(), 0.5))
            .collect();
        let keys = plan(&input(8_000, FULL, &focuses, &fidget));
        let c = centre_at(&keys, 4_000.0);
        assert!(
            (c[0] - 0.5).abs() < 0.01,
            "small movement doesn't pan: {c:?}"
        );

        // Drifting right slowly (0.25 crop widths per second) pulls the view along.
        let drift: Vec<(u64, f32, f32)> = (0..=24)
            .map(|i| (2_500 + i * 66, 0.5 + 0.0165 * i as f32, 0.5))
            .collect();
        let keys = plan(&input(8_000, FULL, &focuses, &drift));
        let c = centre_at(&keys, 4_500.0);
        assert!(
            c[0] > 0.55,
            "follows a cursor that leaves the safe zone: {c:?}"
        );
        let r = rect_at(&keys, 4_500.0);
        assert!(r[2] <= 1.0 + 1e-5 && r[0] >= -1e-5);
    }

    #[test]
    fn rects_stay_inside_the_crop_at_the_edges() {
        let crop = [0.2, 0.1, 0.9, 0.8];
        let focuses = [
            click(2_000, 0.89, 0.79),
            click(5_000, 0.21, 0.11),
            click(8_000, 0.55, 0.45),
        ];
        let keys = plan(&input(14_000, crop, &focuses, &[]));
        for key in &keys {
            let r = key.rect;
            assert!(r[0] >= crop[0] - 1e-5 && r[1] >= crop[1] - 1e-5, "{r:?}");
            assert!(r[2] <= crop[2] + 1e-5 && r[3] <= crop[3] + 1e-5, "{r:?}");
            let aspect = (r[2] - r[0]) / (r[3] - r[1]);
            let want = (crop[2] - crop[0]) / (crop[3] - crop[1]);
            assert!((aspect - want).abs() < 1e-3, "aspect {aspect} vs {want}");
        }
    }

    #[test]
    fn activity_outside_the_crop_does_not_move_the_camera() {
        let crop = [0.0, 0.0, 0.5, 0.5];
        let focuses = [click(2_000, 0.9, 0.9)];
        let keys = plan(&input(6_000, crop, &focuses, &[]));
        assert!(keys.iter().all(|k| k.rect == crop));
    }

    #[test]
    fn the_camera_moves_smoothly_and_never_overshoots() {
        let focuses = [
            click(3_000, 0.3, 0.3),
            click(4_000, 0.7, 0.6),
            click(12_000, 0.5, 0.5),
        ];
        let keys = plan(&input(20_000, FULL, &focuses, &[]));
        let mut previous = rect_at(&keys, 0.0);
        let mut biggest = 0.0_f32;
        let mut jerk = 0.0_f32;
        let mut last_step = [0.0_f32; 4];
        let mut t = 0.0;
        while t < 20_000.0 {
            let r = rect_at(&keys, t);
            let delta: [f32; 4] = std::array::from_fn(|i| r[i] - previous[i]);
            biggest = biggest.max(delta.iter().fold(0.0, |m, d| m.max(d.abs())));
            jerk = jerk.max(
                (0..4)
                    .map(|i| (delta[i] - last_step[i]).abs())
                    .fold(0.0, f32::max),
            );
            last_step = delta;
            assert!(1.0 / (r[2] - r[0]) <= ZOOM_SCALE + 1e-3, "overshoot at {t}");
            previous = r;
            t += STEP_MS;
        }
        assert!(biggest < 0.02, "no frame jumps: {biggest}");
        assert!(jerk < 0.006, "velocity never snaps: {jerk}");
    }

    #[test]
    fn a_vertical_picture_of_a_wide_screen_follows_the_pointer() {
        // The pointer sits on the right; a 9:16 view of a 16:9 crop slides over to it.
        let cursor: Vec<(u64, f32, f32)> = (0..60).map(|i| (i * 100, 0.85, 0.5)).collect();
        let mut i = input(6_000, FULL, &[], &cursor);
        i.out_aspect = Some(9.0 / 16.0);
        let keys = plan(&i);
        let r = rect_at(&keys, 5_000.0);
        let width = r[2] - r[0];
        assert!((width - (9.0 / 16.0) / (16.0 / 9.0)).abs() < 1e-3, "{r:?}");
        assert!((r[3] - r[1] - 1.0).abs() < 1e-4, "full height: {r:?}");
        assert!(r[0] <= 0.85 && 0.85 <= r[2], "pointer in view: {r:?}");
        assert!(r[2] <= 1.0 + 1e-5);
    }

    #[test]
    fn a_scroll_ends_the_zoom_when_asked() {
        let focuses = [click(2_000, 0.5, 0.5)];
        let mut i = input(12_000, FULL, &focuses, &[]);
        let scrolls = [3_000];
        i.scrolls = &scrolls;
        let params = Params {
            zoom_out_on_scroll: true,
            ..Params::default()
        };
        let zooms = auto_zooms(&i, &params);
        assert_eq!(zooms.len(), 1);
        assert_eq!(zooms[0].end, 3_000, "eases out at the scroll");
        let keys = plan_with(&i, &params, &zooms);
        assert!(scale_at(&keys, 4_400.0) < 1.05);
        // Without the setting the zoom holds as before.
        let held = plan(&i);
        assert!(scale_at(&held, 4_400.0) > ZOOM_SCALE - 0.05);
    }

    #[test]
    fn follow_modes() {
        let focuses = [click(2_000, 0.5, 0.5)];
        let drift: Vec<(u64, f32, f32)> = (0..=24)
            .map(|i| (2_500 + i * 66, 0.5 + 0.0165 * i as f32, 0.5))
            .collect();
        let i = input(8_000, FULL, &focuses, &drift);
        let centre = |follow| {
            let params = Params {
                follow,
                ..Params::default()
            };
            centre_at(&plan_with(&i, &params, &auto_zooms(&i, &params)), 5_000.0)[0]
        };
        let (still, dead, center) = (
            centre(Follow::Still),
            centre(Follow::DeadZone),
            centre(Follow::Center),
        );
        assert!((still - 0.5).abs() < 0.01, "still holds: {still}");
        assert!(dead > 0.55 && center > dead, "{dead} < {center}");
    }

    #[test]
    fn hand_placed_zooms_drive_the_camera() {
        let i = input(10_000, FULL, &[], &[]);
        let zooms = [Zoom {
            start: 3_000,
            end: 6_000,
            scale: 2.5,
            center: [0.25, 0.75],
            anchor: None,
        }];
        let keys = plan_with(&i, &Params::default(), &zooms);
        assert!((scale_at(&keys, 5_500.0) - 2.5).abs() < 0.02);
        let c = centre_at(&keys, 5_500.0);
        assert!(
            (c[0] - 0.25).abs() < 0.03 && (c[1] - 0.75).abs() < 0.03,
            "{c:?}"
        );
        assert!(scale_at(&keys, 9_500.0) < 1.02);
    }

    fn ahead() -> Params {
        Params {
            follow: Follow::Ahead,
            ..Params::default()
        }
    }

    /// Rests at each point until the next leg's `leave`, then moves straight there in `ms`.
    fn path(start: [f32; 2], legs: &[(u64, u64, [f32; 2])]) -> Vec<(u64, f32, f32)> {
        let mut out = vec![(0, start[0], start[1])];
        let mut at = start;
        for &(leave, ms, to) in legs {
            out.push((leave, at[0], at[1]));
            let n = (ms / 16).max(1);
            for i in 1..=n {
                let f = i as f32 / n as f32;
                out.push((
                    leave + ms * i / n,
                    at[0] + (to[0] - at[0]) * f,
                    at[1] + (to[1] - at[1]) * f,
                ));
            }
            at = to;
        }
        out
    }

    fn held(scale: f32, center: [f32; 2]) -> [Zoom; 1] {
        [Zoom {
            start: 0,
            end: 60_000,
            scale,
            center,
            anchor: None,
        }]
    }

    #[test]
    fn ahead_moves_to_where_the_pointer_goes_before_it_gets_there() {
        let cursor = path([0.25, 0.5], &[(3_000, 300, [0.75, 0.5])]);
        let i = input(8_000, FULL, &[], &cursor);
        let zooms = held(2.0, [0.25, 0.5]);
        let keys = plan_with(&i, &ahead(), &zooms);
        assert!((centre_at(&keys, 2_500.0)[0] - 0.25).abs() < 1e-3, "still");
        let leaving = centre_at(&keys, 2_980.0)[0];
        assert!(
            leaving > 0.27,
            "moving before the pointer leaves: {leaving}"
        );
        let arrived = centre_at(&keys, 3_330.0)[0];
        assert!((arrived - 0.75).abs() < 0.01, "there with it: {arrived}");
        assert!(scale_at(&keys, 2_990.0) < 1.7, "a long pan pulls back");
        assert!((scale_at(&keys, 3_500.0) - 2.0).abs() < 1e-3);
        // Following loosely, the camera is still on its way.
        let loose = plan_with(&i, &Params::default(), &zooms);
        assert!(centre_at(&loose, 3_330.0)[0] < arrived - 0.1);
    }

    #[test]
    fn ahead_holds_still_while_the_pointer_stays_in_view() {
        let cursor = path(
            [0.5, 0.5],
            &[
                (1_000, 200, [0.6, 0.55]),
                (2_500, 300, [0.42, 0.45]),
                (4_000, 150, [0.55, 0.6]),
                (6_000, 400, [0.45, 0.42]),
            ],
        );
        let i = input(9_000, FULL, &[], &cursor);
        let keys = plan_with(&i, &ahead(), &held(2.0, [0.5, 0.5]));
        let at = rect_at(&keys, 1_000.0);
        for t in (1_000..9_000).step_by(50) {
            assert_eq!(rect_at(&keys, t as f64), at, "moved at {t}");
        }
    }

    #[test]
    fn ahead_lets_a_short_visit_in_sight_go() {
        // A moment near the top of the view, then on to the left: one move, not two.
        let cursor = path(
            [0.5, 0.5],
            &[(2_000, 200, [0.55, 0.30]), (2_700, 300, [0.15, 0.5])],
        );
        let i = input(7_000, FULL, &[], &cursor);
        let keys = plan_with(&i, &ahead(), &held(2.0, [0.5, 0.5]));
        let still = rect_at(&keys, 1_500.0);
        for t in (1_500..2_350).step_by(50) {
            assert_eq!(
                rect_at(&keys, t as f64),
                still,
                "moved for the visit at {t}"
            );
        }
        assert!(centre_at(&keys, 4_500.0)[0] < 0.3, "went on to the left");
    }

    #[test]
    fn ahead_frames_a_back_and_forth_in_one_move() {
        let (a, b) = ([0.3, 0.5], [0.62, 0.5]);
        let cursor = path(a, &[(2_000, 300, b), (3_000, 300, a)]);
        let i = input(8_000, FULL, &[], &cursor);
        let keys = plan_with(&i, &ahead(), &held(2.0, a));
        // Once the opening zoom has landed on `a`.
        let mut last = 0.0_f32;
        for t in (1_000..8_000).step_by(20) {
            let x = centre_at(&keys, t as f64)[0];
            assert!(x >= last - 1e-5, "turned back at {t}: {x} < {last}");
            last = x;
        }
        assert!((last - 0.46).abs() < 0.01, "both in view: {last}");
    }

    #[test]
    fn ahead_zooms_in_before_a_click_it_travels_to() {
        let cursor: Vec<(u64, f32, f32)> = (0..=12)
            .map(|i| (2_300 + i * 67, 0.1 + 0.8 * i as f32 / 12.0, 0.5))
            .collect();
        let focuses = [click(3_100, 0.9, 0.5)];
        let i = input(9_000, FULL, &focuses, &cursor);
        let params = ahead();
        let keys = plan_with(&i, &params, &auto_zooms(&i, &params));
        assert!(
            scale_at(&keys, 3_100.0) > 1.6,
            "{}",
            scale_at(&keys, 3_100.0)
        );
        assert!(centre_at(&keys, 3_100.0)[0] > 0.7);
    }

    #[test]
    fn ahead_moves_smoothly() {
        let focuses = [
            click(3_000, 0.3, 0.3),
            click(4_000, 0.7, 0.6),
            click(12_000, 0.5, 0.5),
        ];
        let cursor = path(
            [0.3, 0.3],
            &[(3_200, 400, [0.7, 0.6]), (11_000, 500, [0.5, 0.5])],
        );
        let i = input(20_000, FULL, &focuses, &cursor);
        let params = ahead();
        let keys = plan_with(&i, &params, &auto_zooms(&i, &params));
        let (mut previous, mut last_step) = (rect_at(&keys, 0.0), [0.0_f32; 4]);
        let (mut biggest, mut jerk) = (0.0_f32, 0.0_f32);
        let mut t = 0.0;
        while t < 20_000.0 {
            let r = rect_at(&keys, t);
            let delta: [f32; 4] = std::array::from_fn(|i| r[i] - previous[i]);
            biggest = biggest.max(delta.iter().fold(0.0, |m, d| m.max(d.abs())));
            jerk = jerk.max(
                (0..4)
                    .map(|i| (delta[i] - last_step[i]).abs())
                    .fold(0.0, f32::max),
            );
            assert!(r[0] >= -1e-5 && r[2] <= 1.0 + 1e-5, "{r:?}");
            (previous, last_step) = (r, delta);
            t += STEP_MS;
        }
        assert!(biggest < 0.03, "no frame jumps: {biggest}");
        assert!(jerk < 0.006, "velocity never snaps: {jerk}");
    }

    fn page(blocks: &[Rect]) -> super::super::layout::Layout {
        use super::super::layout::{Block, Layout, Page};
        Layout {
            pages: vec![Page {
                t: 0,
                blocks: blocks
                    .iter()
                    .map(|&rect| Block { rect, depth: 1 })
                    .collect(),
            }],
            ..Layout::default()
        }
    }

    /// The camera at 1.5 s, held at 2× on `at` with the pointer resting there.
    fn framed(at: [f32; 2], blocks: &[Rect]) -> (Rect, Rect) {
        let cursor = [(0, at[0], at[1])];
        let layout = page(blocks);
        let mut i = input(3_000, FULL, &[], &cursor);
        let plain = rect_at(&plan_with(&i, &ahead(), &held(2.0, at)), 1_500.0);
        i.layout = Some(&layout);
        (
            rect_at(&plan_with(&i, &ahead(), &held(2.0, at)), 1_500.0),
            plain,
        )
    }

    #[test]
    fn ahead_frames_the_card_around_where_the_pointer_goes() {
        let card = [0.35, 0.3, 0.65, 0.6];
        let (r, plain) = framed([0.4, 0.45], &[card]);
        assert!((centre(plain)[0] - 0.4).abs() < 1e-3, "{plain:?}");
        assert!(contains(r, card), "the whole card: {r:?}");
        assert!((centre(r)[0] - 0.5).abs() < 0.03, "centred on it: {r:?}");
    }

    #[test]
    fn ahead_widens_a_little_for_one_more_layer() {
        let button = [0.45, 0.45, 0.55, 0.55];
        let panel = [0.3, 0.3, 0.78, 0.7];
        let (r, _) = framed([0.5, 0.5], &[button, panel]);
        let scale = 1.0 / (r[2] - r[0]);
        assert!(scale < 1.95 && scale > 2.0 * WIDEN - 0.01, "{scale}");
        assert!(contains(r, panel), "the panel around the button: {r:?}");
    }

    #[test]
    fn ahead_keeps_its_edges_out_of_things() {
        // At 2× on the middle the right edge (0.75) would cut this block in half.
        let block = [0.70, 0.4, 0.80, 0.6];
        let (r, plain) = framed([0.5, 0.5], &[block]);
        assert!((plain[2] - 0.75).abs() < 1e-3);
        assert!(r[2] >= 0.80 || r[2] <= 0.70, "cut through it: {r:?}");
    }

    #[test]
    fn ahead_takes_in_the_edge_of_the_recording_when_close() {
        let (r, plain) = framed([0.28, 0.5], &[]);
        assert!((plain[0] - 0.03).abs() < 1e-3, "{plain:?}");
        assert!(r[0] < 1e-3, "out to the edge: {r:?}");
        // A fifth of a view from it still goes out to it; half a view doesn't.
        let (r, plain) = framed([0.36, 0.5], &[]);
        assert!(plain[0] > 0.1 && r[0] < 1e-3, "{plain:?} → {r:?}");
        let (r, plain) = framed([0.5, 0.5], &[]);
        assert!((r[0] - plain[0]).abs() < 1e-3, "{plain:?} → {r:?}");
    }

    #[test]
    fn a_tall_block_in_a_square_or_vertical_picture_keeps_the_view_inside() {
        // A block the crop's full height: widening to take it in would make a 1:1 view of a
        // 16:9 recording taller than the recording (it panicked in Studio on 1:1).
        let column = [0.3, 0.0, 0.7, 1.0];
        let row = [0.0, 0.3, 1.0, 0.7];
        for out in [None, Some(1.0), Some(9.0 / 16.0), Some(16.0 / 9.0)] {
            for scale in [1.02, 1.1, 1.5, 2.5] {
                for blocks in [[column, row], [row, column]] {
                    let at = [0.5, 0.5];
                    let cursor = [(0, at[0], at[1])];
                    let layout = page(&blocks);
                    let mut i = input(3_000, FULL, &[], &cursor);
                    i.out_aspect = out;
                    i.layout = Some(&layout);
                    for key in plan_with(&i, &ahead(), &held(scale, at)) {
                        let r = key.rect;
                        assert!(
                            r[0] >= -1e-3 && r[1] >= -1e-3 && r[2] <= 1.001 && r[3] <= 1.001,
                            "{out:?} at {scale}: {r:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn thinning_keeps_the_path() {
        let focuses = [click(2_000, 0.6, 0.4), click(7_000, 0.3, 0.6)];
        let i = input(12_000, FULL, &focuses, &[]);
        let all = dense(&i, &Params::default(), &auto_zooms(&i, &Params::default()));
        let keys = plan(&i);
        assert!(
            keys.len() < all.len(),
            "idle runs collapse: {} of {}",
            keys.len(),
            all.len()
        );
        assert_eq!(keys.first().unwrap().t_ms, 0.0);
        for key in &all {
            let r = rect_at(&keys, key.t_ms);
            assert!(
                (0..4).all(|j| (r[j] - key.rect[j]).abs() < 1e-4),
                "at {}",
                key.t_ms
            );
        }
    }
}
