//! The environment around a Studio picture: the recording on a device (a floating card, a
//! display, a laptop, a phone or a tablet) in a lit 3D world, filmed by a camera that moves.
//!
//! It is one more layer over the ones Studio has. The picture (the 2D camera's view of the screen
//! with the ink and the drawn pointer) becomes the device's screen; the environment replaces the
//! flat frame (padding, corners, shadow, wallpaper) while it's on. Zooms are shared between the
//! two cameras: `camera.zooms` says how much of each zoom the 3D camera flies in for instead of
//! the picture zooming, so the camera planning (anticipation, holds, the timeline's hand edits)
//! drives both.
//!
//! Every property has a default and a range (`PROPS`, one table for clamping, the words a prompt
//! may change and the on-device model's schema). Presets are named environments: built in
//! (`built_in`) or saved by the person (`~/.config/scrawl/studio-presets.json`). Rust decides the
//! whole scene (`plan`): the device's parts as rounded boxes, the screen, the lights, and the 3D
//! camera's path; the helper only renders it (`helper/Environment.swift`).

use std::path::{Path, PathBuf};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

// MARK: - Colours

/// An sRGB colour, `#rrggbb` in JSON (a name or `[r, g, b]` in 0–1 reads too).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub [f32; 3]);

impl Rgb {
    pub const fn hex(hex: u32) -> Self {
        Self([
            ((hex >> 16) & 0xff) as f32 / 255.0,
            ((hex >> 8) & 0xff) as f32 / 255.0,
            (hex & 0xff) as f32 / 255.0,
        ])
    }

    /// `#rgb`, `#rrggbb` (with or without `#`) or a colour's name.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if let Some(rgb) = named(&text) {
            return Some(rgb);
        }
        let digits = text.strip_prefix('#').unwrap_or(&text);
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        match digits.len() {
            6 => u32::from_str_radix(digits, 16).ok().map(Self::hex),
            3 => {
                let v = u32::from_str_radix(digits, 16).ok()?;
                let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
                Some(Self::hex((r * 17) << 16 | (g * 17) << 8 | b * 17))
            }
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        let [r, g, b] = self.0.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    /// Linear light, for the renderer.
    pub fn linear(self) -> [f32; 3] {
        self.0.map(|c| {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    }

    pub fn mix(self, other: Self, t: f32) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i] + (other.0[i] - self.0[i]) * t
        }))
    }

    pub fn scaled(self, k: f32) -> Self {
        Self(self.0.map(|c| (c * k).clamp(0.0, 1.0)))
    }

    /// Relative brightness, 0–1.
    pub fn luma(self) -> f32 {
        0.2126 * self.0[0] + 0.7152 * self.0[1] + 0.0722 * self.0[2]
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        rgb_of(&value).ok_or_else(|| D::Error::custom(format!("not a colour: {value}")))
    }
}

fn rgb_of(value: &Value) -> Option<Rgb> {
    match value {
        Value::String(text) => Rgb::parse(text),
        Value::Array(items) if items.len() == 3 => {
            let v: Vec<f32> = items
                .iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .collect();
            let scale = if v.iter().any(|c| *c > 1.0) {
                255.0
            } else {
                1.0
            };
            (v.len() == 3).then(|| Rgb([v[0] / scale, v[1] / scale, v[2] / scale]))
        }
        _ => None,
    }
}

/// The colours a prompt may name.
pub const COLOR_NAMES: &[(&str, u32)] = &[
    ("black", 0x0b0b0d),
    ("white", 0xf4f4f2),
    ("grey", 0x8a8d94),
    ("gray", 0x8a8d94),
    ("silver", 0xc3c6cc),
    ("charcoal", 0x2b2d31),
    ("graphite", 0x3a3d44),
    ("red", 0xd8343a),
    ("crimson", 0xb3172d),
    ("orange", 0xf2803a),
    ("amber", 0xf5a623),
    ("gold", 0xd9a43b),
    ("yellow", 0xf3d34a),
    ("lime", 0x9bd43b),
    ("green", 0x3aa65b),
    ("mint", 0x9ee6c4),
    ("teal", 0x1f9e9a),
    ("cyan", 0x34d6e8),
    ("turquoise", 0x3cc7c0),
    ("blue", 0x2f6fe0),
    ("navy", 0x14214a),
    ("indigo", 0x3d3a9e),
    ("purple", 0x7a3fd1),
    ("violet", 0x8f5ce6),
    ("magenta", 0xe23ad8),
    ("pink", 0xf27eb3),
    ("rose", 0xe8798f),
    ("peach", 0xf6b99a),
    ("coral", 0xef7a62),
    ("brown", 0x6b4a33),
    ("walnut", 0x4a3426),
    ("wood", 0x7a5536),
    ("oak", 0xa77b52),
    ("beige", 0xe4d6bf),
    ("cream", 0xf3ead6),
    ("sand", 0xd8c3a0),
];

fn named(name: &str) -> Option<Rgb> {
    COLOR_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, hex)| Rgb::hex(*hex))
}

// MARK: - Properties

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    /// The picture as a floating sheet with a thin edge.
    #[default]
    Card,
    Display,
    Laptop,
    Phone,
    Tablet,
}

impl DeviceKind {
    pub const ALL: [Self; 5] = [
        Self::Card,
        Self::Display,
        Self::Laptop,
        Self::Phone,
        Self::Tablet,
    ];

    /// The bezel, depth, corners and glass that make each one look like itself.
    pub fn shape(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Card => (0.0, 0.02, 0.03, 0.25),
            Self::Display => (0.025, 0.05, 0.012, 0.3),
            Self::Laptop => (0.03, 0.018, 0.022, 0.3),
            Self::Phone => (0.035, 0.09, 0.14, 0.45),
            Self::Tablet => (0.05, 0.06, 0.07, 0.4),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Motion {
    Still,
    /// A slow handheld float.
    #[default]
    Drift,
    /// Circles a little around the device over the video.
    Orbit,
    /// Starts further away and settles in.
    PushIn,
    /// Starts low and rises.
    Rise,
}

impl Motion {
    pub const ALL: [Self; 5] = [
        Self::Still,
        Self::Drift,
        Self::Orbit,
        Self::PushIn,
        Self::Rise,
    ];
}

/// What the picture is on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Device {
    pub kind: DeviceKind,
    pub color: Rgb,
    /// Border around the screen, in screen heights.
    pub bezel: f32,
    /// Thickness, in screen heights.
    pub depth: f32,
    /// Outer corner radius, in screen heights.
    pub corners: f32,
    /// How much the screen's glass reflects.
    pub gloss: f32,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            kind: DeviceKind::Card,
            color: Rgb::hex(0x1a1b1f),
            bezel: 0.0,
            depth: 0.02,
            corners: 0.03,
            gloss: 0.25,
        }
    }
}

/// Where the device sits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Place {
    /// Degrees leaning back (negative: forward). A laptop's lid opens this far past upright.
    pub tilt: f32,
    /// Degrees turned to face the right (negative: the left).
    pub turn: f32,
    /// Degrees rotated in its own plane.
    pub roll: f32,
    /// How much of the view the device fills.
    pub size: f32,
    /// Height above the floor, in screen heights (a display's stand).
    pub lift: f32,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            tilt: 6.0,
            turn: -16.0,
            roll: 0.0,
            size: 0.74,
            lift: 0.14,
        }
    }
}

/// The 3D camera.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Camera {
    /// Vertical field of view, degrees.
    pub fov: f32,
    /// Degrees around the device (negative: from its left).
    pub orbit: f32,
    /// Degrees above the device (negative: below).
    pub height: f32,
    pub motion: Motion,
    /// How strong the motion is.
    pub amount: f32,
    /// How much of each zoom the camera flies in for (1), instead of the picture zooming (0).
    pub zooms: f32,
    /// Depth of field: how soft what's off the screen's plane gets.
    pub focus: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            fov: 28.0,
            orbit: 0.0,
            height: 8.0,
            motion: Motion::Drift,
            amount: 0.35,
            zooms: 0.6,
            focus: 0.25,
        }
    }
}

/// The lights.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Light {
    /// Where the key light comes from, degrees around (0 the camera's side, -90 the left).
    pub direction: f32,
    /// Its height, degrees above the floor.
    pub height: f32,
    pub key: f32,
    pub color: Rgb,
    /// Soft light from the other side.
    pub fill: f32,
    /// Light from behind that outlines the device.
    pub rim: f32,
    pub rim_color: Rgb,
    /// Light from the surroundings.
    pub ambient: f32,
    /// Light the screen throws on what's around it.
    pub glow: f32,
    /// Soft (1) or hard (0) shadows.
    pub softness: f32,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            direction: -35.0,
            height: 42.0,
            key: 1.1,
            color: Rgb::hex(0xfff3e4),
            fill: 0.45,
            rim: 0.35,
            rim_color: Rgb::hex(0xdde8ff),
            ambient: 0.55,
            glow: 0.35,
            softness: 0.6,
        }
    }
}

/// The surroundings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct World {
    /// The backdrop at the top and at the horizon.
    pub top: Rgb,
    pub bottom: Rgb,
    pub floor_on: bool,
    pub floor: Rgb,
    /// How much the floor reflects.
    pub reflect: f32,
    /// How blurred its reflection is.
    pub rough: f32,
    /// Lines on the floor.
    pub grid: f32,
    pub grid_color: Rgb,
    /// Haze with distance.
    pub fog: f32,
    /// Motes floating in the air.
    pub particles: f32,
    pub particle_color: Rgb,
    pub particle_size: f32,
}

impl Default for World {
    fn default() -> Self {
        Self {
            top: Rgb::hex(0xc4c8d0),
            bottom: Rgb::hex(0xeaebee),
            floor_on: true,
            floor: Rgb::hex(0xd8dade),
            reflect: 0.18,
            rough: 0.45,
            grid: 0.0,
            grid_color: Rgb::hex(0x8fa3c7),
            fog: 0.05,
            particles: 0.0,
            particle_color: Rgb::hex(0xffffff),
            particle_size: 0.3,
        }
    }
}

/// The look over the whole frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Finish {
    /// Stops brighter (negative: darker).
    pub exposure: f32,
    pub bloom: f32,
    pub vignette: f32,
    pub grain: f32,
}

impl Default for Finish {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            bloom: 0.12,
            vignette: 0.2,
            grain: 0.05,
        }
    }
}

/// The world around the picture. Off, the picture sits on the flat frame as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Environment {
    pub on: bool,
    pub device: Device,
    pub place: Place,
    pub camera: Camera,
    pub light: Light,
    pub world: World,
    pub finish: Finish,
}

/// What a property takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Number { min: f32, max: f32 },
    Color,
    Toggle,
    Choice(&'static [&'static str]),
}

/// One adjustable property: its JSON path in `Environment`, what it takes and what it does.
#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub path: &'static str,
    pub kind: Kind,
    pub about: &'static str,
}

const fn num(path: &'static str, min: f32, max: f32, about: &'static str) -> Prop {
    Prop {
        path,
        kind: Kind::Number { min, max },
        about,
    }
}

const fn color(path: &'static str, about: &'static str) -> Prop {
    Prop {
        path,
        kind: Kind::Color,
        about,
    }
}

/// Every property, with its range. Clamping, prompts and the on-device model all read this.
pub const PROPS: &[Prop] = &[
    Prop {
        path: "on",
        kind: Kind::Toggle,
        about: "the 3D environment around the picture (off: the flat wallpaper frame)",
    },
    Prop {
        path: "device.kind",
        kind: Kind::Choice(&["card", "display", "laptop", "phone", "tablet"]),
        about: "what the recording is shown on",
    },
    color("device.color", "the device's body"),
    num(
        "device.bezel",
        0.0,
        0.2,
        "border around the screen, in screen heights",
    ),
    num(
        "device.depth",
        0.004,
        0.2,
        "the device's thickness, in screen heights",
    ),
    num(
        "device.corners",
        0.0,
        0.25,
        "corner radius, in screen heights",
    ),
    num(
        "device.gloss",
        0.0,
        1.0,
        "reflections on the screen's glass",
    ),
    num(
        "place.tilt",
        -40.0,
        40.0,
        "degrees the device leans back (negative: forward)",
    ),
    num(
        "place.turn",
        -70.0,
        70.0,
        "degrees the device turns to face right (negative: left)",
    ),
    num(
        "place.roll",
        -25.0,
        25.0,
        "degrees the device rotates in its own plane",
    ),
    num(
        "place.size",
        0.3,
        1.0,
        "how much of the view the device fills",
    ),
    num(
        "place.lift",
        0.0,
        1.0,
        "height above the floor, in screen heights",
    ),
    num(
        "camera.fov",
        12.0,
        90.0,
        "field of view in degrees (small: flat telephoto, large: wide angle)",
    ),
    num(
        "camera.orbit",
        -80.0,
        80.0,
        "degrees the camera moves around the device (negative: to its left)",
    ),
    num(
        "camera.height",
        -15.0,
        70.0,
        "degrees the camera looks down from above (negative: from below)",
    ),
    Prop {
        path: "camera.motion",
        kind: Kind::Choice(&["still", "drift", "orbit", "pushIn", "rise"]),
        about: "how the camera moves over the video",
    },
    num("camera.amount", 0.0, 1.0, "how strong the camera motion is"),
    num(
        "camera.zooms",
        0.0,
        1.0,
        "how much of each zoom the 3D camera flies in for instead of the picture zooming",
    ),
    num(
        "camera.focus",
        0.0,
        1.0,
        "depth of field blur away from the screen",
    ),
    num(
        "light.direction",
        -180.0,
        180.0,
        "where the key light comes from, degrees around (0 front, -90 left, 90 right, 180 behind)",
    ),
    num(
        "light.height",
        5.0,
        85.0,
        "the key light's height in degrees (low: long shadows)",
    ),
    num("light.key", 0.0, 3.0, "key light strength"),
    color("light.color", "key light colour (warm or cool)"),
    num(
        "light.fill",
        0.0,
        1.5,
        "soft fill light from the other side",
    ),
    num(
        "light.rim",
        0.0,
        3.0,
        "rim light from behind that outlines the device",
    ),
    color("light.rimColor", "rim light colour"),
    num("light.ambient", 0.0, 1.5, "light from the surroundings"),
    num(
        "light.glow",
        0.0,
        3.0,
        "light the screen throws on its surroundings",
    ),
    num("light.softness", 0.0, 1.0, "shadow softness"),
    color("world.top", "backdrop colour at the top"),
    color("world.bottom", "backdrop colour at the horizon"),
    Prop {
        path: "world.floorOn",
        kind: Kind::Toggle,
        about: "a floor under the device (off: it floats in a void)",
    },
    color("world.floor", "floor colour"),
    num("world.reflect", 0.0, 1.0, "how much the floor reflects"),
    num(
        "world.rough",
        0.0,
        1.0,
        "how blurry the floor's reflection is",
    ),
    num("world.grid", 0.0, 1.0, "grid lines on the floor"),
    color("world.gridColor", "grid line colour"),
    num("world.fog", 0.0, 1.0, "haze with distance"),
    num(
        "world.particles",
        0.0,
        1.0,
        "dust, sparks or bokeh floating in the air",
    ),
    color("world.particleColor", "particle colour"),
    num("world.particleSize", 0.0, 1.0, "particle size"),
    num("finish.exposure", -2.0, 2.0, "brightness in stops"),
    num("finish.bloom", 0.0, 1.0, "glow around bright parts"),
    num("finish.vignette", 0.0, 1.0, "darker corners"),
    num("finish.grain", 0.0, 1.0, "film grain"),
];

pub(crate) fn at<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| v.get(key))
}

pub(crate) fn at_mut<'a>(value: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(value, |v, key| v.get_mut(key))
}

/// A value for `kind` read from what a prompt or a model gave, or `None` when it doesn't fit.
/// Sets in `target` each of `props` that `changes` holds (nested, `{"light": {"key": 1.2}}`, or
/// flat, `{"light.key": 1.2}`) and fits its kind. Returns the paths that changed.
pub(crate) fn merge_props<T: Serialize + serde::de::DeserializeOwned>(
    target: &mut T,
    props: &[Prop],
    changes: &Value,
) -> Vec<&'static str> {
    let Ok(mut value) = serde_json::to_value(&*target) else {
        return Vec::new();
    };
    let mut changed = Vec::new();
    for prop in props {
        let given = changes.get(prop.path).or_else(|| at(changes, prop.path));
        let Some(new) = given.and_then(|v| valid(prop.kind, v)) else {
            continue;
        };
        if let Some(slot) = at_mut(&mut value, prop.path)
            && *slot != new
        {
            *slot = new;
            changed.push(prop.path);
        }
    }
    if changed.is_empty() {
        return changed;
    }
    match serde_json::from_value::<T>(value) {
        Ok(merged) => *target = merged,
        Err(_) => changed.clear(),
    }
    changed
}

/// `props` for the window and the on-device model: path, about, kind and range or choices.
pub(crate) fn schema_of(props: &[Prop]) -> Value {
    Value::Array(
        props
            .iter()
            .map(|p| {
                let mut o = Map::new();
                o.insert("path".into(), p.path.into());
                o.insert("about".into(), p.about.into());
                match p.kind {
                    Kind::Number { min, max } => {
                        o.insert("kind".into(), "number".into());
                        o.insert("min".into(), f64::from(min).into());
                        o.insert("max".into(), f64::from(max).into());
                    }
                    Kind::Color => {
                        o.insert("kind".into(), "color".into());
                    }
                    Kind::Toggle => {
                        o.insert("kind".into(), "toggle".into());
                    }
                    Kind::Choice(choices) => {
                        o.insert("kind".into(), "choice".into());
                        o.insert("choices".into(), choices.to_vec().into());
                    }
                }
                Value::Object(o)
            })
            .collect(),
    )
}

pub(crate) fn valid(kind: Kind, value: &Value) -> Option<Value> {
    match kind {
        Kind::Number { min, max } => {
            let v = value
                .as_f64()
                .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))?;
            v.is_finite()
                .then(|| Value::from((v as f32).clamp(min, max) as f64))
        }
        Kind::Color => rgb_of(value).map(|rgb| Value::String(rgb.to_hex())),
        Kind::Toggle => match value {
            Value::Bool(b) => Some(Value::Bool(*b)),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" => Some(Value::Bool(true)),
                "off" | "false" | "no" => Some(Value::Bool(false)),
                _ => None,
            },
            _ => None,
        },
        Kind::Choice(choices) => {
            let wanted: String = value
                .as_str()?
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            choices
                .iter()
                .find(|c| c.to_ascii_lowercase() == wanted)
                .map(|c| Value::String((*c).to_owned()))
        }
    }
}

impl Environment {
    /// Every property inside its range.
    pub fn clamped(&self) -> Self {
        let Ok(mut value) = serde_json::to_value(self) else {
            return *self;
        };
        for prop in PROPS {
            if let Kind::Number { min, max } = prop.kind
                && let Some(slot) = at_mut(&mut value, prop.path)
                && let Some(v) = slot.as_f64()
            {
                let v = if v.is_finite() { v as f32 } else { min };
                *slot = Value::from(v.clamp(min, max) as f64);
            }
        }
        serde_json::from_value(value).unwrap_or(*self)
    }

    /// Takes what `changes` sets (an object shaped like `Environment`, any part of it), each
    /// value checked against `PROPS` and anything else ignored. Returns the paths changed.
    pub fn merge(&mut self, changes: &Value) -> Vec<&'static str> {
        let changed = merge_props(self, PROPS, changes);
        if !changed.is_empty() {
            *self = self.clamped();
        }
        changed
    }

    /// The device's look for `kind`: its bezel, depth, corners and glass.
    pub fn set_device(&mut self, kind: DeviceKind) {
        let (bezel, depth, corners, gloss) = kind.shape();
        self.device.kind = kind;
        self.device.bezel = bezel;
        self.device.depth = depth;
        self.device.corners = corners;
        self.device.gloss = gloss;
        if kind == DeviceKind::Laptop && self.place.tilt.abs() < 8.0 {
            self.place.tilt = 14.0;
        }
    }
}

// MARK: - Presets

/// A named environment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    pub environment: Environment,
    #[serde(default, skip_serializing)]
    pub built_in: bool,
}

/// The flat frame: the environment off.
pub const FLAT: &str = "Flat";

/// The presets Studio comes with, each a sensible whole.
pub fn built_in() -> Vec<Preset> {
    let base = Environment {
        on: true,
        ..Environment::default()
    };
    let preset = |name: &str, change: &dyn Fn(&mut Environment)| {
        let mut environment = base;
        change(&mut environment);
        Preset {
            name: name.to_owned(),
            environment: environment.clamped(),
            built_in: true,
        }
    };
    vec![
        preset("Studio", &|_| {}),
        preset("Night desk", &|e| {
            e.set_device(DeviceKind::Laptop);
            e.device.color = Rgb::hex(0x9ea2a9);
            e.place = Place {
                tilt: 14.0,
                turn: -22.0,
                roll: 0.0,
                size: 0.8,
                lift: 0.0,
            };
            e.camera.height = 16.0;
            e.camera.focus = 0.45;
            e.light = Light {
                direction: -70.0,
                height: 30.0,
                key: 0.8,
                color: Rgb::hex(0xffb36b),
                fill: 0.12,
                rim: 0.5,
                rim_color: Rgb::hex(0x7aa2ff),
                ambient: 0.18,
                glow: 1.4,
                softness: 0.7,
            };
            e.world = World {
                top: Rgb::hex(0x07080d),
                bottom: Rgb::hex(0x161a26),
                floor: Rgb::hex(0x3a281c),
                reflect: 0.22,
                rough: 0.55,
                fog: 0.25,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.35,
                vignette: 0.45,
                grain: 0.1,
            };
        }),
        preset("Neon", &|e| {
            e.set_device(DeviceKind::Display);
            e.device.color = Rgb::hex(0x0d0d12);
            e.place.turn = 18.0;
            e.camera.motion = Motion::Orbit;
            e.camera.amount = 0.5;
            e.camera.height = 10.0;
            e.light = Light {
                direction: 60.0,
                height: 35.0,
                key: 0.9,
                color: Rgb::hex(0xff4fd8),
                fill: 0.25,
                rim: 1.8,
                rim_color: Rgb::hex(0x35e0ff),
                ambient: 0.15,
                glow: 1.2,
                softness: 0.5,
            };
            e.world = World {
                top: Rgb::hex(0x090414),
                bottom: Rgb::hex(0x2a0c3d),
                floor: Rgb::hex(0x0b0912),
                reflect: 0.55,
                rough: 0.25,
                grid: 0.7,
                grid_color: Rgb::hex(0xff3fd2),
                fog: 0.35,
                particles: 0.45,
                particle_color: Rgb::hex(0x58e6ff),
                particle_size: 0.25,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.1,
                bloom: 0.6,
                vignette: 0.4,
                grain: 0.08,
            };
        }),
        preset("Gallery", &|e| {
            e.set_device(DeviceKind::Display);
            e.device.color = Rgb::hex(0xe9e9eb);
            e.place = Place {
                tilt: 0.0,
                turn: -12.0,
                roll: 0.0,
                size: 0.66,
                lift: 0.22,
            };
            e.camera.motion = Motion::PushIn;
            e.camera.amount = 0.3;
            e.camera.focus = 0.15;
            e.light.key = 1.3;
            e.light.softness = 0.85;
            e.light.glow = 0.15;
            e.world = World {
                top: Rgb::hex(0xf2f2f0),
                bottom: Rgb::hex(0xfbfbfa),
                floor: Rgb::hex(0xe6e4e0),
                reflect: 0.06,
                rough: 0.8,
                fog: 0.0,
                ..World::default()
            };
            e.finish.vignette = 0.08;
        }),
        preset("Sunset", &|e| {
            e.place.turn = 24.0;
            e.place.tilt = 4.0;
            e.camera.height = 4.0;
            e.light = Light {
                direction: 75.0,
                height: 12.0,
                key: 1.6,
                color: Rgb::hex(0xffa25a),
                fill: 0.3,
                rim: 1.0,
                rim_color: Rgb::hex(0xffcf8a),
                ambient: 0.4,
                glow: 0.4,
                softness: 0.35,
            };
            e.world = World {
                top: Rgb::hex(0x3b2a6b),
                bottom: Rgb::hex(0xf39a6b),
                floor: Rgb::hex(0xc98f6a),
                reflect: 0.3,
                rough: 0.4,
                fog: 0.3,
                ..World::default()
            };
            e.finish.bloom = 0.3;
        }),
        preset("Deep space", &|e| {
            e.device.color = Rgb::hex(0x101219);
            e.place = Place {
                tilt: 10.0,
                turn: -26.0,
                roll: -4.0,
                size: 0.7,
                lift: 0.5,
            };
            e.camera.motion = Motion::Orbit;
            e.camera.amount = 0.4;
            e.camera.focus = 0.5;
            e.light = Light {
                direction: -110.0,
                height: 25.0,
                key: 0.9,
                color: Rgb::hex(0xdfe8ff),
                fill: 0.1,
                rim: 1.4,
                rim_color: Rgb::hex(0x6e8dff),
                ambient: 0.12,
                glow: 0.8,
                softness: 0.4,
            };
            e.world = World {
                top: Rgb::hex(0x02030a),
                bottom: Rgb::hex(0x0c1330),
                floor_on: false,
                fog: 0.0,
                particles: 0.85,
                particle_color: Rgb::hex(0xe8eeff),
                particle_size: 0.12,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.4,
                vignette: 0.5,
                grain: 0.06,
            };
        }),
        preset("Paper", &|e| {
            e.set_device(DeviceKind::Tablet);
            e.device.color = Rgb::hex(0xf7f5f0);
            e.place = Place {
                tilt: 0.0,
                turn: 0.0,
                roll: 0.0,
                size: 0.78,
                lift: 0.05,
            };
            e.camera.motion = Motion::Still;
            e.camera.height = 4.0;
            e.camera.focus = 0.0;
            e.light.direction = -20.0;
            e.light.height = 55.0;
            e.light.softness = 0.9;
            e.light.rim = 0.0;
            e.light.glow = 0.1;
            e.world = World {
                top: Rgb::hex(0xe9e1d2),
                bottom: Rgb::hex(0xf3eee4),
                floor: Rgb::hex(0xeee7da),
                reflect: 0.0,
                rough: 1.0,
                fog: 0.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.0,
                vignette: 0.1,
                grain: 0.12,
            };
        }),
        preset("Blueprint", &|e| {
            e.set_device(DeviceKind::Display);
            e.device.color = Rgb::hex(0x0f2a55);
            e.place.turn = -20.0;
            e.camera.height = 22.0;
            e.camera.motion = Motion::Rise;
            e.camera.amount = 0.4;
            e.light.color = Rgb::hex(0xdbe8ff);
            e.light.rim = 0.8;
            e.light.glow = 0.5;
            e.world = World {
                top: Rgb::hex(0x0b2350),
                bottom: Rgb::hex(0x17407e),
                floor: Rgb::hex(0x123468),
                reflect: 0.1,
                rough: 0.6,
                grid: 0.55,
                grid_color: Rgb::hex(0xb9d4ff),
                fog: 0.2,
                ..World::default()
            };
        }),
        preset("Phone hero", &|e| {
            e.set_device(DeviceKind::Phone);
            e.place = Place {
                tilt: 8.0,
                turn: 22.0,
                roll: 3.0,
                size: 0.8,
                lift: 0.18,
            };
            e.camera.motion = Motion::PushIn;
            e.camera.amount = 0.45;
            e.camera.focus = 0.4;
            e.world = World {
                top: Rgb::hex(0x0e3a3f),
                bottom: Rgb::hex(0x3fa39a),
                floor: Rgb::hex(0x1f5f5c),
                reflect: 0.35,
                rough: 0.3,
                fog: 0.2,
                ..World::default()
            };
            e.light.rim = 1.0;
            e.finish.bloom = 0.25;
        }),
    ]
}

/// Where the person's presets are kept: beside the config.
pub fn user_presets_path() -> PathBuf {
    let config = crate::handoff::default_config_path();
    config
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("studio-presets.json")
}

#[derive(Default, Serialize, Deserialize)]
struct PresetFile {
    #[serde(default)]
    presets: Vec<Preset>,
}

pub fn load_user_presets(path: &Path) -> Vec<Preset> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PresetFile>(&bytes).ok())
        .map(|file| file.presets)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !p.name.trim().is_empty())
        .map(|mut p| {
            p.environment = p.environment.clamped();
            p.environment.on = true;
            p
        })
        .collect()
}

fn write_user_presets(path: &Path, presets: Vec<Preset>) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = PresetFile { presets };
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(&file)?)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

/// Saves `environment` as the person's preset `name` (replacing one of that name).
pub fn save_user_preset(path: &Path, name: &str, environment: &Environment) -> anyhow::Result<()> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "A preset needs a name");
    anyhow::ensure!(name != FLAT, "\"{FLAT}\" is the environment turned off");
    let mut presets = load_user_presets(path);
    presets.retain(|p| p.name != name);
    let mut environment = environment.clamped();
    environment.on = true;
    presets.push(Preset {
        name: name.to_owned(),
        environment,
        built_in: false,
    });
    write_user_presets(path, presets)
}

pub fn delete_user_preset(path: &Path, name: &str) -> anyhow::Result<bool> {
    let mut presets = load_user_presets(path);
    let before = presets.len();
    presets.retain(|p| p.name != name);
    if presets.len() == before {
        return Ok(false);
    }
    write_user_presets(path, presets)?;
    Ok(true)
}

/// Every preset: the built-in ones, then the person's (one of theirs with a built-in's name
/// takes its place).
pub fn all_presets(user: &Path) -> Vec<Preset> {
    let mine = load_user_presets(user);
    let mut out: Vec<Preset> = built_in()
        .into_iter()
        .map(|p| mine.iter().find(|m| m.name == p.name).cloned().unwrap_or(p))
        .collect();
    let added: Vec<Preset> = mine
        .into_iter()
        .filter(|m| !out.iter().any(|p| p.name == m.name))
        .collect();
    out.extend(added);
    out
}

/// The environment `name` (any preset, or `Flat`), from `current`.
pub fn apply_preset(current: &Environment, name: &str, user: &Path) -> Option<Environment> {
    if name.eq_ignore_ascii_case(FLAT) {
        return Some(Environment {
            on: false,
            ..*current
        });
    }
    all_presets(user)
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .map(|p| Environment {
            on: true,
            ..p.environment
        })
}

/// The preset `env` is, unchanged (`Flat` when it's off).
pub fn preset_name(env: &Environment, presets: &[Preset]) -> Option<String> {
    if !env.on {
        return Some(FLAT.to_owned());
    }
    presets
        .iter()
        .rev()
        .find(|p| p.environment == *env)
        .map(|p| p.name.clone())
}

// MARK: - The scene

type V = [f32; 3];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V) -> V {
    let l = dot(a, a).sqrt().max(1e-9);
    mul(a, 1.0 / l)
}

/// A rotation as its three columns (where x, y and z go).
type Rot = [V; 3];

fn apply(r: &Rot, v: V) -> V {
    add(add(mul(r[0], v[0]), mul(r[1], v[1])), mul(r[2], v[2]))
}
fn compose(a: &Rot, b: &Rot) -> Rot {
    [apply(a, b[0]), apply(a, b[1]), apply(a, b[2])]
}
fn rot_x(deg: f32) -> Rot {
    let (s, c) = deg.to_radians().sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
}
fn rot_y(deg: f32) -> Rot {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]]
}
fn rot_z(deg: f32) -> Rot {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// One part of the device: a box with rounded corners (in its own x–y) and rounded edges.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub center: V,
    /// Its x, y and z directions.
    pub axes: Rot,
    pub half: V,
    pub radius: f32,
    pub bevel: f32,
    /// Linear.
    pub color: V,
    pub rough: f32,
    pub metal: f32,
}

impl Part {
    fn corners(&self) -> Vec<V> {
        let mut out = Vec::with_capacity(8);
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let c = apply(
                        &self.axes,
                        [self.half[0] * sx, self.half[1] * sy, self.half[2] * sz],
                    );
                    out.push(add(self.center, c));
                }
            }
        }
        out
    }

    fn lowest(&self) -> f32 {
        let mut low = f32::MAX;
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let corner = apply(
                        &self.axes,
                        [self.half[0] * sx, self.half[1] * sy, self.half[2] * sz],
                    );
                    low = low.min(self.center[1] + corner[1]);
                }
            }
        }
        low
    }
}

/// The screen: on part `part`'s front face.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub part: usize,
    pub center: V,
    pub x: V,
    pub y: V,
    pub half: [f32; 2],
    pub radius: f32,
    pub gloss: f32,
}

impl Screen {
    pub fn normal(&self) -> V {
        norm(cross(self.x, self.y))
    }

    /// The point at `uv` (0–1, top-left origin).
    pub fn point(&self, uv: [f32; 2]) -> V {
        add(
            self.center,
            add(
                mul(self.x, (uv[0] - 0.5) * 2.0 * self.half[0]),
                mul(self.y, (0.5 - uv[1]) * 2.0 * self.half[1]),
            ),
        )
    }

    fn corners(&self) -> [V; 4] {
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].map(|uv| self.point(uv))
    }
}

/// The device in the world: y up, the floor at 0, the screen's height 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub parts: Vec<Part>,
    pub screen: Screen,
}

/// The device for a picture `aspect` (width / height) wide.
pub fn geometry(env: &Environment, aspect: f32) -> Geometry {
    let d = &env.device;
    let p = &env.place;
    let (w, h) = (aspect.clamp(0.2, 5.0), 1.0_f32);
    let b = d.bezel;
    let (hx, hy, hz) = (w / 2.0 + b, h / 2.0 + b, (d.depth / 2.0).max(0.002));
    let radius = d.corners.min(hx.min(hy));
    let bevel = (hz * 0.8).min(0.012);
    let body = d.color.linear();
    let metal = match d.kind {
        DeviceKind::Laptop | DeviceKind::Display => 0.55,
        _ => 0.2,
    };
    let screen_radius = if b > 0.0 {
        (radius - b * 0.9).max(radius * 0.25)
    } else {
        radius
    };
    let panel = |center: V, axes: Rot| Part {
        center,
        axes,
        half: [hx, hy, hz],
        radius,
        bevel,
        color: body,
        rough: 0.35,
        metal,
    };
    let screen_of = |part: &Part| Screen {
        part: 0,
        center: add(part.center, mul(part.axes[2], part.half[2])),
        x: part.axes[0],
        y: part.axes[1],
        half: [w / 2.0, h / 2.0],
        radius: screen_radius,
        gloss: d.gloss,
    };
    let lighter = Rgb(d.color.0).mix(Rgb::hex(0xffffff), 0.12).linear();
    match d.kind {
        DeviceKind::Card | DeviceKind::Phone | DeviceKind::Tablet => {
            let axes = compose(&rot_y(p.turn), &compose(&rot_x(-p.tilt), &rot_z(p.roll)));
            let mut part = panel([0.0, 0.0, 0.0], axes);
            let low = part.lowest();
            part.center[1] = p.lift - low;
            let screen = screen_of(&part);
            Geometry {
                parts: vec![part],
                screen,
            }
        }
        DeviceKind::Display => {
            let stand = rot_y(p.turn);
            let axes = compose(&stand, &compose(&rot_x(-p.tilt), &rot_z(p.roll)));
            let mut part = panel([0.0, 0.0, 0.0], axes);
            let low = part.lowest();
            part.center[1] = p.lift + 0.02 - low;
            let neck_h = part.center[1];
            let back = -hz - 0.03;
            let neck = Part {
                center: apply(&stand, [0.0, neck_h / 2.0, back]),
                axes: stand,
                half: [0.06, neck_h / 2.0, 0.018],
                radius: 0.02,
                bevel: 0.01,
                color: lighter,
                rough: 0.3,
                metal: 0.7,
            };
            let foot = Part {
                center: apply(&stand, [0.0, 0.009, back + 0.06]),
                axes: stand,
                half: [(hx * 0.42).min(0.4), 0.009, 0.17],
                radius: 0.05,
                bevel: 0.006,
                color: lighter,
                rough: 0.3,
                metal: 0.7,
            };
            let screen = screen_of(&part);
            Geometry {
                parts: vec![part, neck, foot],
                screen,
            }
        }
        DeviceKind::Laptop => {
            let turn = rot_y(p.turn);
            let lid_axes = compose(&turn, &rot_x(-p.tilt));
            let base_h = 0.012_f32;
            let hinge = [0.0, base_h * 2.0, 0.0];
            let lid_center = apply(&turn, add(hinge, apply(&rot_x(-p.tilt), [0.0, hy, -hz])));
            let lid = panel(lid_center, lid_axes);
            let depth = (h * 0.62 + b) / 2.0;
            let base = Part {
                center: apply(&turn, [0.0, base_h, depth]),
                axes: turn,
                half: [hx, base_h, depth],
                radius: radius.min(0.04),
                bevel: 0.008,
                color: body,
                rough: 0.35,
                metal,
            };
            let deck = Part {
                center: apply(&turn, [0.0, base_h * 2.0 + 0.0005, depth * 0.78]),
                axes: turn,
                half: [hx * 0.86, 0.0008, depth * 0.42],
                radius: 0.01,
                bevel: 0.0005,
                color: Rgb(d.color.0).scaled(0.35).linear(),
                rough: 0.7,
                metal: 0.0,
            };
            let screen = screen_of(&lid);
            Geometry {
                parts: vec![lid, base, deck],
                screen,
            }
        }
    }
}

// MARK: - The camera

/// How far a zoom has the 3D camera go in, and toward where on the screen: `(scale, uv)`.
pub type ZoomAt<'a> = &'a dyn Fn(f64) -> (f32, [f32; 2]);

fn direction(az: f32, el: f32) -> V {
    let (sa, ca) = az.to_radians().sin_cos();
    let (se, ce) = el.to_radians().sin_cos();
    [sa * ce, se, ca * ce]
}

/// Whether the screen at `distance` (from `target`, along `dir`) fits in `size` of the view.
/// Whether every one of `points` is inside `size` of the frame seen from `distance` along `dir`.
fn fits(
    points: &[V],
    target: V,
    dir: V,
    distance: f32,
    tan_half: f32,
    aspect: f32,
    size: f32,
) -> bool {
    let eye = add(target, mul(dir, distance));
    let forward = norm(sub(target, eye));
    let right = norm(cross(forward, [0.0, 1.0, 0.0]));
    let up = cross(right, forward);
    points.iter().all(|&corner| {
        let v = sub(corner, eye);
        let z = dot(v, forward);
        if z < 0.05 {
            return false;
        }
        let x = dot(v, right) / (z * tan_half * aspect);
        let y = dot(v, up) / (z * tan_half);
        x.abs() <= size && y.abs() <= size
    })
}

/// The distance at which the screen fills `size` of the view.
fn fit_distance(points: &[V], target: V, dir: V, tan_half: f32, aspect: f32, size: f32) -> f32 {
    let (mut near, mut far) = (0.2_f32, 200.0_f32);
    if !fits(points, target, dir, far, tan_half, aspect, size) {
        return far;
    }
    for _ in 0..40 {
        let mid = (near + far) / 2.0;
        if fits(points, target, dir, mid, tan_half, aspect, size) {
            far = mid;
        } else {
            near = mid;
        }
    }
    far
}

fn smooth(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
}

/// Camera keys from `start_ms` to `end_ms`, 30 a second: `[t, eye xyz, target xyz, fov]`.
pub fn camera_keys(
    env: &Environment,
    geometry: &Geometry,
    out_aspect: f32,
    start_ms: u64,
    end_ms: u64,
    zoom_at: ZoomAt,
) -> Vec<[f32; 8]> {
    let cam = &env.camera;
    let screen = &geometry.screen;
    let tan_half = (cam.fov.clamp(12.0, 90.0) / 2.0).to_radians().tan();
    let center = screen.center;
    let base_dir = direction(cam.orbit, cam.height);
    // The whole panel the screen is on fits (its bezel and edges too), not just the screen; a
    // laptop's keyboard too. A display's stand may leave the frame.
    let outline = match env.device.kind {
        DeviceKind::Laptop => geometry.parts.iter().flat_map(Part::corners).collect(),
        _ => geometry
            .parts
            .get(screen.part)
            .map(Part::corners)
            .unwrap_or_else(|| screen.corners().to_vec()),
    };
    let fit = fit_distance(
        &outline,
        center,
        base_dir,
        tan_half,
        out_aspect.max(0.1),
        env.place.size.clamp(0.3, 1.0),
    );
    let span = (end_ms.saturating_sub(start_ms)).max(1) as f32;
    let a = cam.amount.clamp(0.0, 1.0);
    let floor = env.world.floor_on;
    let mut keys = Vec::new();
    let step = 1000.0 / 30.0;
    let mut t = start_ms as f64;
    loop {
        let u = ((t - start_ms as f64) as f32 / span).clamp(0.0, 1.0);
        let secs = t as f32 / 1000.0;
        let tau = std::f32::consts::TAU;
        let (mut az, mut el, mut dist) = (cam.orbit, cam.height, fit);
        match cam.motion {
            Motion::Still => {}
            Motion::Drift => {
                az += a * 7.0 * (tau * secs / 11.0).sin();
                el += a * 3.5 * (tau * secs / 7.0 + 1.3).sin();
                dist *= 1.0 + a * 0.04 * (tau * secs / 13.0 + 0.7).sin();
            }
            Motion::Orbit => az += a * 50.0 * (u - 0.5),
            Motion::PushIn => dist *= 1.0 + a * 0.45 * (1.0 - smooth(u)),
            Motion::Rise => el += a * 22.0 * (smooth(u) - 0.5),
        }
        let (scale, uv) = zoom_at(t);
        let scale = scale.max(1.0);
        let slack = 1.0 - 1.0 / scale;
        let tx = ((uv[0] - 0.5) * 2.0 * screen.half[0])
            .clamp(-screen.half[0] * slack, screen.half[0] * slack);
        let ty = ((0.5 - uv[1]) * 2.0 * screen.half[1])
            .clamp(-screen.half[1] * slack, screen.half[1] * slack);
        let target = add(center, add(mul(screen.x, tx), mul(screen.y, ty)));
        dist /= scale;
        let mut eye = add(target, mul(direction(az, el), dist));
        if floor && eye[1] < 0.04 {
            eye[1] = 0.04;
        }
        keys.push([
            t as f32, eye[0], eye[1], eye[2], target[0], target[1], target[2], cam.fov,
        ]);
        if t >= end_ms as f64 {
            break;
        }
        t = (t + step).min(end_ms as f64);
    }
    keys
}

// MARK: - The plan

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightPlan {
    pub key: V,
    pub key_color: V,
    pub fill: V,
    pub fill_color: V,
    pub rim: V,
    pub rim_color: V,
    pub sky: V,
    pub ground: V,
    pub glow: f32,
    pub softness: f32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPlan {
    pub top: V,
    pub bottom: V,
    /// The floor's colour, or none (a void).
    pub floor: Option<V>,
    pub reflect: f32,
    pub rough: f32,
    pub grid: f32,
    pub grid_color: V,
    pub fog: f32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticlesPlan {
    pub count: u32,
    pub color: V,
    pub size: f32,
    pub center: V,
    pub half: V,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishPlan {
    /// A multiplier.
    pub exposure: f32,
    pub bloom: f32,
    pub vignette: f32,
    pub grain: f32,
    pub focus: f32,
}

/// The scene the helper renders around the picture, in world space (y up, floor at 0).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentPlan {
    /// The picture's size in pixels: the screen's texture.
    pub picture: [u32; 2],
    pub parts: Vec<Part>,
    pub screen: Screen,
    pub keys: Vec<[f32; 8]>,
    pub light: LightPlan,
    pub world: WorldPlan,
    pub particles: ParticlesPlan,
    pub finish: FinishPlan,
}

/// The scene for a picture `picture` pixels big in an output `out_aspect` wide.
pub fn plan(
    env: &Environment,
    picture: [u32; 2],
    out_aspect: f32,
    start_ms: u64,
    end_ms: u64,
    zoom_at: ZoomAt,
) -> EnvironmentPlan {
    let env = env.clamped();
    let aspect = picture[0].max(1) as f32 / picture[1].max(1) as f32;
    let geometry = geometry(&env, aspect);
    let keys = camera_keys(&env, &geometry, out_aspect, start_ms, end_ms, zoom_at);
    let l = &env.light;
    let w = &env.world;
    let lin = |rgb: Rgb, k: f32| mul(rgb.linear(), k);
    let sky_mix = w.top.mix(w.bottom, 0.5);
    let light = LightPlan {
        key: direction(l.direction, l.height),
        key_color: lin(l.color, l.key),
        fill: direction(-l.direction, 20.0),
        fill_color: lin(sky_mix.mix(Rgb::hex(0xffffff), 0.5), l.fill),
        rim: direction(l.direction + 180.0, 28.0),
        rim_color: lin(l.rim_color, l.rim),
        sky: lin(w.top.mix(w.bottom, 0.3), l.ambient),
        ground: lin(if w.floor_on { w.floor } else { w.bottom }, l.ambient * 0.6),
        glow: l.glow,
        softness: l.softness,
    };
    let world = WorldPlan {
        top: w.top.linear(),
        bottom: w.bottom.linear(),
        floor: w.floor_on.then(|| w.floor.linear()),
        reflect: w.reflect,
        rough: w.rough,
        grid: w.grid,
        grid_color: w.grid_color.linear(),
        fog: w.fog,
    };
    let screen = &geometry.screen;
    let particles = ParticlesPlan {
        count: (w.particles * 140.0).round() as u32,
        color: w.particle_color.linear(),
        size: 0.004 + w.particle_size * 0.03,
        center: [
            screen.center[0],
            screen.center[1].max(0.9),
            screen.center[2] - 0.4,
        ],
        half: [aspect * 1.6 + 1.0, 1.4, 2.2],
    };
    let finish = FinishPlan {
        exposure: 2.0_f32.powf(env.finish.exposure),
        bloom: env.finish.bloom,
        vignette: env.finish.vignette,
        grain: env.finish.grain,
        focus: env.camera.focus,
    };
    EnvironmentPlan {
        picture,
        parts: geometry.parts,
        screen: geometry.screen,
        keys,
        light,
        world,
        particles,
        finish,
    }
}

/// Hands `share` (0–1) of each zoom in the 2D camera's keys to the 3D camera: the keys are
/// widened by that much (staying inside `crop`), and the returned zooms say how far the 3D camera
/// goes in and toward where on the picture, by time (`[t, scale, u, v]`).
pub fn split_zooms(
    keys: &mut [crate::export::camera::CameraKey],
    crop: crate::autocrop::Rect,
    share: f32,
) -> Vec<[f32; 4]> {
    let share = share.clamp(0.0, 1.0);
    let (cw, ch) = ((crop[2] - crop[0]).max(1e-6), (crop[3] - crop[1]).max(1e-6));
    keys.iter_mut()
        .map(|key| {
            let r = key.rect;
            let (w, h) = ((r[2] - r[0]).max(1e-6), (r[3] - r[1]).max(1e-6));
            let scale = (ch / h).max(cw / w).max(1.0);
            let deep = scale.powf(share);
            let (center_x, center_y) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            let (nw, nh) = ((w * deep).min(cw), (h * deep).min(ch));
            let x0 = (center_x - nw / 2.0).clamp(crop[0], crop[2] - nw);
            let y0 = (center_y - nh / 2.0).clamp(crop[1], crop[3] - nh);
            key.rect = [x0, y0, x0 + nw, y0 + nh];
            [
                key.t_ms as f32,
                deep,
                ((center_x - x0) / nw).clamp(0.0, 1.0),
                ((center_y - y0) / nh).clamp(0.0, 1.0),
            ]
        })
        .collect()
}

/// The 3D zoom at `t` from `split_zooms`' list, between its entries.
pub fn zoom_between(zooms: &[[f32; 4]], t: f64) -> (f32, [f32; 2]) {
    let t = t as f32;
    let i = zooms.partition_point(|z| z[0] <= t);
    match (i.checked_sub(1).and_then(|j| zooms.get(j)), zooms.get(i)) {
        (Some(a), Some(b)) => {
            let f = ((t - a[0]) / (b[0] - a[0]).max(1e-3)).clamp(0.0, 1.0);
            let mix = |k: usize| a[k] + (b[k] - a[k]) * f;
            (mix(1), [mix(2), mix(3)])
        }
        (Some(z), None) | (None, Some(z)) => (z[1], [z[2], z[3]]),
        (None, None) => (1.0, [0.5, 0.5]),
    }
}

/// The picture's pixel size for an output `out` big showing a crop `crop_px` big: the crop's
/// shape, sharp enough for the camera to fly in, never bigger than the recording.
pub fn picture_size(crop_px: (f32, f32), out: (u32, u32), zooms: f32) -> [u32; 2] {
    let aspect = (crop_px.0 / crop_px.1.max(1.0)).clamp(0.2, 5.0);
    let want = out.0.max(out.1) as f32 * (1.0 + zooms.clamp(0.0, 1.0) * 0.6);
    let long = want.min(crop_px.0.max(crop_px.1)).clamp(320.0, 4096.0);
    let even = |v: f32| ((v / 2.0).round() as u32).max(1) * 2;
    if aspect >= 1.0 {
        [even(long), even(long / aspect)]
    } else {
        [even(long * aspect), even(long)]
    }
}

/// The model-facing description of every property, for `scrawl-helper describe-environment`.
pub fn schema() -> Value {
    schema_of(PROPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_read_hex_names_and_arrays() {
        assert_eq!(Rgb::parse("#ff8000").unwrap().to_hex(), "#ff8000");
        assert_eq!(Rgb::parse("f80").unwrap().to_hex(), "#ff8800");
        assert_eq!(Rgb::parse("Teal"), Some(Rgb::hex(0x1f9e9a)));
        assert!(Rgb::parse("#12345").is_none());
        let rgb: Rgb = serde_json::from_value(serde_json::json!([255, 0, 0])).unwrap();
        assert_eq!(rgb.to_hex(), "#ff0000");
        let rgb: Rgb = serde_json::from_value(serde_json::json!([0.0, 0.5, 1.0])).unwrap();
        assert_eq!(rgb.to_hex(), "#0080ff");
    }

    #[test]
    fn every_property_is_a_real_path_and_the_defaults_sit_in_range() {
        let value = serde_json::to_value(Environment::default()).unwrap();
        for prop in PROPS {
            let v = at(&value, prop.path).unwrap_or_else(|| panic!("{} isn't a field", prop.path));
            assert!(valid(prop.kind, v).is_some(), "{}: {v}", prop.path);
            if let Kind::Number { min, max } = prop.kind {
                let v = v.as_f64().unwrap() as f32;
                assert!(
                    (min..=max).contains(&v),
                    "{} default {v} outside {min}..{max}",
                    prop.path
                );
            }
        }
        for preset in built_in() {
            assert_eq!(
                preset.environment,
                preset.environment.clamped(),
                "{}",
                preset.name
            );
        }
    }

    #[test]
    fn merging_takes_valid_values_and_clamps_them() {
        let mut env = Environment::default();
        let changed = env.merge(&serde_json::json!({
            "device": {"kind": "Laptop", "color": "red"},
            "place": {"tilt": 99, "turn": "nope"},
            "camera": {"motion": "push in"},
            "world": {"floorOn": "off", "fog": 0.5},
            "nonsense": 1
        }));
        assert_eq!(env.device.kind, DeviceKind::Laptop);
        assert_eq!(env.device.color, Rgb::hex(0xd8343a));
        assert_eq!(env.place.tilt, 40.0);
        assert_eq!(env.place.turn, Place::default().turn);
        assert_eq!(env.camera.motion, Motion::PushIn);
        assert!(!env.world.floor_on);
        assert_eq!(env.world.fog, 0.5);
        assert_eq!(changed.len(), 6, "{changed:?}");
    }

    #[test]
    fn an_old_doc_without_an_environment_reads_as_off() {
        let env: Environment = serde_json::from_str("{}").unwrap();
        assert!(!env.on);
        let env: Environment = serde_json::from_str(r#"{"on":true,"place":{"tilt":3}}"#).unwrap();
        assert!(env.on);
        assert_eq!(env.place.tilt, 3.0);
        assert_eq!(env.place.turn, Place::default().turn);
    }

    #[test]
    fn presets_save_apply_and_delete() {
        let dir = std::env::temp_dir().join(format!("scrawl-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("studio-presets.json");
        let mut env = apply_preset(&Environment::default(), "neon", &path).unwrap();
        assert!(env.on);
        assert_eq!(
            preset_name(&env, &all_presets(&path)).as_deref(),
            Some("Neon")
        );
        env.world.fog = 0.9;
        save_user_preset(&path, "Foggy neon", &env).unwrap();
        let all = all_presets(&path);
        assert_eq!(all.len(), built_in().len() + 1);
        let mine = apply_preset(&Environment::default(), "Foggy neon", &path).unwrap();
        assert_eq!(mine.world.fog, 0.9);
        assert_eq!(
            preset_name(&mine, &all_presets(&path)).as_deref(),
            Some("Foggy neon")
        );
        assert_eq!(
            preset_name(&Environment::default(), &all_presets(&path)).as_deref(),
            Some(FLAT)
        );
        // One of theirs with a built-in's name takes its place.
        save_user_preset(&path, "Studio", &mine).unwrap();
        assert_eq!(all_presets(&path).len(), built_in().len() + 1);
        assert_eq!(apply_preset(&env, "Studio", &path).unwrap().world.fog, 0.9);
        assert!(delete_user_preset(&path, "Studio").unwrap());
        assert_eq!(
            apply_preset(&env, "Studio", &path).unwrap().world.fog,
            World::default().fog
        );
        assert!(!apply_preset(&env, FLAT, &path).unwrap().on);
        assert!(save_user_preset(&path, " ", &env).is_err());
        assert!(apply_preset(&env, "nothing like it", &path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_device_sits_on_the_floor_and_carries_the_screen() {
        for kind in DeviceKind::ALL {
            for (tilt, turn, roll) in [(0.0, 0.0, 0.0), (30.0, -60.0, 20.0), (-30.0, 60.0, -20.0)] {
                let mut env = Environment::default();
                env.set_device(kind);
                env.place.tilt = tilt;
                env.place.turn = turn;
                env.place.roll = roll;
                let g = geometry(&env, 16.0 / 10.0);
                let lowest = g.parts.iter().map(Part::lowest).fold(f32::MAX, f32::min);
                assert!(lowest >= -0.001, "{kind:?} {tilt} {turn}: {lowest}");
                let n = g.screen.normal();
                assert!((dot(n, n) - 1.0).abs() < 1e-3);
                // The screen faces the camera's side.
                assert!(n[2] > 0.2, "{kind:?} {tilt} {turn} {roll}: {n:?}");
                assert!((g.screen.half[0] / g.screen.half[1] - 1.6).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn the_camera_frames_the_screen_and_flies_in_for_zooms() {
        let mut env = Environment::default();
        env.camera.motion = Motion::Still;
        let g = geometry(&env, 16.0 / 10.0);
        let none = |_: f64| (1.0, [0.5, 0.5]);
        let keys = camera_keys(&env, &g, 16.0 / 9.0, 0, 3_000, &none);
        assert_eq!(keys.len(), 91);
        assert_eq!(keys[0][0], 0.0);
        assert_eq!(keys.last().unwrap()[0], 3_000.0);
        let eye = [keys[0][1], keys[0][2], keys[0][3]];
        let target = [keys[0][4], keys[0][5], keys[0][6]];
        let distance = dot(sub(eye, target), sub(eye, target)).sqrt();
        let tan_half = (env.camera.fov / 2.0).to_radians().tan();
        let dir = norm(sub(eye, target));
        let outline = g.parts[g.screen.part].corners();
        assert!(fits(
            &outline,
            target,
            dir,
            distance * 1.001,
            tan_half,
            16.0 / 9.0,
            env.place.size
        ));
        assert!(!fits(
            &outline,
            target,
            dir,
            distance * 0.95,
            tan_half,
            16.0 / 9.0,
            env.place.size
        ));

        // A 2× zoom at the top left halves the distance and aims into that quarter.
        let zoomed = |_: f64| (2.0, [0.0, 0.0]);
        let keys = camera_keys(&env, &g, 16.0 / 9.0, 0, 100, &zoomed);
        let eye2 = [keys[0][1], keys[0][2], keys[0][3]];
        let target2 = [keys[0][4], keys[0][5], keys[0][6]];
        let d2 = dot(sub(eye2, target2), sub(eye2, target2)).sqrt();
        assert!((d2 - distance / 2.0).abs() < 1e-3, "{d2} vs {distance}");
        let quarter = g.screen.point([0.25, 0.25]);
        assert!(
            dot(sub(target2, quarter), sub(target2, quarter)) < 1e-6,
            "{target2:?} {quarter:?}"
        );
    }

    #[test]
    fn motion_moves_the_camera_and_still_does_not() {
        let mut env = Environment::default();
        let g = geometry(&env, 1.6);
        let none = |_: f64| (1.0, [0.5, 0.5]);
        for motion in Motion::ALL {
            env.camera.motion = motion;
            env.camera.amount = 1.0;
            let keys = camera_keys(&env, &g, 1.6, 0, 8_000, &none);
            let moved = keys
                .windows(2)
                .any(|w| (1..4).any(|i| (w[0][i] - w[1][i]).abs() > 1e-4));
            assert_eq!(moved, motion != Motion::Still, "{motion:?}");
            // Never a jump between frames.
            assert!(
                keys.windows(2)
                    .all(|w| (1..4).all(|i| (w[0][i] - w[1][i]).abs() < 0.1)),
                "{motion:?}"
            );
        }
    }

    #[test]
    fn zooms_are_shared_between_the_picture_and_the_camera() {
        use crate::export::camera::CameraKey;
        let crop = [0.0, 0.0, 1.0, 1.0];
        // A 2× zoom on the top-left quarter.
        let mut keys = vec![
            CameraKey {
                t_ms: 0.0,
                rect: crop,
            },
            CameraKey {
                t_ms: 100.0,
                rect: [0.0, 0.0, 0.5, 0.5],
            },
        ];
        let all_2d = split_zooms(&mut keys.clone(), crop, 0.0);
        assert_eq!(all_2d[1][1], 1.0, "no 3D zoom");
        let zooms = split_zooms(&mut keys, crop, 1.0);
        assert_eq!(keys[1].rect, crop, "the picture stays whole");
        assert_eq!(zooms[1], [100.0, 2.0, 0.25, 0.25]);
        let mut half = vec![CameraKey {
            t_ms: 0.0,
            rect: [0.0, 0.0, 0.5, 0.5],
        }];
        let zooms = split_zooms(&mut half, crop, 0.5);
        assert!((zooms[0][1] - 2f32.sqrt()).abs() < 1e-5);
        let side = half[0].rect[2] - half[0].rect[0];
        assert!((side - 0.5 * 2f32.sqrt()).abs() < 1e-5, "{side}");
        assert_eq!(
            zoom_between(&[[0.0, 1.0, 0.5, 0.5], [100.0, 3.0, 0.0, 1.0]], 50.0),
            (2.0, [0.25, 0.75])
        );
        assert_eq!(zoom_between(&[], 50.0), (1.0, [0.5, 0.5]));
    }

    #[test]
    fn picture_sizes_keep_the_crop_shape_and_never_upscale() {
        assert_eq!(
            picture_size((2560.0, 1600.0), (1920, 1080), 0.0),
            [1920, 1200]
        );
        assert_eq!(
            picture_size((2560.0, 1600.0), (1920, 1080), 1.0),
            [2560, 1600]
        );
        assert_eq!(
            picture_size((1170.0, 2532.0), (1080, 1920), 0.5),
            [1154, 2496]
        );
    }

    #[test]
    fn the_schema_names_every_property() {
        let schema = schema();
        assert_eq!(schema.as_array().unwrap().len(), PROPS.len());
        assert!(schema.to_string().contains("\"camera.motion\""));
    }
}
