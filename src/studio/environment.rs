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
            // An iPhone Pro: 2.5 mm round a 158 mm screen, 8.25 mm thick, its display's corners
            // 0.065 screen heights and the body's that plus the border.
            Self::Phone => (0.016, 0.055, 0.081, 0.5),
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

/// What holds the device up. Everything stands on something: under gravity a device either rests
/// on a stand, lies on the floor, or (`Float`) hangs where it is put, for a void or space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rest {
    /// Leans back on a stand standing on the floor: its bottom edge on the base, its back
    /// against the stand.
    #[default]
    Stand,
    /// Lies on its back on the floor (a phone rocks onto its camera).
    Table,
    /// Held in the air at `lift`.
    Float,
}

/// A short name kept inline, so `Environment` stays `Copy`: a sky's or a surface's id from
/// `look`'s catalogue, or a painted one's.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Name {
    len: u8,
    bytes: [u8; 23],
}

impl Name {
    pub const fn new(s: &str) -> Self {
        let b = s.as_bytes();
        let mut bytes = [0u8; 23];
        let mut i = 0;
        while i < b.len() && i < 23 {
            bytes[i] = b[i];
            i += 1;
        }
        Self {
            len: i as u8,
            bytes,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl Serialize for Name {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Name::new(&s))
    }
}

/// The painted surfaces, drawn by the shader alone: plain, poured concrete (fine grain, broad
/// stains), wooden boards (14 cm, running away from the camera) and 60 cm stone tiles.
pub const PAINTED_SURFACES: [&str; 4] = ["plain", "concrete", "wood", "tile"];

/// What a choice is made from when its list is `look`'s catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assets {
    /// "painted", every sky in the catalogue, then "own" (the document's sky file).
    Sky,
    /// The painted surfaces, then every scanned one in the catalogue.
    Surface,
}

impl Assets {
    /// A catalogue choice's credit: its line ("by …, from Poly Haven (CC0 1.0)"), its page at
    /// its source and the source's support page. None for ours.
    pub fn credit(id: &str) -> Option<(String, String, &'static str)> {
        let (source, source_id) = look::catalogue::SKIES
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.source, s.source_id))
            .or_else(|| {
                look::catalogue::SURFACES
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| (s.source, s.source_id))
            })?;
        Some((
            look::credits::line(source, source_id),
            source.page(source_id),
            look::credits::support(source),
        ))
    }

    /// Each choice: its id, its label and who made it (empty for ours).
    pub fn choices(self) -> Vec<(&'static str, &'static str, &'static str)> {
        match self {
            Assets::Sky => std::iter::once(("painted", "Painted", ""))
                .chain(
                    look::catalogue::SKIES
                        .iter()
                        .map(|s| (s.id, s.label, s.source.name())),
                )
                .chain(std::iter::once(("own", "Your own", "")))
                .collect(),
            Assets::Surface => [
                ("plain", "Plain", ""),
                ("concrete", "Painted concrete", ""),
                ("wood", "Painted boards", ""),
                ("tile", "Painted tiles", ""),
            ]
            .into_iter()
            .chain(
                look::catalogue::SURFACES
                    .iter()
                    .map(|s| (s.id, s.label, s.source.name())),
            )
            .collect(),
        }
    }
}

/// The curve scene light is mapped to the picture's with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    /// Khronos PBR Neutral: colours as they are up to 0.76, highlights rolled off with their
    /// hue. Keeps the screen's picture true.
    #[default]
    Neutral,
    /// AgX: highlights fade to white the way film's do.
    Film,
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
    /// Height above the floor, in screen heights (a display's stand, or floating).
    pub lift: f32,
    /// What holds it up.
    pub rest: Rest,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            tilt: 6.0,
            turn: -16.0,
            roll: 0.0,
            size: 0.74,
            lift: 0.14,
            rest: Rest::Stand,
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
            fov: 30.0,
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
    /// What the floor is made of: a painted surface (`PAINTED_SURFACES`) or a scanned one from
    /// `look`'s catalogue (fetched on first use; painted like it until then).
    pub surface: Name,
    /// The surface's pattern, times its real size.
    pub scale: f32,
    /// Hills on the horizon, far off in the haze.
    pub hills: f32,
    /// The sun's disc and glow in the sky.
    pub sun: f32,
    /// What lights the world and fills its background: "painted" (the colours, hills and sun
    /// above), a photographed place from `look`'s catalogue (its light, its sun and its ground),
    /// or "own" (the document's sky file).
    pub sky: Name,
    /// How far the floor reaches before the sky's own photographed ground, metres.
    pub reach: f32,
    /// How out of focus the sky behind is (0 sharp; a 2K sky is soft up close anyway).
    pub blur: f32,
}

impl Default for World {
    fn default() -> Self {
        Self {
            top: Rgb::hex(0x4a7fc1),
            bottom: Rgb::hex(0xd8e3ec),
            floor_on: true,
            floor: Rgb::hex(0xbdb8ae),
            reflect: 0.18,
            rough: 0.45,
            grid: 0.0,
            grid_color: Rgb::hex(0x8fa3c7),
            fog: 0.05,
            particles: 0.0,
            particle_color: Rgb::hex(0xffffff),
            particle_size: 0.3,
            surface: Name::new("concrete"),
            scale: 1.0,
            hills: 0.35,
            sun: 0.6,
            sky: Name::new("painted"),
            reach: 4.0,
            blur: 0.35,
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
    pub tone: Tone,
}

impl Default for Finish {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            bloom: 0.12,
            vignette: 0.2,
            grain: 0.05,
            tone: Tone::Neutral,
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
    Number {
        min: f32,
        max: f32,
    },
    Color,
    Toggle,
    Choice(&'static [&'static str]),
    /// A choice from `look`'s catalogue (and the painted ones), read when asked.
    Asset(Assets),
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
        "height above the floor, in screen heights (floating, or a display's stand)",
    ),
    Prop {
        path: "place.rest",
        kind: Kind::Choice(&["stand", "table", "float"]),
        about: "what holds the device up: leaning on a stand, lying on the floor, or floating",
    },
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
    Prop {
        path: "world.surface",
        kind: Kind::Asset(Assets::Surface),
        about: "what the floor is made of, at its real size: painted, or a scanned surface (Poly Haven, fetched on first use)",
    },
    num(
        "world.scale",
        0.25,
        4.0,
        "the surface's pattern, times its real size",
    ),
    num(
        "world.hills",
        0.0,
        1.0,
        "hills on the horizon, far off in the haze",
    ),
    num("world.sun", 0.0, 1.0, "the sun's disc and glow in the sky"),
    Prop {
        path: "world.sky",
        kind: Kind::Asset(Assets::Sky),
        about: "what lights the world and fills its background: painted, a photographed place (Poly Haven, fetched on first use; its own light, sun and ground), or your own HDR sky",
    },
    num(
        "world.reach",
        0.5,
        30.0,
        "how far the floor reaches before the sky's own ground, metres",
    ),
    num("world.blur", 0.0, 1.0, "how out of focus the sky behind is"),
    num("finish.exposure", -2.0, 2.0, "brightness in stops"),
    num("finish.bloom", 0.0, 1.0, "glow around bright parts"),
    num("finish.vignette", 0.0, 1.0, "darker corners"),
    num("finish.grain", 0.0, 1.0, "film grain"),
    Prop {
        path: "finish.tone",
        kind: Kind::Choice(&["neutral", "film"]),
        about: "the tone curve: neutral keeps the screen's colours true, film rolls bright colours off to white like film",
    },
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

/// `props` for the window and the on-device model: path, about, kind and range or choices, and
/// the value in `defaults` (the window puts a control back to it).
pub(crate) fn schema_of(props: &[Prop], defaults: &Value) -> Value {
    Value::Array(
        props
            .iter()
            .map(|p| {
                let mut o = Map::new();
                o.insert("path".into(), p.path.into());
                o.insert("about".into(), p.about.into());
                if let Some(v) = at(defaults, p.path) {
                    o.insert("default".into(), v.clone());
                }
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
                    Kind::Asset(assets) => {
                        let choices = assets.choices();
                        o.insert("kind".into(), "choice".into());
                        o.insert(
                            "choices".into(),
                            choices.iter().map(|c| c.0).collect::<Vec<_>>().into(),
                        );
                        o.insert(
                            "labels".into(),
                            choices.iter().map(|c| c.1).collect::<Vec<_>>().into(),
                        );
                        o.insert(
                            "credits".into(),
                            choices.iter().map(|c| c.2).collect::<Vec<_>>().into(),
                        );
                        // Who made each, its page and where to support its source ("" for ours).
                        let credit: Vec<_> = choices.iter().map(|c| Assets::credit(c.0)).collect();
                        let part = |f: fn(&(String, String, &str)) -> String| -> Value {
                            credit
                                .iter()
                                .map(|c| c.as_ref().map(f).unwrap_or_default())
                                .collect::<Vec<_>>()
                                .into()
                        };
                        o.insert("bylines".into(), part(|c| c.0.clone()));
                        o.insert("pages".into(), part(|c| c.1.clone()));
                        o.insert("supports".into(), part(|c| c.2.to_owned()));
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
        Kind::Choice(choices) => pick(choices.iter().copied(), value),
        Kind::Asset(assets) => {
            let choices = assets.choices();
            // By id or by label ("Small studio", "worn concrete").
            pick(choices.iter().map(|c| c.0), value).or_else(|| {
                let wanted = squash(value.as_str()?);
                choices
                    .iter()
                    .find(|c| squash(c.1) == wanted)
                    .map(|c| Value::String(c.0.to_owned()))
            })
        }
    }
}

/// Letters and digits only, lower case: how a choice is matched ("Push in", "pushIn", "push-in").
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn pick<'a>(mut choices: impl Iterator<Item = &'a str>, value: &Value) -> Option<Value> {
    let wanted = squash(value.as_str()?);
    choices
        .find(|c| squash(c) == wanted)
        .map(|c| Value::String(c.to_owned()))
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
        preset("Phone hero", &|e| {
            e.set_device(DeviceKind::Phone);
            e.device.color = Rgb::hex(0xbdb7ad);
            e.place = Place {
                tilt: 13.0,
                turn: 20.0,
                size: 0.82,
                rest: Rest::Stand,
                ..Place::default()
            };
            e.camera.height = 6.0;
            e.camera.motion = Motion::PushIn;
            e.camera.amount = 0.35;
            e.camera.focus = 0.2;
            e.light = Light {
                direction: -48.0,
                height: 38.0,
                key: 1.25,
                color: Rgb::hex(0xfff0dc),
                fill: 0.15,
                rim: 0.35,
                rim_color: Rgb::hex(0xdde8ff),
                ambient: 0.6,
                glow: 0.3,
                softness: 0.35,
            };
            e.world = World {
                top: Rgb::hex(0x1f5aa8),
                bottom: Rgb::hex(0xc9dcee),
                floor: Rgb::hex(0xd9d4ca),
                reflect: 0.18,
                rough: 0.35,
                fog: 0.25,
                surface: Name::new("tile"),
                hills: 0.6,
                sun: 0.6,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.15,
                vignette: 0.18,
                grain: 0.04,
                ..Finish::default()
            };
        }),
        preset("Golden hour", &|e| {
            e.set_device(DeviceKind::Phone);
            e.device.color = Rgb::hex(0x3b3b3d);
            e.place = Place {
                tilt: 14.0,
                turn: -18.0,
                size: 0.8,
                rest: Rest::Stand,
                ..Place::default()
            };
            e.camera.height = 5.0;
            e.camera.motion = Motion::Drift;
            e.camera.amount = 0.3;
            e.camera.focus = 0.35;
            e.light = Light {
                direction: 150.0,
                height: 9.0,
                key: 1.7,
                color: Rgb::hex(0xffb16a),
                fill: 0.25,
                rim: 0.4,
                rim_color: Rgb::hex(0xffd8a8),
                ambient: 0.45,
                glow: 0.45,
                softness: 0.3,
            };
            e.world = World {
                top: Rgb::hex(0x3d4f86),
                bottom: Rgb::hex(0xf4b382),
                floor: Rgb::hex(0x9c8f80),
                reflect: 0.12,
                rough: 0.5,
                fog: 0.4,
                surface: Name::new("concrete"),
                hills: 0.6,
                sun: 1.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.3,
                vignette: 0.25,
                grain: 0.05,
                ..Finish::default()
            };
        }),
        preset("Desk", &|e| {
            e.set_device(DeviceKind::Phone);
            e.device.color = Rgb::hex(0xe2e2df);
            e.place = Place {
                turn: -14.0,
                size: 0.8,
                rest: Rest::Table,
                ..Place::default()
            };
            e.camera.height = 58.0;
            e.camera.motion = Motion::Drift;
            e.camera.amount = 0.25;
            e.camera.focus = 0.45;
            e.light = Light {
                direction: -70.0,
                height: 40.0,
                key: 1.2,
                color: Rgb::hex(0xffeedb),
                fill: 0.2,
                rim: 0.0,
                ambient: 0.55,
                glow: 0.4,
                softness: 0.55,
                ..Light::default()
            };
            e.world = World {
                top: Rgb::hex(0x7d93ad),
                bottom: Rgb::hex(0xe8e2d8),
                floor: Rgb::hex(0x9a6b45),
                reflect: 0.12,
                rough: 0.45,
                fog: 0.2,
                surface: Name::new("wood"),
                hills: 0.0,
                sun: 0.0,
                ..World::default()
            };
            e.finish.vignette = 0.22;
        }),
        preset("Night desk", &|e| {
            e.set_device(DeviceKind::Laptop);
            e.device.color = Rgb::hex(0x9ea2a9);
            e.place = Place {
                tilt: 14.0,
                turn: -22.0,
                size: 0.8,
                lift: 0.0,
                ..Place::default()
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
                top: Rgb::hex(0x060812),
                bottom: Rgb::hex(0x1d2540),
                floor: Rgb::hex(0x5a3a26),
                reflect: 0.2,
                rough: 0.5,
                fog: 0.5,
                surface: Name::new("wood"),
                hills: 0.3,
                sun: 0.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.35,
                vignette: 0.45,
                grain: 0.1,
                ..Finish::default()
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
                bottom: Rgb::hex(0x3a1050),
                floor: Rgb::hex(0x0b0912),
                reflect: 0.55,
                rough: 0.25,
                grid: 0.7,
                grid_color: Rgb::hex(0xff3fd2),
                fog: 0.35,
                particles: 0.45,
                particle_color: Rgb::hex(0x58e6ff),
                particle_size: 0.25,
                surface: Name::new("tile"),
                hills: 0.45,
                sun: 0.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.1,
                bloom: 0.6,
                vignette: 0.4,
                grain: 0.08,
                ..Finish::default()
            };
        }),
        preset("Gallery", &|e| {
            e.set_device(DeviceKind::Display);
            e.device.color = Rgb::hex(0xe9e9eb);
            e.place = Place {
                tilt: 0.0,
                turn: -12.0,
                size: 0.66,
                lift: 0.22,
                ..Place::default()
            };
            e.camera.motion = Motion::PushIn;
            e.camera.amount = 0.3;
            e.camera.focus = 0.15;
            e.light.key = 1.1;
            e.light.softness = 0.85;
            e.light.glow = 0.15;
            e.world = World {
                top: Rgb::hex(0xdfe3e8),
                bottom: Rgb::hex(0xf6f6f4),
                floor: Rgb::hex(0xe2dfda),
                reflect: 0.1,
                rough: 0.5,
                fog: 0.6,
                surface: Name::new("tile"),
                hills: 0.0,
                sun: 0.0,
                ..World::default()
            };
            e.finish.vignette = 0.08;
        }),
        preset("Sunset", &|e| {
            e.place.turn = 24.0;
            e.place.tilt = 10.0;
            e.camera.height = 4.0;
            e.light = Light {
                direction: 155.0,
                height: 7.0,
                key: 1.8,
                color: Rgb::hex(0xff9a52),
                fill: 0.3,
                rim: 0.6,
                rim_color: Rgb::hex(0xffcf8a),
                ambient: 0.4,
                glow: 0.4,
                softness: 0.35,
            };
            e.world = World {
                top: Rgb::hex(0x2d2463),
                bottom: Rgb::hex(0xf39a6b),
                floor: Rgb::hex(0xb08a70),
                reflect: 0.2,
                rough: 0.4,
                fog: 0.45,
                hills: 0.7,
                sun: 1.0,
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
                rest: Rest::Float,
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
                hills: 0.0,
                sun: 0.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.4,
                vignette: 0.5,
                grain: 0.06,
                ..Finish::default()
            };
        }),
        preset("Paper", &|e| {
            e.set_device(DeviceKind::Tablet);
            e.device.color = Rgb::hex(0xf7f5f0);
            e.place = Place {
                size: 0.78,
                rest: Rest::Table,
                ..Place::default()
            };
            e.camera.motion = Motion::Still;
            e.camera.height = 62.0;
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
                fog: 0.2,
                surface: Name::new("plain"),
                hills: 0.0,
                sun: 0.0,
                ..World::default()
            };
            e.finish = Finish {
                exposure: 0.0,
                bloom: 0.0,
                vignette: 0.1,
                grain: 0.12,
                ..Finish::default()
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
                bottom: Rgb::hex(0x2a5aa0),
                floor: Rgb::hex(0x123468),
                reflect: 0.1,
                rough: 0.6,
                grid: 0.55,
                grid_color: Rgb::hex(0xb9d4ff),
                fog: 0.3,
                surface: Name::new("plain"),
                hills: 0.25,
                sun: 0.0,
                ..World::default()
            };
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
    /// Casts shadows and darkens what is near it: the body and the stand. Buttons, lenses and
    /// the glass on a body don't (the body already does), which keeps the pass fast.
    pub casts: bool,
    /// A clear coat over the colour (0–1): polished glass on a phone's face and back.
    pub coat: f32,
}

const IDENTITY: Rot = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl Part {
    fn new(center: V, axes: Rot, half: V, radius: f32, bevel: f32) -> Self {
        Self {
            center,
            axes,
            half,
            radius,
            bevel,
            color: [0.5; 3],
            rough: 0.5,
            metal: 0.0,
            casts: false,
            coat: 0.0,
        }
    }

    fn finish(mut self, color: V, rough: f32, metal: f32, coat: f32) -> Self {
        self.color = color;
        self.rough = rough;
        self.metal = metal;
        self.coat = coat;
        self
    }

    fn casting(mut self) -> Self {
        self.casts = true;
        self
    }

    /// This part placed by `axes` about the origin, then moved to `origin`.
    fn moved(&self, origin: V, axes: &Rot) -> Self {
        Self {
            center: add(origin, apply(axes, self.center)),
            axes: compose(axes, &self.axes),
            ..self.clone()
        }
    }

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
        self.corners().iter().map(|c| c[1]).fold(f32::MAX, f32::min)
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
    /// A phone's Dynamic Island over the picture: centre x, y and half width, height along the
    /// screen's x and y, and its corner radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub island: Option<[f32; 5]>,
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
    /// The parts the camera keeps in the frame: the device, and what it stands on.
    pub framed: Vec<usize>,
}

/// World units in a metre: the screen is 1 high, so a phone's world is bigger than a display's.
pub fn units_per_metre(kind: DeviceKind) -> f32 {
    match kind {
        DeviceKind::Phone => 1.0 / 0.155,
        DeviceKind::Tablet => 1.0 / 0.24,
        DeviceKind::Laptop => 1.0 / 0.19,
        DeviceKind::Display => 1.0 / 0.33,
        DeviceKind::Card => 1.0 / 0.2,
    }
}

/// A slab device (card, phone, tablet) in its own frame: centred on the origin, x right, y up,
/// its screen facing +z. Returns the parts, which one carries the screen, the screen's half size
/// and corner radius, the island, and the body's half size.
struct Slab {
    parts: Vec<Part>,
    screen_part: usize,
    screen_half: [f32; 2],
    screen_radius: f32,
    island: Option<[f32; 5]>,
    half: V,
    /// How far the back's most raised point stands out, and how far up from the bottom it is:
    /// what a phone lying on its back rocks onto.
    bump: Option<(f32, f32)>,
}

fn slab(env: &Environment, w: f32) -> Slab {
    let d = &env.device;
    let h = 1.0_f32;
    // A phone held sideways keeps its own proportions: its sizes go by its long side.
    let k = if d.kind == DeviceKind::Phone && w > 1.0 {
        w
    } else {
        1.0
    };
    let b = d.bezel * k;
    let (hx, hy, hz) = (w / 2.0 + b, h / 2.0 + b, (d.depth * k / 2.0).max(0.002));
    let radius = (d.corners * k).min(hx.min(hy));
    let screen_radius = if b > 0.0 {
        (radius - b).max(radius * 0.25)
    } else {
        radius
    };
    let body = d.color.linear();
    if d.kind != DeviceKind::Phone {
        let metal = if d.kind == DeviceKind::Tablet {
            0.85
        } else {
            0.2
        };
        let part = Part::new(
            [0.0; 3],
            IDENTITY,
            [hx, hy, hz],
            radius,
            (hz * 0.8).min(0.012),
        )
        .finish(body, 0.35, metal, 0.0)
        .casting();
        return Slab {
            parts: vec![part],
            screen_part: 0,
            screen_half: [w / 2.0, h / 2.0],
            screen_radius,
            island: None,
            half: [hx, hy, hz],
            bump: None,
        };
    }
    // An iPhone Pro, in the picture's shape. Sizes are in its own screen heights (the long side
    // of the screen), measured off a 16 Pro Max: `u` is that height in world units.
    let portrait = w <= 1.0;
    let u = if portrait { h } else { w };
    let short = if portrait { w } else { h };
    // The frame is titanium; the glass sits in it, a hair proud, inset by the frame's lip.
    let frame = Part::new(
        [0.0; 3],
        IDENTITY,
        [hx, hy, hz],
        radius,
        (0.0068 * u).min(hz * 0.6),
    )
    .finish(body, 0.3, 1.0, 0.0)
    .casting();
    let lip = 0.0034 * u;
    let glass_half = 0.0011 * u;
    let proud = 0.0004 * u;
    let glass_z = hz + proud - glass_half;
    let face = Part::new(
        [0.0, 0.0, glass_z],
        IDENTITY,
        [hx - lip, hy - lip, glass_half],
        radius - lip,
        glass_half * 0.8,
    )
    .finish([0.0035, 0.0037, 0.004], 0.05, 0.0, 1.0);
    let back_tint = Rgb(d.color.0).mix(Rgb::hex(0xffffff), 0.06).linear();
    let back = Part::new(
        [0.0, 0.0, -glass_z],
        IDENTITY,
        [hx - lip, hy - lip, glass_half],
        radius - lip,
        glass_half * 0.8,
    )
    .finish(back_tint, 0.48, 0.0, 0.35);
    let mut parts = vec![frame, face, back];

    // The camera plateau, top left as you look at the back (+x from the front), and its lenses.
    // Positions are along the phone's long side (`along`) and across it (`across`).
    let place = |across: f32, along: f32, z: f32| -> V {
        if portrait {
            [across, along, z]
        } else {
            // Landscape: the phone's top is to the left.
            [-along, across, z]
        }
    };
    let (long_half, short_half) = if portrait { (hy, hx) } else { (hx, hy) };
    let side = 0.272 * u;
    let margin = 0.027 * u;
    let plateau_half = 0.0021 * u;
    let back_face = hz + proud;
    let plateau_z = -(back_face + plateau_half) + 0.0002 * u;
    let (pc_across, pc_along) = (
        short_half - margin - side / 2.0,
        long_half - margin - side / 2.0,
    );
    let plateau = Part::new(
        place(pc_across, pc_along, plateau_z),
        IDENTITY,
        [side / 2.0, side / 2.0, plateau_half],
        0.056 * u,
        0.0014 * u,
    )
    .finish(back_tint, 0.14, 0.0, 1.0);
    parts.push(plateau);
    let lens_r = 0.046 * u;
    let lens_half = 0.0034 * u;
    let lens_z = plateau_z - plateau_half - lens_half + 0.0012 * u;
    let step = 0.061 * u;
    let mut bump = (0.0_f32, f32::MAX);
    for (da, dl) in [(step, step), (step, -step), (-step, 0.0)] {
        let center = place(pc_across + da, pc_along + dl, lens_z);
        parts.push(
            Part::new(
                center,
                IDENTITY,
                [lens_r, lens_r, lens_half],
                lens_r,
                0.0012 * u,
            )
            .finish([0.012, 0.013, 0.016], 0.06, 0.5, 1.0),
        );
        let out = -(lens_z - lens_half) - back_face;
        let up = pc_along + dl - lens_r + long_half;
        if up < bump.1 {
            bump = (out, up);
        }
    }

    // The buttons stand out of the frame's flat sides: the Action button and volume on the
    // left, the side button and Camera Control on the right. `from_top` and `length` along the
    // long side; Camera Control is sapphire, nearly flush.
    let buttons: [(f32, f32, f32, bool); 5] = [
        (-1.0, 0.185, 0.05, false),
        (-1.0, 0.275, 0.085, false),
        (-1.0, 0.37, 0.085, false),
        (1.0, 0.30, 0.125, false),
        (1.0, 0.66, 0.115, true),
    ];
    for (sign, from_top, length, sapphire) in buttons {
        let thick = 0.0085 * u;
        let out = if sapphire { 0.0009 * u } else { 0.0026 * u };
        let half_out = 0.003 * u;
        let along = long_half - from_top * u;
        // Its own x runs along the phone, y through its thickness, z out of the side.
        let (axes, center) = if portrait {
            let x = [0.0, sign * -1.0, 0.0];
            let axes = [x, [0.0, 0.0, 1.0], cross(x, [0.0, 0.0, 1.0])];
            (axes, [sign * (hx + out - half_out), along, 0.0])
        } else {
            let x = [sign * -1.0, 0.0, 0.0];
            let axes = [x, [0.0, 0.0, 1.0], cross(x, [0.0, 0.0, 1.0])];
            (axes, [-along, sign * (hy + out - half_out), 0.0])
        };
        let (color, rough, metal, coat) = if sapphire {
            ([0.02, 0.021, 0.024], 0.08, 0.0, 1.0)
        } else {
            (body, 0.3, 1.0, 0.0)
        };
        parts.push(
            Part::new(
                center,
                axes,
                [length * u / 2.0, thick, half_out],
                thick,
                0.0016 * u,
            )
            .finish(color, rough, metal, coat),
        );
    }

    // The Dynamic Island: 126 × 37 pt on a 440 pt wide screen, 11 pt below its top edge.
    let (iw, ih, gap) = (0.286 * short, 0.0387 * u, 0.0115 * u);
    let island = if portrait {
        [0.0, h / 2.0 - gap - ih / 2.0, iw / 2.0, ih / 2.0, ih / 2.0]
    } else {
        [-w / 2.0 + gap + ih / 2.0, 0.0, ih / 2.0, iw / 2.0, ih / 2.0]
    };
    Slab {
        parts,
        screen_part: 1,
        screen_half: [w / 2.0, h / 2.0],
        screen_radius: (radius - b).max(0.0),
        island: Some(island),
        half: [hx, hy, hz],
        bump: Some(bump),
    }
}

/// Brushed aluminium for stands.
fn aluminium() -> V {
    Rgb::hex(0xc3c6cb).linear()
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
    let panel = |center: V, axes: Rot| {
        Part::new(center, axes, [hx, hy, hz], radius, bevel)
            .finish(body, 0.35, metal, 0.0)
            .casting()
    };
    let screen_of = |part: &Part, index: usize, half: [f32; 2], radius: f32| Screen {
        part: index,
        center: add(part.center, mul(part.axes[2], part.half[2])),
        x: part.axes[0],
        y: part.axes[1],
        half,
        radius,
        gloss: d.gloss,
        island: None,
    };
    let lighter = Rgb(d.color.0).mix(Rgb::hex(0xffffff), 0.12).linear();
    match d.kind {
        DeviceKind::Card | DeviceKind::Phone | DeviceKind::Tablet => {
            let slab = slab(env, w);
            let [hx, hy, hz] = slab.half;
            let turn = rot_y(p.turn);
            let mut parts: Vec<Part>;
            let mut stand = Vec::new();
            match p.rest {
                Rest::Float => {
                    let axes = compose(&turn, &compose(&rot_x(-p.tilt), &rot_z(p.roll)));
                    parts = slab
                        .parts
                        .iter()
                        .map(|q| q.moved([0.0; 3], &axes))
                        .collect();
                    let low = parts.iter().map(Part::lowest).fold(f32::MAX, f32::min);
                    for q in &mut parts {
                        q.center[1] += p.lift - low;
                    }
                }
                Rest::Table => {
                    // On its back; a phone rocks onto its camera, its top raised that much.
                    let rock = slab
                        .bump
                        .map_or(0.0, |(out, up)| (out / up.max(0.05)).atan().to_degrees());
                    let axes = compose(&turn, &compose(&rot_x(-(90.0 - rock)), &rot_z(p.roll)));
                    parts = slab
                        .parts
                        .iter()
                        .map(|q| q.moved([0.0; 3], &axes))
                        .collect();
                    let low = parts.iter().map(Part::lowest).fold(f32::MAX, f32::min);
                    for q in &mut parts {
                        q.center[1] -= low;
                    }
                }
                Rest::Stand => {
                    // Leaning back on a stand: its back-bottom edge on the base, its back on the
                    // stand's plate, a lip in front of its bottom edge. Built facing +z, then
                    // turned.
                    let tilt = p.tilt.clamp(6.0, 35.0);
                    let lean = rot_x(-tilt);
                    // Its sizes are a real stand's, in millimetres.
                    let mm = units_per_metre(d.kind) / 1000.0;
                    let base_h = 6.0 * mm;
                    let edge = apply(&lean, [0.0, -hy, -hz]);
                    let center = [0.0, base_h - edge[1], -edge[2]];
                    parts = slab.parts.iter().map(|q| q.moved(center, &lean)).collect();
                    let width = (2.0 * hx * 0.78).min(1.4);
                    let metal_color = aluminium();
                    let front = add(center, apply(&lean, [0.0, -hy, hz]));
                    let lip_h = 6.0 * mm;
                    let lip_d = 4.0 * mm;
                    let lip = Part::new(
                        [0.0, base_h + lip_h / 2.0, front[2] + lip_d / 2.0 + 0.002],
                        IDENTITY,
                        [width / 2.0, lip_h / 2.0, lip_d / 2.0],
                        lip_d * 0.45,
                        lip_d * 0.4,
                    )
                    .finish(metal_color, 0.38, 0.9, 0.0)
                    .casting();
                    let plate_t = 4.0 * mm;
                    let plate_l = (hy * 2.0 * 0.5).min(0.6);
                    let plate = Part::new(
                        [0.0, -hy + plate_l / 2.0, -hz - plate_t / 2.0 - 0.6 * mm],
                        IDENTITY,
                        [width * 0.42, plate_l / 2.0, plate_t / 2.0],
                        0.02,
                        plate_t * 0.4,
                    )
                    .finish(metal_color, 0.38, 0.9, 0.0)
                    .casting()
                    .moved(center, &lean);
                    // A strut from the plate's top down to the back of the base.
                    let top = add(
                        center,
                        apply(&lean, [0.0, -hy + plate_l * 0.9, -hz - plate_t * 1.2]),
                    );
                    let foot = [0.0, base_h, top[2] - (top[1] - base_h) * 0.55];
                    let along = sub(top, foot);
                    let length = dot(along, along).sqrt();
                    let y_axis = norm(along);
                    let x_axis = [1.0, 0.0, 0.0];
                    let z_axis = cross(x_axis, y_axis);
                    let strut = Part::new(
                        mul(add(top, foot), 0.5),
                        [x_axis, y_axis, z_axis],
                        [width * 0.32, length / 2.0, plate_t / 2.0],
                        0.015,
                        plate_t * 0.4,
                    )
                    .finish(metal_color, 0.38, 0.9, 0.0)
                    .casting();
                    // The base lies flat: its own x–y is the floor's plane.
                    let (back_z, front_z) = (foot[2] - 12.0 * mm, front[2] + lip_d + 10.0 * mm);
                    let base = Part::new(
                        [0.0, base_h / 2.0, (back_z + front_z) / 2.0],
                        rot_x(-90.0),
                        [width / 2.0 + 0.02, (front_z - back_z) / 2.0, base_h / 2.0],
                        8.0 * mm,
                        base_h * 0.35,
                    )
                    .finish(metal_color, 0.42, 0.9, 0.0)
                    .casting();
                    stand = vec![base, lip, plate, strut];
                    parts = parts.iter().map(|q| q.moved([0.0; 3], &turn)).collect();
                    stand = stand.iter().map(|q| q.moved([0.0; 3], &turn)).collect();
                }
            }
            let body = &parts[0];
            let face = &parts[slab.screen_part];
            let mut screen = Screen {
                part: slab.screen_part,
                center: add(face.center, mul(face.axes[2], face.half[2])),
                x: body.axes[0],
                y: body.axes[1],
                half: slab.screen_half,
                radius: slab.screen_radius,
                gloss: d.gloss,
                island: slab.island,
            };
            if slab.screen_part == 0 {
                screen.radius = screen_radius;
            }
            let device = parts.len();
            parts.extend(stand);
            Geometry {
                framed: (0..parts.len())
                    .filter(|&i| i < device.min(1) || i >= device)
                    .collect(),
                parts,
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
            let neck = Part::new(
                apply(&stand, [0.0, neck_h / 2.0, back]),
                stand,
                [0.06, neck_h / 2.0, 0.018],
                0.02,
                0.01,
            )
            .finish(lighter, 0.3, 0.7, 0.0)
            .casting();
            let foot = Part::new(
                apply(&stand, [0.0, 0.009, back + 0.06]),
                stand,
                [(hx * 0.42).min(0.4), 0.009, 0.17],
                0.05,
                0.006,
            )
            .finish(lighter, 0.3, 0.7, 0.0)
            .casting();
            let screen = screen_of(&part, 0, [w / 2.0, h / 2.0], screen_radius);
            Geometry {
                parts: vec![part, neck, foot],
                screen,
                framed: vec![0],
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
            let base = Part::new(
                apply(&turn, [0.0, base_h, depth]),
                turn,
                [hx, base_h, depth],
                radius.min(0.04),
                0.008,
            )
            .finish(body, 0.35, metal, 0.0)
            .casting();
            let deck = Part::new(
                apply(&turn, [0.0, base_h * 2.0 + 0.0005, depth * 0.78]),
                turn,
                [hx * 0.86, 0.0008, depth * 0.42],
                0.01,
                0.0005,
            )
            .finish(Rgb(d.color.0).scaled(0.35).linear(), 0.7, 0.0, 0.0);
            let screen = screen_of(&lid, 0, [w / 2.0, h / 2.0], screen_radius);
            Geometry {
                parts: vec![lid, base, deck],
                screen,
                framed: vec![0, 1, 2],
            }
        }
    }
}

// MARK: - The camera

/// How far a zoom has the 3D camera go in, and toward where on the screen: `(scale, uv)`.
pub type ZoomAt<'a> = &'a dyn Fn(f64) -> (f32, [f32; 2]);
/// A story's shape at a time: `[distance ×, turn °, lift °]` (`story::Story::camera_shape`).
pub type ShapeAt<'a> = &'a dyn Fn(f64) -> [f32; 3];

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

/// Where to aim and how far back to stand so `points` fill `size` of the frame, centred in it as
/// the camera sees them (perspective puts a box's middle off its picture's middle).
fn centred_fit(points: &[V], aim: V, dir: V, tan_half: f32, aspect: f32, size: f32) -> (V, f32) {
    let mut aim = aim;
    let mut distance = fit_distance(points, aim, dir, tan_half, aspect, size);
    for _ in 0..4 {
        let eye = add(aim, mul(dir, distance));
        let forward = norm(sub(aim, eye));
        let right = norm(cross(forward, [0.0, 1.0, 0.0]));
        let up = cross(right, forward);
        let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for &p in points {
            let v = sub(p, eye);
            let z = dot(v, forward).max(0.05);
            let x = dot(v, right) / (z * tan_half * aspect);
            let y = dot(v, up) / (z * tan_half);
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
        }
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        if cx.abs() < 0.002 && cy.abs() < 0.002 {
            break;
        }
        aim = add(
            aim,
            add(
                mul(right, cx * distance * tan_half * aspect),
                mul(up, cy * distance * tan_half),
            ),
        );
        distance = fit_distance(points, aim, dir, tan_half, aspect, size);
    }
    (aim, distance)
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
    shape: Option<ShapeAt>,
) -> Vec<[f32; 8]> {
    let cam = &env.camera;
    let screen = &geometry.screen;
    let tan_half = (cam.fov.clamp(12.0, 90.0) / 2.0).to_radians().tan();
    let center = screen.center;
    // A device lying on the floor is seen from above; standing, from about eye level.
    let lying = env.place.rest == Rest::Table
        && matches!(
            env.device.kind,
            DeviceKind::Card | DeviceKind::Phone | DeviceKind::Tablet
        );
    let height = if lying {
        cam.height.max(35.0)
    } else {
        cam.height
    };
    let base_dir = direction(cam.orbit, height);
    // The whole device fits (its bezel and edges too), and what it stands on; a laptop's
    // keyboard too. A display's stand may leave the frame.
    let mut outline: Vec<V> = geometry
        .framed
        .iter()
        .filter_map(|&i| geometry.parts.get(i))
        .flat_map(Part::corners)
        .collect();
    if outline.is_empty() {
        outline = screen.corners().to_vec();
    }
    // Aimed at the middle of all of it, so the device and its stand sit centred.
    let (lo, hi) = outline
        .iter()
        .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        });
    let (aim, fit) = centred_fit(
        &outline,
        mul(add(lo, hi), 0.5),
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
        let (mut az, mut el, mut dist) = (cam.orbit, height, fit);
        // A story's shape moves the camera in place of its motion.
        let motion = if shape.is_some() {
            Motion::Still
        } else {
            cam.motion
        };
        if let Some(shape) = shape {
            let [d, turn, lift] = shape(t);
            dist *= d;
            az += turn;
            el = (el + lift).max(2.0);
        }
        match motion {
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
        // From the middle of the whole toward the screen as the zoom goes in.
        let base = add(aim, mul(sub(center, aim), slack));
        let target = add(base, add(mul(screen.x, tx), mul(screen.y, ty)));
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
    /// The painted pattern: 0 plain, 1 concrete, 2 wood, 3 tile (a scanned surface's look-alike
    /// until its maps are here).
    pub surface: u32,
    pub hills: f32,
    pub sun: f32,
    /// World units in a metre, for the floor's pattern and the haze.
    pub metres: f32,
    /// A photographed sky, when one is chosen and here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky: Option<SkyPlan>,
    /// A scanned surface's maps, when one is chosen and here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maps: Option<MapsPlan>,
    /// How far the floor reaches before the sky's own ground, metres.
    pub reach: f32,
}

/// A photographed sky as the helper draws it (`look::bake` measured it).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkyPlan {
    pub path: String,
    /// Its texels capped (within the cone around `coneDir`, at `cap`) and then scaled.
    pub scale: f32,
    pub cap: f32,
    pub cone_dir: V,
    pub cone: f32,
    /// Radians it is turned about the vertical (`look_turn`): its sun comes from the key's way.
    pub turn: f32,
    /// The ambient light's nine coefficients, times the ambient setting.
    pub sh: [V; 9],
    /// How far its ground reaches (0: none) and how high it was taken, metres.
    pub reach: f32,
    pub height: f32,
    /// The mip level the background is seen at.
    pub blur: f32,
}

/// A scanned surface's maps.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapsPlan {
    pub base: String,
    pub normal: String,
    pub arm: String,
    /// World units one repeat of the maps covers, across.
    pub size: f32,
    /// A repeat's height over its width (1: square).
    pub aspect: f32,
    /// Whether its repeats may be broken up (a grain, not boards or tiles).
    pub free: bool,
}

/// The photographed sky and the scanned surface a plan may use, found on disk beforehand
/// (`studio::looks::find`). Without them the plan paints the sky and the floor.
#[derive(Clone, Debug, Default)]
pub struct Looks {
    pub sky: Option<FoundSky>,
    pub surface: Option<FoundSurface>,
}

#[derive(Clone, Debug)]
pub struct FoundSky {
    pub path: std::path::PathBuf,
    pub light: look::bake::Light,
    /// How far its ground reaches (0: none) and how high it was taken, metres.
    pub reach: f32,
    pub height: f32,
}

#[derive(Clone, Debug)]
pub struct FoundSurface {
    /// Colour, normal, and ambient occlusion · roughness · metalness.
    pub maps: [std::path::PathBuf; 3],
    pub metres: f32,
    pub aspect: f32,
    pub free: bool,
}

/// A direction turned `a` radians about the vertical, as `look_turn` turns it.
fn turned(d: V, a: f32) -> V {
    let (s, c) = a.sin_cos();
    [d[0] * c - d[2] * s, d[1], d[2] * c + d[0] * s]
}

/// The painted pattern for a surface name: its own, or a scanned surface's look-alike.
fn painted_kind(name: &str) -> u32 {
    let painted = look::catalogue::surface(name).map_or(name, |s| s.painted);
    PAINTED_SURFACES
        .iter()
        .position(|p| *p == painted)
        .unwrap_or(1) as u32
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
    /// 0 neutral, 1 film (`look_tone`).
    pub tone: u32,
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
    shape: Option<ShapeAt>,
    looks: &Looks,
) -> EnvironmentPlan {
    let env = env.clamped();
    let aspect = picture[0].max(1) as f32 / picture[1].max(1) as f32;
    let geometry = geometry(&env, aspect);
    let keys = camera_keys(
        &env, &geometry, out_aspect, start_ms, end_ms, zoom_at, shape,
    );
    let l = &env.light;
    let w = &env.world;
    let lin = |rgb: Rgb, k: f32| mul(rgb.linear(), k);
    let sky_mix = w.top.mix(w.bottom, 0.5);
    let mut light = LightPlan {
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
    let metres = units_per_metre(env.device.kind);
    let mut world = WorldPlan {
        top: w.top.linear(),
        bottom: w.bottom.linear(),
        floor: w.floor_on.then(|| w.floor.linear()),
        reflect: w.reflect,
        rough: w.rough,
        grid: w.grid,
        grid_color: w.grid_color.linear(),
        fog: w.fog,
        surface: painted_kind(w.surface.as_str()),
        hills: w.hills,
        sun: w.sun,
        metres,
        sky: None,
        maps: looks.surface.as_ref().map(|found| MapsPlan {
            base: found.maps[0].display().to_string(),
            normal: found.maps[1].display().to_string(),
            arm: found.maps[2].display().to_string(),
            size: found.metres * w.scale * metres,
            aspect: found.aspect,
            free: found.free,
        }),
        reach: w.reach,
    };
    if let Some(found) = &looks.sky {
        // The sky lights the world: its sun is the key, turned to come from the key's way at
        // its own height; the rest of it is the ambient; its horizon is the haze.
        let bake = &found.light;
        let azimuth = |d: V| d[0].atan2(-d[2]);
        let turn = azimuth(bake.sun.dir) - azimuth(direction(l.direction, 0.0));
        let ambient = l.ambient / Light::default().ambient;
        light.key = turned(bake.sun.dir, -turn);
        light.key_color = mul(bake.sun.color, l.key / Light::default().key);
        light.softness = (bake.sun.spread / 0.2).clamp(0.05, 1.0);
        let around = [
            (bake.zenith[0] + bake.horizon[0]) * 0.5,
            (bake.zenith[1] + bake.horizon[1]) * 0.5,
            (bake.zenith[2] + bake.horizon[2]) * 0.5,
        ];
        light.fill_color = mul(around, l.fill);
        light.sky = mul(bake.zenith, ambient);
        light.ground = mul(bake.ground, ambient);
        world.top = bake.zenith;
        world.bottom = bake.horizon;
        world.hills = 0.0;
        world.sun = 0.0;
        world.sky = Some(SkyPlan {
            path: found.path.display().to_string(),
            scale: bake.scale,
            cap: bake.cap,
            cone_dir: bake.cone_dir,
            cone: bake.cone,
            turn,
            sh: bake.sh.map(|c| mul(c, ambient)),
            reach: found.reach,
            height: found.height,
            blur: w.blur * 6.0,
        });
    }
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
        tone: match env.finish.tone {
            Tone::Neutral => 0,
            Tone::Film => 1,
        },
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
    schema_of(
        PROPS,
        &serde_json::to_value(Environment::default()).unwrap_or_default(),
    )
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
    fn the_window_gets_each_control_s_default_to_put_it_back() {
        for schema in [schema(), crate::studio::sound::schema()] {
            for prop in schema.as_array().unwrap() {
                assert!(prop.get("default").is_some(), "{prop}");
            }
        }
        let zoom = schema()
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["path"] == "camera.fov")
            .cloned()
            .unwrap();
        assert_eq!(
            zoom["default"],
            serde_json::to_value(Environment::default()).unwrap()["camera"]["fov"]
        );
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
        let keys = camera_keys(&env, &g, 16.0 / 9.0, 0, 3_000, &none, None);
        assert_eq!(keys.len(), 91);
        assert_eq!(keys[0][0], 0.0);
        assert_eq!(keys.last().unwrap()[0], 3_000.0);
        let eye = [keys[0][1], keys[0][2], keys[0][3]];
        let target = [keys[0][4], keys[0][5], keys[0][6]];
        let distance = dot(sub(eye, target), sub(eye, target)).sqrt();
        let tan_half = (env.camera.fov / 2.0).to_radians().tan();
        let dir = norm(sub(eye, target));
        // The device and its stand, all of it, fill the frame.
        let outline: Vec<V> = g
            .framed
            .iter()
            .flat_map(|&i| g.parts[i].corners())
            .collect();
        assert!(g.framed.len() > 1, "the stand is framed too");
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

        // A 2× zoom at the top left halves the distance and aims halfway from the middle of the
        // whole to the screen, into that quarter.
        let zoomed = |_: f64| (2.0, [0.0, 0.0]);
        let keys = camera_keys(&env, &g, 16.0 / 9.0, 0, 100, &zoomed, None);
        let eye2 = [keys[0][1], keys[0][2], keys[0][3]];
        let target2 = [keys[0][4], keys[0][5], keys[0][6]];
        let d2 = dot(sub(eye2, target2), sub(eye2, target2)).sqrt();
        assert!((d2 - distance / 2.0).abs() < 1e-3, "{d2} vs {distance}");
        let quarter = g.screen.point([0.25, 0.25]);
        let expected = sub(quarter, mul(sub(g.screen.center, target), 0.5));
        assert!(
            dot(sub(target2, expected), sub(target2, expected)) < 1e-6,
            "{target2:?} {expected:?}"
        );
    }

    #[test]
    fn a_device_rests_on_what_holds_it() {
        for kind in [DeviceKind::Card, DeviceKind::Phone, DeviceKind::Tablet] {
            let mut env = Environment::default();
            env.set_device(kind);
            env.place.turn = 25.0;
            env.place.roll = 12.0;
            // On a stand: upright (no roll), its lowest point on the base, the stand on the floor.
            env.place.rest = Rest::Stand;
            let g = geometry(&env, 0.46);
            let stand = &g.parts[g.framed[1]..];
            let floor = stand.iter().map(Part::lowest).fold(f32::MAX, f32::min);
            assert!(floor.abs() < 1e-3, "{kind:?} stand at {floor}");
            let device = g.parts[0].lowest();
            let base_top = 6.0 * units_per_metre(kind) / 1000.0;
            assert!(
                (device - base_top).abs() < 2e-3,
                "{kind:?} rests at {device}"
            );
            assert!(g.parts[0].axes[0][1].abs() < 1e-4, "{kind:?} stands level");
            // Lying down: on the floor, face up.
            env.place.rest = Rest::Table;
            let g = geometry(&env, 0.46);
            let low = g.parts.iter().map(Part::lowest).fold(f32::MAX, f32::min);
            assert!(low.abs() < 1e-4, "{kind:?} lies at {low}");
            assert!(g.screen.normal()[1] > 0.99, "{kind:?} faces up");
            assert_eq!(g.framed, vec![0]);
        }
    }

    #[test]
    fn a_phone_is_an_iphone() {
        let mut env = Environment::default();
        env.set_device(DeviceKind::Phone);
        env.place.rest = Rest::Float;
        env.place.turn = 0.0;
        env.place.tilt = 0.0;
        let g = geometry(&env, 1320.0 / 2868.0);
        // Frame, face, back, camera plateau, three lenses, five buttons.
        assert_eq!(g.parts.len(), 12);
        let island = g.screen.island.expect("an island");
        assert!(island[0].abs() < 1e-6 && island[1] > 0.45, "{island:?}");
        // The screen sits on the face glass, in front of the frame.
        assert_eq!(g.screen.part, 1);
        assert!(g.screen.center[2] > g.parts[0].center[2] + g.parts[0].half[2]);
        // Lying on its back it rocks onto its camera: the top is raised.
        env.place.rest = Rest::Table;
        let g = geometry(&env, 1320.0 / 2868.0);
        assert!(g.screen.y[1] > 0.005, "{:?}", g.screen.y);
        // Sideways, the island is at the left.
        env.place.rest = Rest::Float;
        let g = geometry(&env, 2868.0 / 1320.0);
        let island = g.screen.island.unwrap();
        assert!(island[0] < -0.9 && island[2] < island[3], "{island:?}");
    }

    #[test]
    fn motion_moves_the_camera_and_still_does_not() {
        let mut env = Environment::default();
        let g = geometry(&env, 1.6);
        let none = |_: f64| (1.0, [0.5, 0.5]);
        for motion in Motion::ALL {
            env.camera.motion = motion;
            env.camera.amount = 1.0;
            let keys = camera_keys(&env, &g, 1.6, 0, 8_000, &none, None);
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
