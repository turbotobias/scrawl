//! A sky's light, measured once from its photograph: what a renderer needs to light a world with
//! it, the same way in every engine.
//!
//! - **The sun** (or a studio's brightest soft box): the light far brighter than the rest of the
//!   sky, within 25° of its brightest texel, is taken out of the picture (each texel there capped
//!   at 16 times the sky's mean) and given back as one directional light. It casts the shadows,
//!   and is not counted twice.
//! - **The ambient**: the rest of the sky's light on a surface facing any way, as nine spherical
//!   harmonic coefficients (irradiance over π: multiply by the albedo and it is the light seen).
//! - **The exposure**: everything scaled so a white floor under it gets the same light (`TARGET`)
//!   under every sky, as a photographer meters a product, unless that would burn out the horizon
//!   (a city at night, lamps over a dark field): then the horizon is held at `HORIZON` times the
//!   target and the subject is left darker, as a night is.
//!
//! Directions: y up; a texel at `u` (0..1 left to right) and `v` (0..1 top to bottom) looks along
//! azimuth `(u - 0.5)·2π` measured from -z toward +x, `v·π` down from straight up: the convention
//! `look_equirect_uv` in `shade.wgsl` reads back.

use serde::{Deserialize, Serialize};

/// Bumped when the bake changes, so a kept bake is made again.
pub const VERSION: u32 = 1;
/// The light on an upward-facing white surface after scaling: the sun's share plus the sky's.
pub const TARGET: f32 = 1.2;
/// The brightest the horizon's mean may be, as a share of `TARGET`.
pub const HORIZON: f32 = 1.25;
/// Texels near the sun above this many times the sky's mean luminance give the excess to it.
const CAP: f32 = 16.0;
/// How far from the brightest texel the sun's light is gathered.
const CONE_DEGREES: f32 = 25.0;

/// An equirectangular picture in linear light, row 0 at the top (straight up).
#[derive(Clone, Debug, PartialEq)]
pub struct Equirect {
    pub width: usize,
    pub height: usize,
    pub texels: Vec<[f32; 3]>,
}

impl Equirect {
    /// The direction texel (`x`, `y`) looks along, through its centre.
    pub fn direction(&self, x: usize, y: usize) -> [f32; 3] {
        let u = (x as f32 + 0.5) / self.width as f32;
        let v = (y as f32 + 0.5) / self.height as f32;
        direction(u, v)
    }
}

/// The direction at (`u`, `v`) of an equirectangular picture.
pub fn direction(u: f32, v: f32) -> [f32; 3] {
    let theta = v * std::f32::consts::PI;
    let phi = (u - 0.5) * std::f32::consts::TAU;
    let s = theta.sin();
    [s * phi.sin(), theta.cos(), -s * phi.cos()]
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sun {
    /// Toward the light, in the picture's frame (before any turn).
    pub dir: [f32; 3],
    /// Its light on a surface facing it, over π (multiply by the albedo and n·l).
    pub color: [f32; 3],
    /// How wide it is, radians (energy-weighted): a sun's is small, a soft box's broad.
    pub spread: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Light {
    pub version: u32,
    /// Multiply the photograph's texels by this.
    pub scale: f32,
    /// Before scaling, cap each texel within `cone` of `coneDir` at this luminance: the sun's
    /// excess, which `sun` now carries.
    pub cap: f32,
    pub cone_dir: [f32; 3],
    /// The cone's half-angle, as its cosine.
    pub cone: f32,
    pub sun: Sun,
    /// The ambient, scaled: `ambient(sh, n)` for a surface facing `n`.
    pub sh: [[f32; 3]; 9],
    /// The capped, scaled sky's mean straight up (within 30°), at the horizon (within 4°) and
    /// below (more than 30° down): for haze, fog and a floor's far colour.
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    pub ground: [f32; 3],
}

impl Light {
    /// The light on a white surface facing straight up: the sky's and the sun's, as metered.
    pub fn card(&self) -> [f32; 3] {
        let a = ambient(&self.sh, [0.0, 1.0, 0.0]);
        let s = self.sun.dir[1].max(0.0);
        [0, 1, 2].map(|i| a[i] + self.sun.color[i] * s)
    }

    /// What each channel is multiplied by to white-balance the light on that card: grey, as
    /// bright as it was.
    pub fn balance(&self) -> [f32; 3] {
        let card = self.card();
        let l = luma(card);
        card.map(|c| if c > 1e-9 { l / c } else { 1.0 })
    }

    /// The light as a camera white-balanced to it sees it: the sun and the sky each scaled by
    /// [`Light::balance`], so a white card facing up comes out grey and as bright as metered,
    /// while the shade stays bluer than the sun. For a renderer whose pictures are white-balanced
    /// already (PaceMap's map, drawn from photographs). `scale` is a texel's and stays as it is:
    /// a sky drawn balanced too is multiplied by the balance where it is drawn.
    pub fn balanced(&self) -> Light {
        let b = self.balance();
        let by = |c: [f32; 3]| [0, 1, 2].map(|i| c[i] * b[i]);
        Light {
            sun: Sun {
                color: by(self.sun.color),
                ..self.sun
            },
            sh: self.sh.map(by),
            zenith: by(self.zenith),
            horizon: by(self.horizon),
            ground: by(self.ground),
            ..*self
        }
    }
}

pub fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The nine real spherical harmonics at `n` (bands 0 to 2), as `look_ambient` in `shade.wgsl`
/// weighs them.
pub fn basis(n: [f32; 3]) -> [f32; 9] {
    let [x, y, z] = n;
    [
        0.282095,
        0.488603 * y,
        0.488603 * z,
        0.488603 * x,
        1.092548 * x * y,
        1.092548 * y * z,
        0.315392 * (3.0 * z * z - 1.0),
        1.092548 * x * z,
        0.546274 * (x * x - y * y),
    ]
}

/// The ambient light on a surface facing `n`.
pub fn ambient(sh: &[[f32; 3]; 9], n: [f32; 3]) -> [f32; 3] {
    let b = basis(n);
    let mut c = [0.0; 3];
    for (k, coeff) in sh.iter().enumerate() {
        for i in 0..3 {
            c[i] += coeff[i] * b[k];
        }
    }
    c.map(|v| v.max(0.0))
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l < 1e-12 {
        [0.0, 1.0, 0.0]
    } else {
        a.map(|v| v / l)
    }
}

/// The texel as the renderer draws it: capped near the sun, then scaled.
pub fn prepared(light: &Light, dir: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let l = luma(c);
    let k = if l > light.cap && dot(dir, light.cone_dir) >= light.cone {
        light.cap / l
    } else {
        1.0
    };
    c.map(|v| v * k * light.scale)
}

/// The picture as the renderer draws it.
pub fn prepare(e: &Equirect, light: &Light) -> Equirect {
    let mut texels = Vec::with_capacity(e.texels.len());
    for y in 0..e.height {
        for x in 0..e.width {
            texels.push(prepared(
                light,
                e.direction(x, y),
                e.texels[y * e.width + x],
            ));
        }
    }
    Equirect {
        width: e.width,
        height: e.height,
        texels,
    }
}

/// Measures the sky's light.
pub fn bake(e: &Equirect) -> Light {
    let (w, h) = (e.width, e.height);
    let pi = std::f32::consts::PI;
    let texel_area = (std::f32::consts::TAU / w as f32) * (pi / h as f32);
    let area = |y: usize| ((y as f32 + 0.5) / h as f32 * pi).sin() * texel_area;

    // The mean luminance over the sphere, and the brightest texel.
    let mut total = 0.0f64;
    let mut solid = 0.0f64;
    let mut peak = (0.0f32, 0usize, 0usize);
    for y in 0..h {
        let a = area(y) as f64;
        for x in 0..w {
            let l = luma(e.texels[y * w + x]);
            if l.is_finite() {
                total += l as f64 * a;
                solid += a;
                if l > peak.0 {
                    peak = (l, x, y);
                }
            }
        }
    }
    let mean = (total / solid.max(1e-9)) as f32;
    let cap = (mean * CAP).max(1e-6);
    let cone_dir = e.direction(peak.1, peak.2);
    let cone = (CONE_DEGREES.to_radians()).cos();

    // The sun's excess; the capped sky into the harmonics and the band means.
    let mut sun = [0.0f64; 3];
    let mut sun_dir = [0.0f64; 3];
    let mut sun_weight = 0.0f64;
    let mut sh = [[0.0f64; 3]; 9];
    let mut bands = [([0.0f64; 3], 0.0f64); 3];
    let unit = Light {
        version: VERSION,
        scale: 1.0,
        cap,
        cone_dir,
        cone,
        sun: Sun {
            dir: [0.0, 1.0, 0.0],
            color: [0.0; 3],
            spread: 0.0,
        },
        sh: [[0.0; 3]; 9],
        zenith: [0.0; 3],
        horizon: [0.0; 3],
        ground: [0.0; 3],
    };
    for y in 0..h {
        let a = area(y);
        for x in 0..w {
            let raw = e.texels[y * w + x];
            if !raw.iter().all(|v| v.is_finite()) {
                continue;
            }
            let d = e.direction(x, y);
            let kept = prepared(&unit, d, raw);
            let excess = [raw[0] - kept[0], raw[1] - kept[1], raw[2] - kept[2]];
            let el = luma(excess);
            if el > 0.0 {
                for i in 0..3 {
                    sun[i] += (excess[i] * a) as f64;
                    sun_dir[i] += (d[i] * el * a) as f64;
                }
                sun_weight += (el * a) as f64;
            }
            let b = basis(d);
            for k in 0..9 {
                for i in 0..3 {
                    sh[k][i] += (kept[i] * b[k] * a) as f64;
                }
            }
            let band = if d[1] > 0.866 {
                Some(0)
            } else if d[1].abs() < 0.07 {
                Some(1)
            } else if d[1] < -0.5 {
                Some(2)
            } else {
                None
            };
            if let Some(i) = band {
                for c in 0..3 {
                    bands[i].0[c] += (kept[c] * a) as f64;
                }
                bands[i].1 += a as f64;
            }
        }
    }
    let dir = normalize(sun_dir.map(|v| v as f32));
    // How spread the sun's light is around its direction.
    let mut spread = 0.0f64;
    if sun_weight > 0.0 {
        for y in 0..h {
            let a = area(y);
            for x in 0..w {
                let raw = e.texels[y * w + x];
                let d = e.direction(x, y);
                let kept = prepared(&unit, d, raw);
                let el = luma(raw) - luma(kept);
                if el > 0.0 && el.is_finite() {
                    let angle = dot(d, dir).clamp(-1.0, 1.0).acos();
                    spread += (el * a * angle * angle) as f64;
                }
            }
        }
        spread = (spread / sun_weight).sqrt();
    }
    // Irradiance over π: band 0 keeps its whole, band 1 two thirds, band 2 a quarter.
    let lobe = [
        1.0,
        2.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        0.25,
        0.25,
        0.25,
        0.25,
        0.25,
    ];
    let mut coeffs = [[0.0f32; 3]; 9];
    for k in 0..9 {
        for i in 0..3 {
            coeffs[k][i] = (sh[k][i] * lobe[k]) as f32;
        }
    }
    let sun_color = sun.map(|v| v as f32 / pi);
    let up = luma(ambient(&coeffs, [0.0, 1.0, 0.0])) + luma(sun_color) * dir[1].max(0.0);
    let band_mean = |i: usize, scale: f32| -> [f32; 3] {
        let (sum, area) = bands[i];
        sum.map(|v| (v / area.max(1e-9)) as f32 * scale)
    };
    let metered = up.max(luma(band_mean(1, 1.0)) / HORIZON);
    let scale = if metered > 1e-9 {
        TARGET / metered
    } else {
        1.0
    };
    Light {
        version: VERSION,
        scale,
        cap,
        cone_dir,
        cone,
        sun: Sun {
            dir,
            color: sun_color.map(|v| v * scale),
            spread: spread as f32,
        },
        sh: coeffs.map(|c| c.map(|v| v * scale)),
        zenith: band_mean(0, scale),
        horizon: band_mean(1, scale),
        ground: band_mean(2, scale),
    }
}

/// Reads an equirectangular .hdr or .exr into linear floats.
#[cfg(feature = "decode")]
pub fn read(path: &std::path::Path) -> Result<Equirect, crate::fetch::Error> {
    use crate::fetch::Error;
    let image = image::ImageReader::open(path)
        .map_err(|e| Error(format!("{}: {e}", path.display())))?
        .with_guessed_format()
        .map_err(|e| Error(format!("{}: {e}", path.display())))?
        .decode()
        .map_err(|e| Error(format!("{}: {e}", path.display())))?
        .into_rgb32f();
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w < 8 || (w as i64 - 2 * h as i64).abs() > 2 {
        return Err(Error(format!(
            "{} is {w}×{h}: a sky is an equirectangular picture twice as wide as it is tall",
            path.display()
        )));
    }
    let texels = image.pixels().map(|p| [p.0[0], p.0[1], p.0[2]]).collect();
    Ok(Equirect {
        width: w,
        height: h,
        texels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey sky (0.5 everywhere) with a sun: `sun` added over a few texels toward `toward`.
    fn sky(sun: f32, toward: [f32; 3]) -> Equirect {
        let (w, h) = (128, 64);
        let mut e = Equirect {
            width: w,
            height: h,
            texels: vec![[0.5; 3]; w * h],
        };
        for y in 0..h {
            for x in 0..w {
                if dot(e.direction(x, y), toward) > 0.9995 {
                    e.texels[y * w + x] = [sun, sun * 0.9, sun * 0.8];
                }
            }
        }
        e
    }

    #[test]
    fn a_balanced_light_is_grey_on_a_card_as_bright_as_metered_and_its_shade_still_blue() {
        // A blue sky over a warm sun.
        let mut e = sky(0.0, [0.0, 1.0, 0.0]);
        for y in 0..e.height {
            for x in 0..e.width {
                let up = e.direction(x, y)[1] > 0.0;
                e.texels[y * e.width + x] = if up {
                    [0.2, 0.35, 0.7]
                } else {
                    [0.1, 0.09, 0.08]
                };
            }
        }
        let toward = normalize([0.3, 0.7, -0.4]);
        for y in 0..e.height {
            for x in 0..e.width {
                if dot(e.direction(x, y), toward) > 0.9995 {
                    e.texels[y * e.width + x] = [4000.0, 3600.0, 3000.0];
                }
            }
        }
        let light = bake(&e);
        let card = light.card();
        // Not grey: the sun's warmth and the sky's blue don't cancel.
        assert!((card[0] - card[2]).abs() > 0.05 * card[1], "{card:?}");
        let balanced = light.balanced();
        let grey = balanced.card();
        assert!(
            (grey[0] - grey[2]).abs() < 1e-4 && (grey[1] - grey[2]).abs() < 1e-4,
            "{grey:?}"
        );
        assert!((luma(grey) - luma(card)).abs() < 1e-4);
        // Out of the sun, a face looking up is still bluer than one in it.
        let shade = ambient(&balanced.sh, [0.0, 1.0, 0.0]);
        assert!(shade[2] > shade[0] * 1.2, "{shade:?}");
        assert_eq!(balanced.scale, light.scale);
    }

    #[test]
    fn a_grey_sky_lights_every_side_alike_and_meters_to_the_target() {
        let light = bake(&sky(0.5, [0.0, 1.0, 0.0]));
        assert!(luma(light.sun.color) < 1e-6, "{:?}", light.sun);
        for n in [
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
        ] {
            let a = luma(ambient(&light.sh, n));
            assert!((a - TARGET).abs() < 0.03 * TARGET, "{n:?}: {a}");
        }
        assert!((luma(light.horizon) - TARGET).abs() < 0.02 * TARGET);
    }

    #[test]
    fn the_sun_is_found_where_it_is_and_taken_out_of_the_picture() {
        let el = 40f32.to_radians();
        let az = 30f32.to_radians();
        let toward = [el.cos() * az.sin(), el.sin(), -el.cos() * az.cos()];
        let e = sky(5000.0, toward);
        let light = bake(&e);
        assert!(dot(light.sun.dir, toward) > 0.999, "{:?}", light.sun.dir);
        assert!(light.sun.spread < 0.05, "{}", light.sun.spread);
        // The sun now carries most of the light on an upward surface.
        let sun_up = luma(light.sun.color) * light.sun.dir[1];
        let sky_up = luma(ambient(&light.sh, [0.0, 1.0, 0.0]));
        assert!(sun_up > 3.0 * sky_up, "sun {sun_up}, sky {sky_up}");
        assert!((sun_up + sky_up - TARGET).abs() < 1e-3);
        // Its texels are capped in the drawn picture; the rest are only scaled.
        let drawn = prepare(&e, &light);
        let max = drawn.texels.iter().map(|&c| luma(c)).fold(0.0, f32::max);
        assert!(max <= light.cap * light.scale * 1.0001, "{max}");
        assert!((luma(drawn.texels[0]) - 0.5 * light.scale).abs() < 1e-5);
    }

    #[test]
    fn a_bright_horizon_holds_the_exposure_down() {
        // A dark sky with a ring of lamps on the horizon: metering the floor alone would put
        // the lamps far over white.
        let mut e = sky(0.02, [0.0, 1.0, 0.0]);
        for y in 0..e.height {
            for x in 0..e.width {
                if e.direction(x, y)[1].abs() < 0.05 {
                    e.texels[y * e.width + x] = [2.0, 1.6, 1.0];
                }
            }
        }
        let light = bake(&e);
        assert!(
            luma(light.horizon) <= HORIZON * TARGET * 1.001,
            "{:?}",
            light.horizon
        );
        let floor = luma(ambient(&light.sh, [0.0, 1.0, 0.0]));
        assert!(
            floor < 0.6 * TARGET,
            "the night stays dark on the subject: {floor}"
        );
    }

    #[test]
    fn the_direction_convention_matches_the_shader() {
        // u = 0.5 looks along -z, u = 0.75 along +x, v = 0 straight up.
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
        assert!(close(direction(0.5, 0.5), [0.0, 0.0, -1.0]));
        assert!(close(direction(0.75, 0.5), [1.0, 0.0, 0.0]));
        assert!(direction(0.3, 0.0)[1] > 0.9999);
        let wgsl = include_str!("shade.wgsl");
        assert!(
            wgsl.contains("atan2(d.x, -d.z)"),
            "look_equirect_uv's azimuth"
        );
        for k in ["0.282095", "0.488603", "1.092548", "0.315392", "0.546274"] {
            assert!(wgsl.contains(k), "look_ambient weighs {k} as `basis` does");
        }
    }
}
