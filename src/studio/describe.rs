//! Words to an environment: what a person types in Studio's "Describe it" field ("a laptop on a
//! dark desk, warm light from the left, a bit of fog") read here at once, offline and the same
//! every time. Each clause (split at commas, "and", "with", "but") is read for what it names (a
//! device, a preset, a colour and what it colours, a light's direction, an effect) and how
//! (`more`, `less`, `no`, `a bit`, `very`, a number with `%` or `°`). What it can't place comes
//! back in `unknown`, so the editor can ask the on-device model instead
//! (`scrawl-helper describe-environment`).

use super::environment::{
    Assets, COLOR_NAMES, DeviceKind, Environment, Kind, Motion, Name, PROPS, Preset, Rgb, Tone,
};

/// What a description changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Described {
    pub environment: Environment,
    /// What was understood, a few words each.
    pub understood: Vec<String>,
    /// Words that meant nothing here (not counting the little ones).
    pub unknown: Vec<String>,
}

/// Words that carry no change of their own.
pub(super) const FILLER: &[&str] = &[
    "a",
    "an",
    "the",
    "it",
    "its",
    "make",
    "made",
    "makes",
    "making",
    "with",
    "and",
    "on",
    "in",
    "of",
    "to",
    "at",
    "for",
    "by",
    "is",
    "are",
    "be",
    "should",
    "i",
    "me",
    "my",
    "we",
    "our",
    "you",
    "your",
    "want",
    "like",
    "please",
    "put",
    "set",
    "use",
    "using",
    "add",
    "give",
    "show",
    "have",
    "has",
    "some",
    "bit",
    "little",
    "more",
    "less",
    "very",
    "much",
    "lot",
    "lots",
    "so",
    "too",
    "also",
    "just",
    "scene",
    "environment",
    "look",
    "looks",
    "looking",
    "feel",
    "feeling",
    "style",
    "kind",
    "sort",
    "there",
    "this",
    "that",
    "these",
    "those",
    "recording",
    "video",
    "screen",
    "picture",
    "shot",
    "one",
    "all",
    "can",
    "could",
    "would",
    "maybe",
    "then",
    "but",
    "while",
    "into",
    "onto",
    "from",
    "over",
    "under",
    "up",
    "down",
    "slightly",
    "really",
    "quite",
    "rather",
    "somewhat",
    "way",
    "super",
    "extra",
    "lighting",
    "colour",
    "color",
    "colors",
    "colours",
    "tone",
    "mood",
    "vibe",
    "behind",
    "front",
    "side",
    "away",
    "of",
    "as",
    "if",
    "do",
    "not",
    "dont",
    "don't",
    "keep",
    "let",
    "lets",
    "let's",
    "change",
    "switch",
    "go",
    "turn",
    "same",
    "again",
    "now",
    "background",
    "backdrop",
];

/// Preset names and other words for them.
const PRESET_WORDS: &[(&str, &[&str])] = &[
    (
        "Neon",
        &[
            "neon",
            "cyberpunk",
            "synthwave",
            "tron",
            "cyber",
            "vaporwave",
        ],
    ),
    (
        "Night desk",
        &[
            "night desk",
            "desk at night",
            "late night",
            "night time desk",
        ],
    ),
    ("Gallery", &["gallery", "museum", "exhibition"]),
    ("Sunset", &["sunset", "golden hour", "dusk", "sundown"]),
    (
        "Deep space",
        &["deep space", "outer space", "cosmos", "galaxy"],
    ),
    ("Paper", &["paper"]),
    ("Blueprint", &["blueprint", "schematic"]),
    ("Phone hero", &["phone hero", "hero phone"]),
    ("Studio", &["studio"]),
];

pub(super) struct Clause {
    pub(super) words: Vec<String>,
    pub(super) used: Vec<bool>,
}

impl Clause {
    pub(super) fn new(text: &str) -> Self {
        let words: Vec<String> = text
            .split(|c: char| c.is_whitespace() || c == '/' || c == '-')
            .map(|w| {
                w.trim_matches(|c: char| {
                    !(c.is_alphanumeric() || c == '%' || c == '°' || c == '.' || c == '#')
                })
                .trim_end_matches('.')
                .to_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect();
        let used = vec![false; words.len()];
        Self { words, used }
    }

    /// The first of `any` in the clause (marked used).
    pub(super) fn take(&mut self, any: &[&str]) -> Option<usize> {
        let i = (0..self.words.len())
            .find(|&i| !self.used[i] && any.contains(&self.words[i].as_str()))?;
        self.used[i] = true;
        Some(i)
    }

    /// Whether `phrase` (space separated) is in the clause; marks it used.
    pub(super) fn take_phrase(&mut self, phrase: &str) -> bool {
        let parts: Vec<&str> = phrase.split(' ').collect();
        if parts.len() > self.words.len() {
            return false;
        }
        for start in 0..=self.words.len() - parts.len() {
            if parts
                .iter()
                .enumerate()
                .all(|(k, p)| self.words[start + k] == *p)
            {
                for k in 0..parts.len() {
                    self.used[start + k] = true;
                }
                return true;
            }
        }
        false
    }

    /// Whether `phrase` is in the clause in words not yet used; marks it used.
    pub(super) fn take_free_phrase(&mut self, phrase: &str) -> bool {
        let parts: Vec<&str> = phrase.split(' ').collect();
        let n = parts.len();
        if n > self.words.len() {
            return false;
        }
        for start in 0..=self.words.len() - n {
            if (0..n).all(|k| !self.used[start + k] && self.words[start + k] == parts[k]) {
                for k in 0..n {
                    self.used[start + k] = true;
                }
                return true;
            }
        }
        false
    }

    pub(super) fn has(&self, any: &[&str]) -> bool {
        self.words.iter().any(|w| any.contains(&w.as_str()))
    }

    pub(super) fn has_phrase(&self, phrase: &str) -> bool {
        let parts: Vec<&str> = phrase.split(' ').collect();
        self.words
            .windows(parts.len())
            .any(|w| w.iter().zip(&parts).all(|(a, b)| a == b))
    }

    /// The first number in the clause, as written (`%` and `°` noted).
    pub(super) fn number(&mut self) -> Option<(f32, Unit)> {
        for (i, w) in self.words.iter().enumerate() {
            let (digits, unit) = if let Some(d) = w.strip_suffix('%') {
                (d, Unit::Percent)
            } else if let Some(d) = w.strip_suffix('°') {
                (d, Unit::Degrees)
            } else if let Some(d) = w.strip_suffix("deg") {
                (d, Unit::Degrees)
            } else if let Some(d) = w.strip_suffix("mm") {
                (d, Unit::Millimetres)
            } else {
                (w.as_str(), Unit::Plain)
            };
            if let Ok(v) = digits.parse::<f32>()
                && v.is_finite()
            {
                self.used[i] = true;
                let unit = match self.words.get(i + 1).map(String::as_str) {
                    Some("degrees" | "degree" | "deg") if unit == Unit::Plain => {
                        self.used[i + 1] = true;
                        Unit::Degrees
                    }
                    Some("percent") if unit == Unit::Plain => {
                        self.used[i + 1] = true;
                        Unit::Percent
                    }
                    _ => unit,
                };
                return Some((v, unit));
            }
        }
        None
    }

    /// How the clause asks: off, up or down, how much.
    pub(super) fn how(&mut self) -> How {
        if self
            .take(&[
                "no", "without", "remove", "none", "zero", "disable", "hide", "lose", "kill",
            ])
            .is_some()
            || self.take_phrase("turn off")
            || self.take_phrase("get rid of")
        {
            return How::Off;
        }
        let factor = if self.has(&[
            "bit", "slightly", "little", "touch", "subtle", "hint", "tad", "somewhat",
        ]) {
            0.5
        } else if self.has(&[
            "very", "much", "lot", "lots", "way", "really", "super", "strong", "heavy", "intense",
            "tons", "loads",
        ]) {
            2.0
        } else {
            1.0
        };
        if self.has(&[
            "less", "fewer", "lower", "reduce", "weaker", "decrease", "softer", "lighter",
            "smaller", "thinner",
        ]) {
            How::Down(factor)
        } else if self.has(&[
            "more", "extra", "increase", "stronger", "add", "heavier", "thicker", "denser",
            "bigger", "higher",
        ]) {
            How::Up(factor)
        } else {
            How::Mention(factor)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Unit {
    Plain,
    Percent,
    Degrees,
    Millimetres,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum How {
    Off,
    Up(f32),
    Down(f32),
    /// Named without more or less: make it noticeable, `f` times.
    Mention(f32),
}

fn range(path: &str) -> (f32, f32) {
    PROPS
        .iter()
        .find(|p| p.path == path)
        .and_then(|p| match p.kind {
            Kind::Number { min, max } => Some((min, max)),
            _ => None,
        })
        .unwrap_or((0.0, 1.0))
}

/// A number property moved as the clause asks: `level` is what naming it sets at least.
fn adjust(value: f32, path: &str, how: How, number: Option<(f32, Unit)>, level: f32) -> f32 {
    let (min, max) = range(path);
    let step = (max - min) * 0.15;
    let new = match (number, how) {
        (Some((v, Unit::Percent)), _) => min + (max - min) * v / 100.0,
        (Some((v, _)), _) if max <= 1.0 && v > 1.0 => min + (max - min) * v / 100.0,
        (Some((v, _)), _) => v,
        (None, How::Off) => min.max(0.0).min(max),
        (None, How::Up(f)) => value + step * f,
        (None, How::Down(f)) => value - step * f,
        (None, How::Mention(f)) => value.max((level * f).min(max)),
    };
    new.clamp(min, max)
}

fn color_word(word: &str) -> Option<Rgb> {
    COLOR_NAMES
        .iter()
        .find(|(n, _)| *n == word)
        .map(|(_, hex)| Rgb::hex(*hex))
}

/// What a colour in the clause colours.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Backdrop,
    Floor,
    Light,
    Rim,
    Grid,
    Particles,
    Device,
}

fn target_of(clause: &mut Clause) -> Target {
    let targets: &[(&[&str], Target)] = &[
        (
            &["floor", "ground", "desk", "table", "surface", "stage"],
            Target::Floor,
        ),
        (
            &["rim", "backlight", "outline", "edge", "edges"],
            Target::Rim,
        ),
        (
            &["light", "lights", "lamp", "key", "lit", "sun", "sunlight"],
            Target::Light,
        ),
        (&["grid", "lines"], Target::Grid),
        (
            &[
                "particles",
                "dust",
                "sparkles",
                "stars",
                "bokeh",
                "motes",
                "snow",
            ],
            Target::Particles,
        ),
        (
            &[
                "device", "laptop", "phone", "display", "monitor", "tablet", "body", "frame",
                "bezel", "case", "card",
            ],
            Target::Device,
        ),
        (
            &[
                "background",
                "backdrop",
                "sky",
                "wall",
                "walls",
                "room",
                "world",
                "surroundings",
            ],
            Target::Backdrop,
        ),
    ];
    for (words, target) in targets {
        if clause.has(words) {
            // The device's own words also choose it; leave them for that.
            if *target != Target::Device {
                clause.take(words);
            }
            return *target;
        }
    }
    Target::Backdrop
}

/// Reads `text` into changes to `current`. `presets` are the names it may switch to.
pub fn describe(text: &str, current: &Environment, presets: &[Preset]) -> Described {
    let mut env = *current;
    let mut understood = Vec::new();
    let mut unknown = Vec::new();
    let lower = format!(" {} ", text.to_lowercase().replace(['\n', '\t'], " "));

    // A preset first, as the base the rest changes.
    let mut preset_words: Vec<String> = Vec::new();
    'presets: for (name, words) in PRESET_WORDS {
        for phrase in *words {
            // "warm studio" is a sky, not the Studio preset.
            let in_a_look = LOOK_SKIES
                .iter()
                .chain(LOOK_SURFACES)
                .flat_map(|(_, looks)| looks.iter())
                .any(|look| look.contains(phrase) && lower.contains(&format!(" {look}")));
            if in_a_look {
                continue;
            }
            if lower.contains(&format!(" {phrase} ")) || lower.contains(&format!(" {phrase},")) {
                if let Some(preset) = presets.iter().find(|p| p.name == *name) {
                    env = preset.environment;
                    understood.push(format!("{name} preset"));
                    preset_words.extend(phrase.split(' ').map(str::to_owned));
                }
                break 'presets;
            }
        }
    }
    // The person's own presets by name.
    if preset_words.is_empty() {
        for preset in presets.iter().filter(|p| !p.built_in) {
            let name = preset.name.to_lowercase();
            if lower.contains(&format!(" {name} ")) {
                env = preset.environment;
                understood.push(format!("{} preset", preset.name));
                preset_words.extend(name.split(' ').map(str::to_owned));
                break;
            }
        }
    }
    let flat = [
        "flat wallpaper",
        "no environment",
        "environment off",
        "turn off the environment",
        "plain wallpaper",
        "no 3d",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if flat {
        env.on = false;
        return Described {
            environment: env,
            understood: vec!["the flat frame".into()],
            unknown,
        };
    }
    env.on = true;

    let normalized = lower
        .replace(" and ", ",")
        .replace(" with ", ",")
        .replace(" but ", ",")
        .replace(" then ", ",")
        .replace(" plus ", ",")
        .replace(';', ",")
        .replace(". ", ",");
    for text in normalized.split(',') {
        let mut c = Clause::new(text);
        for word in &preset_words {
            if let Some(i) = c.words.iter().position(|w| w == word) {
                c.used[i] = true;
            }
        }
        read_clause(&mut c, &mut env, &mut understood);
        for (word, used) in c.words.iter().zip(&c.used) {
            if !used && !FILLER.contains(&word.as_str()) && !unknown.contains(word) {
                unknown.push(word.clone());
            }
        }
    }
    Described {
        environment: env.clamped(),
        understood,
        unknown,
    }
}

/// Photographed skies by the phrases that name them (`look::catalogue::SKIES`).
const LOOK_SKIES: &[(&str, &[&str])] = &[
    ("warm-studio", &["warm studio"]),
    (
        "studio",
        &["small studio", "studio sky", "softbox", "softboxes"],
    ),
    ("loft", &["loft", "big windows"]),
    ("clouds", &["cloudy sky", "clouds", "cloudy", "open sky"]),
    ("sunrise", &["sunrise", "dawn", "low sun"]),
    ("river", &["city at dusk", "river", "riverside"]),
    ("plaza", &["plaza", "city"]),
    ("night", &["night sky", "starlit", "moonless", "starry sky"]),
    ("painted", &["painted sky", "gradient sky"]),
];
/// Scanned surfaces by the phrases that name them (`look::catalogue::SURFACES`).
const LOOK_SURFACES: &[(&str, &[&str])] = &[
    // Before "concrete", which would take it.
    (
        "cast-concrete",
        &["cast concrete", "smooth concrete", "board-marked concrete"],
    ),
    ("worn-concrete", &["worn concrete", "concrete"]),
    ("dark-wood", &["dark wood"]),
    ("oak", &["oak"]),
    ("plywood", &["plywood"]),
    (
        "boards",
        &[
            "floorboards",
            "wooden floor",
            "wood floor",
            "boards",
            "parquet",
        ],
    ),
    ("limestone", &["limestone", "marble"]),
    ("terrazzo", &["terrazzo"]),
    ("ceramic", &["ceramic tiles", "ceramic", "tiles", "tiled"]),
    ("granite", &["granite"]),
    ("asphalt", &["asphalt", "tarmac"]),
    ("road", &["road surface", "road"]),
    ("grass", &["grass", "lawn"]),
    ("forest-floor", &["forest floor", "fallen leaves"]),
    ("soil", &["soil", "dirt"]),
    ("sand", &["sand", "beach"]),
    // Not "snow" alone: that is falling snow.
    ("snow", &["snowy ground", "snow floor", "on snow"]),
    ("rock", &["bare rock", "rock"]),
    ("gravel", &["gravel"]),
    ("plain", &["plain floor"]),
];

/// A photographed sky, a scanned surface or a tone curve by name ("a sunrise sky", "on oak",
/// "film tone"). Only whole phrases no preset took, so "golden hour" stays the Sunset preset and
/// "film" alone stays grain.
fn read_looks(c: &mut Clause, env: &mut Environment, said: &mut Vec<String>) {
    let label = |kind: Assets, id: &str| {
        kind.choices()
            .into_iter()
            .find(|(choice, _, _)| *choice == id)
            .map_or_else(|| id.to_owned(), |(_, label, _)| label.to_lowercase())
    };
    'sky: for (id, phrases) in LOOK_SKIES {
        for phrase in *phrases {
            if c.take_free_phrase(phrase) {
                env.world.sky = Name::new(*id);
                c.take(&["sky", "hdri", "hdr"]);
                said.push(format!("{} sky", label(Assets::Sky, *id)));
                break 'sky;
            }
        }
    }
    'surface: for (id, phrases) in LOOK_SURFACES {
        for phrase in *phrases {
            if c.take_free_phrase(phrase) {
                env.world.surface = Name::new(*id);
                c.take(&["floor", "floors", "ground"]);
                said.push(format!("{} floor", label(Assets::Surface, *id)));
                break 'surface;
            }
        }
    }
    for (phrase, tone) in [
        ("film tone", Tone::Film),
        ("filmic tone", Tone::Film),
        ("film curve", Tone::Film),
        ("agx", Tone::Film),
        ("neutral tone", Tone::Neutral),
        ("neutral curve", Tone::Neutral),
    ] {
        if c.take_free_phrase(phrase) {
            env.finish.tone = tone;
            said.push(format!(
                "{} tone curve",
                if tone == Tone::Film {
                    "film"
                } else {
                    "neutral"
                }
            ));
            break;
        }
    }
}

fn read_clause(c: &mut Clause, env: &mut Environment, said: &mut Vec<String>) {
    let light_words = [
        "light", "lights", "lit", "lighting", "lamp", "sun", "sunlight", "key", "window", "shadow",
        "shadows",
    ];
    let lit = c.has(&light_words);
    read_looks(c, env, said);

    // The device.
    let devices: &[(&[&str], DeviceKind, &str)] = &[
        (
            &["laptop", "macbook", "notebook"],
            DeviceKind::Laptop,
            "laptop",
        ),
        (
            &["monitor", "display", "imac", "desktop"],
            DeviceKind::Display,
            "display",
        ),
        (
            &["phone", "iphone", "mobile", "smartphone"],
            DeviceKind::Phone,
            "phone",
        ),
        (&["tablet", "ipad"], DeviceKind::Tablet, "tablet"),
        (
            &["card", "frameless", "sheet", "poster", "panel"],
            DeviceKind::Card,
            "floating card",
        ),
    ];
    for (words, kind, name) in devices {
        if c.take(words).is_some() {
            if env.device.kind != *kind {
                env.set_device(*kind);
            }
            said.push((*name).into());
            break;
        }
    }

    // Colours: "dark blue floor", "a teal backdrop", "gradient from purple to orange".
    let colors: Vec<(usize, Rgb)> = c
        .words
        .iter()
        .enumerate()
        .filter_map(|(i, w)| color_word(w).map(|rgb| (i, rgb)))
        .collect();
    if !colors.is_empty() {
        for (i, _) in &colors {
            c.used[*i] = true;
        }
        let shade = |c: &mut Clause, i: usize, rgb: Rgb| -> Rgb {
            match i.checked_sub(1).map(|j| (j, c.words[j].clone())) {
                Some((j, w)) if ["dark", "deep", "darker"].contains(&w.as_str()) => {
                    c.used[j] = true;
                    rgb.scaled(0.45)
                }
                Some((j, w))
                    if ["light", "pale", "pastel", "soft", "lighter"].contains(&w.as_str()) =>
                {
                    c.used[j] = true;
                    rgb.mix(Rgb::hex(0xffffff), 0.55)
                }
                Some((j, w)) if ["bright", "vivid", "neon", "saturated"].contains(&w.as_str()) => {
                    c.used[j] = true;
                    rgb
                }
                _ => rgb,
            }
        };
        let first = shade(c, colors[0].0, colors[0].1);
        let second = colors.get(1).map(|&(i, rgb)| shade(c, i, rgb));
        c.take(&["gradient", "fade", "fading"]);
        let target = target_of(c);
        let name = c.words[colors[0].0].clone();
        match target {
            Target::Backdrop => {
                match second {
                    Some(second) => {
                        env.world.top = first;
                        env.world.bottom = second;
                    }
                    None => {
                        env.world.top = first.scaled(0.72);
                        env.world.bottom = first.mix(Rgb::hex(0xffffff), 0.18);
                    }
                }
                if !env.world.floor_on || env.world.floor.luma() > 0.0 {
                    env.world.floor = env.world.bottom.mix(env.world.top, 0.35);
                }
                said.push(format!("{name} backdrop"));
            }
            Target::Floor => {
                env.world.floor = first;
                env.world.floor_on = true;
                said.push(format!("{name} floor"));
            }
            Target::Light => {
                env.light.color = first.mix(Rgb::hex(0xffffff), 0.25);
                said.push(format!("{name} light"));
            }
            Target::Rim => {
                env.light.rim_color = first;
                env.light.rim = env.light.rim.max(1.0);
                said.push(format!("{name} rim light"));
            }
            Target::Grid => {
                env.world.grid_color = first;
                env.world.grid = env.world.grid.max(0.5);
                said.push(format!("{name} grid"));
            }
            Target::Particles => {
                env.world.particle_color = first;
                env.world.particles = env.world.particles.max(0.4);
                said.push(format!("{name} particles"));
            }
            Target::Device => {
                env.device.color = first;
                said.push(format!(
                    "{name} {}",
                    match env.device.kind {
                        DeviceKind::Card => "card",
                        DeviceKind::Display => "display",
                        DeviceKind::Laptop => "laptop",
                        DeviceKind::Phone => "phone",
                        DeviceKind::Tablet => "tablet",
                    }
                ));
            }
        }
    }

    // Mood.
    if c.take(&[
        "night",
        "nighttime",
        "midnight",
        "evening",
        "moody",
        "gloomy",
        "noir",
    ])
    .is_some()
        || (c.has(&["dark", "darker"])
            && !c.has(&["floor", "desk", "table", "device", "laptop", "phone"])
            && colors.is_empty())
    {
        c.take(&["dark", "darker"]);
        env.world.top = env.world.top.scaled(0.18);
        env.world.bottom = env.world.bottom.scaled(0.25);
        env.world.floor = env.world.floor.scaled(0.3);
        env.light.ambient = (env.light.ambient * 0.4).max(0.08);
        env.light.fill *= 0.5;
        env.light.glow = env.light.glow.max(1.0);
        env.finish.vignette = env.finish.vignette.max(0.4);
        said.push("darker".into());
    }
    if c.take(&[
        "day", "daytime", "daylight", "sunny", "morning", "airy", "bright", "brighter", "lighter",
    ])
    .is_some()
        && colors.is_empty()
    {
        env.world.top = env.world.top.mix(Rgb::hex(0xdfe6f0), 0.7);
        env.world.bottom = env.world.bottom.mix(Rgb::hex(0xf6f6f4), 0.7);
        env.world.floor = env.world.floor.mix(Rgb::hex(0xe4e4e2), 0.6);
        env.light.ambient = env.light.ambient.max(0.6);
        env.light.key = env.light.key.max(1.2);
        said.push("brighter".into());
    }
    if c.take(&[
        "warm",
        "warmer",
        "cozy",
        "cosy",
        "golden",
        "candle",
        "candlelight",
        "tungsten",
    ])
    .is_some()
    {
        let k = if c.has(&["very", "much", "really"]) {
            0.85
        } else {
            0.55
        };
        env.light.color = env.light.color.mix(Rgb::hex(0xffa95c), k);
        said.push("warmer light".into());
    }
    if c.take(&[
        "cool",
        "cooler",
        "cold",
        "colder",
        "icy",
        "moonlight",
        "moonlit",
    ])
    .is_some()
    {
        let k = if c.has(&["very", "much", "really"]) {
            0.85
        } else {
            0.55
        };
        env.light.color = env.light.color.mix(Rgb::hex(0xa9c6ff), k);
        said.push("cooler light".into());
    }
    if c.take(&["dramatic", "spotlight", "contrasty", "contrast", "punchy"])
        .is_some()
    {
        env.light.key = env.light.key.max(1.6);
        env.light.fill = env.light.fill.min(0.12);
        env.light.ambient = env.light.ambient.min(0.2);
        env.light.softness = env.light.softness.min(0.35);
        env.finish.vignette = env.finish.vignette.max(0.4);
        said.push("dramatic light".into());
    }

    // Where the light comes from.
    let sides: &[(&[&str], &str)] = &[
        (&["left"], "left"),
        (&["right"], "right"),
        (
            &["behind", "back", "backlit", "backlight", "backlighting"],
            "behind",
        ),
        (&["front", "frontal"], "the front"),
        (&["above", "top", "overhead"], "above"),
    ];
    let camera_words = [
        "camera",
        "view",
        "angle",
        "shot",
        "looking",
        "seen",
        "viewed",
        "perspective",
    ];
    let placement_words = [
        "turn", "turned", "rotate", "rotated", "facing", "face", "faces", "angled", "tilt",
        "tilted", "lean", "leaning",
    ];
    if lit || c.has(&["backlit", "backlight", "backlighting"]) {
        for (words, name) in sides {
            if c.take(words).is_some() {
                c.take(&light_words);
                match *name {
                    "left" => env.light.direction = -80.0,
                    "right" => env.light.direction = 80.0,
                    "behind" => {
                        env.light.rim = env.light.rim.max(1.6);
                        env.light.direction = if env.light.direction < 0.0 {
                            -150.0
                        } else {
                            150.0
                        };
                    }
                    "the front" => env.light.direction = 0.0,
                    _ => env.light.height = 78.0,
                }
                said.push(format!("light from {name}"));
            }
        }
        if c.take(&["low"]).is_some() {
            env.light.height = 12.0;
            said.push("low light".into());
        } else if c.take(&["high"]).is_some() {
            env.light.height = 65.0;
            said.push("high light".into());
        }
        if c.has(&["shadow", "shadows"]) {
            c.take(&["shadow", "shadows"]);
            if c.take(&["soft", "softer", "diffuse", "gentle"]).is_some() {
                env.light.softness = 0.9;
                said.push("soft shadows".into());
            } else if c
                .take(&["hard", "harsh", "sharp", "crisp", "harder"])
                .is_some()
            {
                env.light.softness = 0.12;
                said.push("hard shadows".into());
            } else if c.take(&["long"]).is_some() {
                env.light.height = 12.0;
                said.push("long shadows".into());
            }
        }
        if c.take(&["dim", "dimmer", "darker", "low-key"]).is_some() {
            env.light.key *= 0.6;
            said.push("dimmer light".into());
        }
        if c.take(&["brighter", "stronger"]).is_some() {
            env.light.key = (env.light.key * 1.4).min(3.0);
            said.push("stronger light".into());
        }
        c.take(&light_words);
    }
    if c.take(&["rim", "outline", "outlined", "silhouette"])
        .is_some()
    {
        let how = c.how();
        let n = c.number();
        env.light.rim = adjust(env.light.rim, "light.rim", how, n, 1.4);
        said.push("rim light".into());
    }
    if c.has(&["glow", "glowing", "glows"]) && !c.has(&["bloom"]) {
        c.take(&["glow", "glowing", "glows"]);
        let how = c.how();
        let n = c.number();
        env.light.glow = adjust(env.light.glow, "light.glow", how, n, 1.3);
        if how != How::Off {
            env.finish.bloom = env.finish.bloom.max(0.3);
        }
        said.push("screen glow".into());
    }

    // Effects.
    let effects: &[(&[&str], &str, f32, &str)] = &[
        (
            &[
                "fog",
                "foggy",
                "haze",
                "hazy",
                "mist",
                "misty",
                "smoke",
                "smoky",
                "atmosphere",
                "atmospheric",
            ],
            "world.fog",
            0.4,
            "fog",
        ),
        (
            &[
                "particles",
                "dust",
                "dusty",
                "motes",
                "sparkles",
                "sparkle",
                "sparkly",
                "stars",
                "starry",
                "snow",
                "snowing",
                "bokeh",
                "fireflies",
                "embers",
            ],
            "world.particles",
            0.5,
            "particles",
        ),
        (
            &["grid", "wireframe", "lines"],
            "world.grid",
            0.6,
            "grid floor",
        ),
        (
            &["bloom", "dreamy", "halation"],
            "finish.bloom",
            0.45,
            "bloom",
        ),
        (
            &["vignette", "vignetting"],
            "finish.vignette",
            0.45,
            "vignette",
        ),
        (
            &[
                "grain", "grainy", "film", "filmic", "noise", "noisy", "analog", "analogue",
            ],
            "finish.grain",
            0.25,
            "film grain",
        ),
        (
            &[
                "blur",
                "blurry",
                "blurred",
                "dof",
                "shallow",
                "cinematic",
                "bokeh",
            ],
            "camera.focus",
            0.55,
            "depth of field",
        ),
    ];
    for (words, path, level, name) in effects {
        if let Some(i) = c.take(words) {
            let word = c.words[i].clone();
            let how = c.how();
            let n = c.number();
            let value = get(env, path);
            set(env, path, adjust(value, path, how, n, *level));
            match (path.to_owned(), word.as_str()) {
                ("world.particles", "stars" | "starry") => {
                    env.world.particle_size = 0.1;
                    env.world.particle_color = Rgb::hex(0xeef2ff);
                }
                ("world.particles", "snow" | "snowing") => {
                    env.world.particle_size = 0.35;
                    env.world.particle_color = Rgb::hex(0xffffff);
                }
                ("world.particles", "bokeh") => env.world.particle_size = 0.85,
                ("world.particles", "embers" | "fireflies") => {
                    env.world.particle_color = Rgb::hex(0xffa040);
                    env.world.particle_size = 0.2;
                }
                _ => {}
            }
            said.push(match how {
                How::Off => format!("no {name}"),
                How::Down(_) => format!("less {name}"),
                How::Up(_) => format!("more {name}"),
                How::Mention(_) => (*name).into(),
            });
        }
    }
    if c.take(&["sharp", "crisp", "focused"]).is_some() && !c.has(&["shadow", "shadows", "corners"])
    {
        env.camera.focus = 0.0;
        said.push("everything sharp".into());
    }
    if c.take(&["clean", "plain"]).is_some() && c.has(&["effects", "look"]) {
        c.take(&["effects"]);
        env.finish.bloom = 0.0;
        env.finish.vignette = 0.0;
        env.finish.grain = 0.0;
        said.push("no effects".into());
    }

    // The floor.
    if c.take(&[
        "glossy",
        "shiny",
        "reflective",
        "reflection",
        "reflections",
        "mirror",
        "mirrored",
        "wet",
        "polished",
        "lacquered",
    ])
    .is_some()
    {
        if c.has(&["screen", "glass"]) {
            c.take(&["screen", "glass"]);
            env.device.gloss = adjust(env.device.gloss, "device.gloss", c.how(), None, 0.6);
            said.push("glossy screen".into());
        } else {
            c.take(&["floor", "ground", "desk", "table"]);
            let how = c.how();
            let n = c.number();
            env.world.reflect = adjust(env.world.reflect, "world.reflect", how, n, 0.55);
            if how != How::Off {
                env.world.rough = env.world.rough.min(0.25);
                env.world.floor_on = true;
            }
            said.push("reflective floor".into());
        }
    }
    if c.take(&["matte", "dull", "satin"]).is_some() {
        if c.take(&["screen", "glass"]).is_some() {
            env.device.gloss = 0.05;
            said.push("matte screen".into());
        } else {
            c.take(&["floor", "ground", "desk", "table"]);
            env.world.reflect = 0.04;
            env.world.rough = 0.85;
            said.push("matte floor".into());
        }
    }
    if c.take_phrase("no floor")
        || c.take_phrase("without a floor")
        || c.take(&["void", "nothing", "nowhere"]).is_some()
    {
        env.world.floor_on = false;
        said.push("no floor".into());
    } else if c
        .take(&[
            "float",
            "floating",
            "hover",
            "hovering",
            "levitate",
            "levitating",
        ])
        .is_some()
    {
        env.place.lift = env.place.lift.max(0.45);
        said.push("floating".into());
    }

    // Placement.
    if c.take(&["isometric", "iso"]).is_some() {
        env.place.turn = -35.0;
        env.place.tilt = 0.0;
        env.camera.height = 30.0;
        env.camera.fov = 15.0;
        said.push("isometric".into());
    }
    if c.take(&["flat", "straight", "frontal", "flush"]).is_some()
        || c.take_phrase("head on")
        || c.take_phrase("face on")
        || c.take_phrase("straight on")
        || c.take_phrase("front view")
    {
        env.place.tilt = 0.0;
        env.place.turn = 0.0;
        env.place.roll = 0.0;
        env.camera.orbit = 0.0;
        env.camera.height = 2.0;
        said.push("straight on".into());
    }
    if c.take_phrase("three quarter")
        || c.take_phrase("three quarters")
        || c.take(&["3/4", "¾"]).is_some()
    {
        env.place.turn = if env.place.turn > 0.0 { 32.0 } else { -32.0 };
        said.push("three-quarter view".into());
    }
    let placing = c.has(&placement_words);
    if placing && !lit {
        c.take(&placement_words);
        let n = c.number();
        if c.take(&["left"]).is_some() {
            env.place.turn = -n.map_or(30.0, |(v, _)| v.abs());
            said.push("turned left".into());
        } else if c.take(&["right"]).is_some() {
            env.place.turn = n.map_or(30.0, |(v, _)| v.abs());
            said.push("turned right".into());
        } else if c
            .take(&["forward", "forwards", "toward", "towards"])
            .is_some()
        {
            env.place.tilt = -n.map_or(12.0, |(v, _)| v.abs());
            said.push("leaning forward".into());
        } else if c.take(&["back", "backward", "backwards", "away"]).is_some()
            || c.has_phrase("tilt")
        {
            env.place.tilt = n.map_or(env.place.tilt + 12.0, |(v, _)| v.abs());
            said.push("leaning back".into());
        } else if let Some((v, _)) = n {
            env.place.turn = v;
            said.push(format!("turned {v}°"));
        }
    }
    if c.take(&[
        "dutch", "crooked", "askew", "diagonal", "skewed", "roll", "rolled",
    ])
    .is_some()
    {
        let n = c.number();
        env.place.roll = n.map_or(12.0, |(v, _)| v);
        said.push("rolled".into());
    }
    if c.take(&[
        "bigger", "larger", "closer", "fill", "fills", "big", "large",
    ])
    .is_some()
    {
        let k = if c.has(&["bit", "slightly", "little"]) {
            0.06
        } else {
            0.12
        };
        env.place.size = (env.place.size + k).min(1.0);
        said.push("bigger".into());
    }
    if c.take(&["smaller", "further", "farther", "distant", "small", "tiny"])
        .is_some()
        || c.take_phrase("zoom out")
    {
        let k = if c.has(&["bit", "slightly", "little"]) {
            0.06
        } else {
            0.12
        };
        env.place.size = (env.place.size - k).max(0.3);
        said.push("smaller".into());
    }
    if c.take(&["rounded", "round"]).is_some() {
        c.take(&["corners", "corner", "edges"]);
        env.device.corners = (env.device.corners + 0.05).min(0.25);
        said.push("rounder corners".into());
    } else if c.take(&["square", "squared"]).is_some() {
        c.take(&["corners", "corner", "edges"]);
        env.device.corners = 0.0;
        said.push("square corners".into());
    }
    if c.has(&["bezel", "bezels", "border"]) {
        c.take(&["bezel", "bezels", "border"]);
        let how = c.how();
        c.take(&["thin", "thinner", "thick", "thicker", "slim"]);
        let n = c.number();
        env.device.bezel = adjust(env.device.bezel, "device.bezel", how, n, 0.04);
        said.push("bezel".into());
    }

    // The camera.
    if c.take(&[
        "orbit",
        "orbiting",
        "orbits",
        "circle",
        "circling",
        "revolve",
        "revolving",
        "spin",
        "spinning",
        "around",
    ])
    .is_some()
    {
        env.camera.motion = Motion::Orbit;
        said.push("orbiting camera".into());
    } else if c.take_phrase("push in")
        || c.take_phrase("dolly in")
        || c.take_phrase("move in")
        || c.take_phrase("zoom in slowly")
        || c.take(&["approach", "approaching", "dolly"]).is_some()
    {
        env.camera.motion = Motion::PushIn;
        said.push("pushing in".into());
    } else if c
        .take(&["rise", "rising", "crane", "ascend", "ascending", "lift"])
        .is_some()
    {
        env.camera.motion = Motion::Rise;
        said.push("rising camera".into());
    } else if c
        .take(&[
            "drift",
            "drifting",
            "handheld",
            "floaty",
            "breathing",
            "sway",
            "swaying",
        ])
        .is_some()
    {
        env.camera.motion = Motion::Drift;
        said.push("drifting camera".into());
    } else if c
        .take(&[
            "still",
            "static",
            "locked",
            "tripod",
            "steady",
            "stationary",
        ])
        .is_some()
        || c.take_phrase("no motion")
        || c.take_phrase("no movement")
    {
        env.camera.motion = Motion::Still;
        said.push("still camera".into());
    }
    if c.take(&["slow", "slowly", "gentle", "gently", "subtle"])
        .is_some()
    {
        env.camera.amount = 0.22;
        said.push("gently".into());
    } else if c
        .take(&["fast", "quick", "quickly", "energetic", "dynamic"])
        .is_some()
    {
        env.camera.amount = 0.85;
        said.push("strongly".into());
    }
    if c.take(&["wide", "fisheye", "wider"]).is_some() {
        c.take(&["angle", "lens"]);
        env.camera.fov = 62.0;
        said.push("wide angle".into());
    } else if c
        .take(&["telephoto", "tele", "compressed", "narrow"])
        .is_some()
        || c.take_phrase("long lens")
    {
        c.take(&["lens"]);
        env.camera.fov = 16.0;
        said.push("telephoto".into());
    }
    if let Some(i) = c.words.iter().position(|w| w.ends_with("mm"))
        && let Ok(mm) = c.words[i].trim_end_matches("mm").parse::<f32>()
        && mm > 5.0
    {
        c.used[i] = true;
        c.take(&["lens"]);
        env.camera.fov = (2.0 * (12.0 / mm).atan().to_degrees()).clamp(12.0, 90.0);
        said.push(format!("{mm} mm lens"));
    }
    if !lit {
        if c.take_phrase("top down") || c.take_phrase("birds eye") || c.take_phrase("bird's eye") {
            env.camera.height = 65.0;
            said.push("from above".into());
        } else if c.take(&["above", "overhead", "high", "top"]).is_some() {
            c.take(&camera_words);
            env.camera.height = 38.0;
            said.push("from above".into());
        } else if c.take(&["below", "low", "beneath", "underneath"]).is_some() {
            c.take(&camera_words);
            env.camera.height = -8.0;
            said.push("from below".into());
        } else if c.take_phrase("eye level") {
            env.camera.height = 4.0;
            said.push("eye level".into());
        } else if c.has(&camera_words) && !placing {
            c.take(&camera_words);
            if c.take(&["left"]).is_some() {
                env.camera.orbit = -32.0;
                said.push("camera to the left".into());
            } else if c.take(&["right"]).is_some() {
                env.camera.orbit = 32.0;
                said.push("camera to the right".into());
            }
        }
    }
    if c.take_phrase("fly in") || c.take_phrase("flies in") {
        env.camera.zooms = 1.0;
        said.push("camera flies in for zooms".into());
    }
    if c.take(&["brighter", "exposure", "brighten"]).is_some() {
        env.finish.exposure = (env.finish.exposure + 0.4).min(2.0);
        said.push("brighter".into());
    }
    if c.take(&["darker", "darken", "underexposed"]).is_some() {
        env.finish.exposure = (env.finish.exposure - 0.4).max(-2.0);
        said.push("darker".into());
    }
    // A clause that named only "light"/"lamp" etc. without anything else is understood.
    c.take(&["floor", "ground"]);
}

fn get(env: &Environment, path: &str) -> f32 {
    serde_json::to_value(env)
        .ok()
        .and_then(|v| path.split('.').try_fold(v, |v, k| v.get(k).cloned()))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as f32
}

fn set(env: &mut Environment, path: &str, value: f32) {
    let mut changes = serde_json::json!({});
    let mut slot = &mut changes;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, key) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            slot[*key] = serde_json::json!(value);
        } else {
            slot[*key] = serde_json::json!({});
            slot = &mut slot[*key];
        }
    }
    env.merge(&changes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::environment::built_in;

    fn read(text: &str) -> Described {
        describe(text, &Environment::default(), &built_in())
    }

    #[test]
    fn a_whole_scene_in_one_sentence() {
        let d = read(
            "A laptop on a dark walnut desk, warm light from the left, a bit of fog and slowly orbit",
        );
        let e = &d.environment;
        assert!(e.on);
        assert_eq!(e.device.kind, DeviceKind::Laptop);
        assert_eq!(
            e.world.floor.to_hex(),
            Rgb::hex(0x4a3426).scaled(0.45).to_hex()
        );
        assert_eq!(e.light.direction, -80.0);
        assert!(
            e.light.color.0[2] < Environment::default().light.color.0[2],
            "warmer"
        );
        assert!(
            e.world.fog > Environment::default().world.fog && e.world.fog <= 0.4,
            "{}",
            e.world.fog
        );
        assert_eq!(e.camera.motion, Motion::Orbit);
        assert_eq!(e.camera.amount, 0.22);
        assert!(d.unknown.is_empty(), "{:?}", d.unknown);
    }

    #[test]
    fn presets_by_name_then_changes_on_top() {
        let d = read("neon but no grid and more bloom");
        assert_eq!(d.understood[0], "Neon preset");
        assert_eq!(d.environment.world.grid, 0.0);
        let neon = built_in().into_iter().find(|p| p.name == "Neon").unwrap();
        assert!(d.environment.finish.bloom > neon.environment.finish.bloom);
        use crate::studio::environment::preset_name;
        assert_eq!(
            preset_name(&d.environment, &built_in()),
            None,
            "changed from the preset"
        );
        assert_eq!(
            preset_name(&read("deep space").environment, &built_in()).as_deref(),
            Some("Deep space")
        );
    }

    #[test]
    fn numbers_degrees_and_percents() {
        let d = read("turn it 40 degrees left, fog 50%, 35mm lens");
        assert_eq!(d.environment.place.turn, -40.0);
        assert_eq!(d.environment.world.fog, 0.5);
        assert!(
            (d.environment.camera.fov - 37.85).abs() < 0.1,
            "{}",
            d.environment.camera.fov
        );
    }

    #[test]
    fn colours_go_where_they_are_aimed() {
        let d = read("purple to orange gradient background, teal rim light, white phone");
        let e = &d.environment;
        assert_eq!(e.world.top, Rgb::hex(0x7a3fd1));
        assert_eq!(e.world.bottom, Rgb::hex(0xf2803a));
        assert_eq!(e.light.rim_color, Rgb::hex(0x1f9e9a));
        assert_eq!(e.device.kind, DeviceKind::Phone);
        assert_eq!(e.device.color, Rgb::hex(0xf4f4f2));
    }

    #[test]
    fn what_it_cannot_place_comes_back() {
        let d = read("make it feel like a cozy coffee shop");
        assert!(d.unknown.contains(&"coffee".to_owned()), "{:?}", d.unknown);
        assert!(d.unknown.contains(&"shop".to_owned()));
        assert!(
            !d.unknown.contains(&"cozy".to_owned()),
            "cozy is warm light"
        );
    }

    #[test]
    fn turning_it_off() {
        let mut on = Environment::default();
        on.on = true;
        let d = describe("back to the flat wallpaper", &on, &built_in());
        assert!(!d.environment.on);
    }

    #[test]
    fn photographed_skies_and_scanned_floors_by_name() {
        let said = read("a phone, a sunrise sky, on an oak floor, film tone");
        let world = said.environment.world;
        assert_eq!(world.sky.as_str(), "sunrise");
        assert_eq!(world.surface.as_str(), "oak");
        assert_eq!(said.environment.finish.tone, Tone::Film);
        assert!(said.unknown.is_empty(), "{:?}", said.unknown);
        // A preset's words stay the preset's: "golden hour" is Sunset, not a sky.
        assert_eq!(
            read("warm studio sky").environment.world.sky.as_str(),
            "warm-studio"
        );
        let sunset = read("golden hour");
        assert!(sunset.understood.iter().any(|u| u == "Sunset preset"));
        assert_eq!(
            read("terrazzo and night sky")
                .environment
                .world
                .sky
                .as_str(),
            "night"
        );
    }

    #[test]
    fn no_and_less_take_away() {
        let mut start = Environment::default();
        start.world.fog = 0.6;
        start.finish.grain = 0.5;
        let d = describe("no fog, less grain", &start, &built_in());
        assert_eq!(d.environment.world.fog, 0.0);
        assert!(
            (d.environment.finish.grain - 0.35).abs() < 1e-4,
            "{}",
            d.environment.finish.grain
        );
    }
}
