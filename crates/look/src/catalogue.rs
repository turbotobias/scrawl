//! What a world can be made of: every sky and surface, where it comes from, under what licence,
//! and its exact bytes, pinned by SHA-256, so a download is the file chosen here or nothing.
//!
//! Chosen 2026-12-06 from Poly Haven's most used (CC0; its API terms ask that the software be
//! named in each request and that Poly Haven be named where people pick an asset), and the
//! ground PaceMap draws near the eye from ambientCG (CC0, offered only as zips: each map is
//! pinned as the file inside its zip). Ids are ours and stable: a document keeps `"studio"`
//! whatever the source renames. Adding an entry here makes it a choice in every app that reads
//! this list.

/// Where an asset comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    PolyHaven,
    AmbientCg,
}

impl Source {
    /// The name shown beside the asset wherever it can be picked.
    pub fn name(self) -> &'static str {
        match self {
            Source::PolyHaven => "Poly Haven",
            Source::AmbientCg => "ambientCG",
        }
    }

    pub fn licence(self) -> &'static str {
        "CC0 1.0"
    }

    /// The asset's own page at its source.
    pub fn page(self, source_id: &str) -> String {
        match self {
            Source::PolyHaven => format!("https://polyhaven.com/a/{source_id}"),
            Source::AmbientCg => format!("https://ambientcg.com/view?id={source_id}"),
        }
    }
}

/// One file of an asset: its name in the asset's folder, where to fetch it, and what it must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// The file's path inside the zip at `url`, when its source offers it only zipped
    /// (ambientCG). `bytes` and `sha256` are then the file's own, not the zip's, so the same
    /// file zipped again (new dates in the zip) still matches.
    pub member: Option<&'static str>,
}

/// A sky: an equirectangular HDR photograph of a whole place, which lights the world as well as
/// filling its background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub id: &'static str,
    pub label: &'static str,
    /// What it looks like, for a prompt or a tooltip.
    pub mood: &'static str,
    pub source: Source,
    pub source_id: &'static str,
    pub file: File,
    /// How far its own ground reaches from where it was taken, metres: the photograph's ground is
    /// projected onto the floor out to here and is a far dome beyond. 0: no ground (a pure sky),
    /// the world's own floor runs to the horizon.
    pub reach: f32,
    /// How high the camera stood when it was taken, metres.
    pub height: f32,
}

/// How a surface's picture repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    /// A grain with no grid (concrete, asphalt, veneer): repeats can be broken up by sampling
    /// shifted copies.
    Free,
    /// Boards or tiles: their joints must line up, so it repeats as it is.
    Grid,
}

/// A surface's ambient occlusion, roughness and metalness, which a renderer reads packed in one
/// picture's R, G and B (its "ARM").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    /// Packed so by the source (Poly Haven).
    Packed(File),
    /// The source's own maps (ambientCG packs none): `look::fetch` packs them into
    /// [`PACKED_ARM`] once they are here, white where there is no occlusion map, no metal.
    Apart {
        occlusion: Option<File>,
        roughness: File,
    },
}

/// The name of the ARM `look::fetch` packs from maps given apart, in the asset's folder.
pub const PACKED_ARM: &str = "arm.png";

/// A surface's maps: colour (sRGB), normal (OpenGL convention, green up), its ARM, and its
/// height where the source has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Maps {
    pub base: File,
    pub normal: File,
    pub arm: Arm,
    /// White high: where two surfaces meet, the higher shows through (PaceMap's grass through
    /// soil).
    pub height: Option<File>,
}

impl Maps {
    /// Every file the source gives, as fetched.
    pub fn files(&self) -> Vec<File> {
        let mut files = vec![self.base, self.normal];
        match self.arm {
            Arm::Packed(f) => files.push(f),
            Arm::Apart {
                occlusion,
                roughness,
            } => files.extend(occlusion.into_iter().chain([roughness])),
        }
        files.extend(self.height);
        files
    }
}

/// A surface: a scanned material, tileable, at its real size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub id: &'static str,
    pub label: &'static str,
    pub source: Source,
    pub source_id: &'static str,
    pub maps: Maps,
    /// The edge of one repeat across the picture, metres.
    pub metres: f32,
    /// Its height over its width: 1 for a square repeat.
    pub aspect: f32,
    pub repeat: Repeat,
    /// The painted surface to draw until the maps are here (or when they cannot be had):
    /// "plain", "concrete", "wood" or "tile".
    pub painted: &'static str,
}

pub fn sky(id: &str) -> Option<&'static Sky> {
    SKIES.iter().find(|s| s.id == id)
}

pub fn surface(id: &str) -> Option<&'static Surface> {
    SURFACES.iter().find(|s| s.id == id)
}

pub const SKIES: &[Sky] = &[
    Sky {
        id: "studio",
        label: "Small studio",
        mood: "soft boxes over a grey floor, even and clean",
        source: Source::PolyHaven,
        source_id: "studio_small_09",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/studio_small_09_2k.exr",
            bytes: 4931381,
            sha256: "a185f739a608da113dbe22d82c0cba7edefa03d27882c2c6beac370c0bd374b7",
            member: None,
        },
        reach: 4.0,
        height: 1.6,
    },
    Sky {
        id: "warm-studio",
        label: "Warm studio",
        mood: "a brown-walled studio, warm and close",
        source: Source::PolyHaven,
        source_id: "brown_photostudio_02",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/brown_photostudio_02_2k.exr",
            bytes: 5161529,
            sha256: "5c57ce3eade978cdb85789f4b7375a816d306df943f907261deec4ccda64567a",
            member: None,
        },
        reach: 6.0,
        height: 1.6,
    },
    Sky {
        id: "loft",
        label: "Loft studio",
        mood: "a tall white loft, daylight through high windows",
        source: Source::PolyHaven,
        source_id: "photo_studio_loft_hall",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/photo_studio_loft_hall_2k.exr",
            bytes: 5719241,
            sha256: "e93d503b18f35292e3257e9d657c98f4449e024fa98e44b74668478c46e8f4ce",
            member: None,
        },
        reach: 10.0,
        height: 1.7,
    },
    Sky {
        id: "clouds",
        label: "Clouds",
        mood: "an open sky with the sun among clouds; the floor runs to the horizon",
        source: Source::PolyHaven,
        source_id: "kloofendal_48d_partly_cloudy_puresky",
        file: File {
            name: "sky.hdr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/2k/kloofendal_48d_partly_cloudy_puresky_2k.hdr",
            bytes: 5451493,
            sha256: "5244534e9cf5b606f2ff513aa00ddb161b0a4826ffd88a0d3bd03ac29247d198",
            member: None,
        },
        reach: 0.0,
        height: 1.7,
    },
    Sky {
        id: "sunrise",
        label: "Sunrise",
        mood: "a low sun over open grassland",
        source: Source::PolyHaven,
        source_id: "spruit_sunrise",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/spruit_sunrise_2k.exr",
            bytes: 5362584,
            sha256: "6db7045b78c3872843aa42563b851d4792f828082f2e5d9df6b3b510806103b7",
            member: None,
        },
        reach: 40.0,
        height: 1.7,
    },
    Sky {
        id: "plaza",
        label: "City plaza",
        mood: "glass towers round a paved plaza, overcast",
        source: Source::PolyHaven,
        source_id: "canary_wharf",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/canary_wharf_2k.exr",
            bytes: 6027295,
            sha256: "0ae5a78f85c42d5d2be7e596e4ba6507a2a452df7682f5fab7fcc7b831b55ad2",
            member: None,
        },
        reach: 30.0,
        height: 1.7,
    },
    Sky {
        id: "river",
        label: "River at night",
        mood: "a riverside skyline lit at night",
        source: Source::PolyHaven,
        source_id: "shanghai_bund",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/shanghai_bund_2k.exr",
            bytes: 5584747,
            sha256: "288a4f92a7a9eb1a9c1f26d5de017c407aa91d0592b56d6814273c15cea224ee",
            member: None,
        },
        reach: 30.0,
        height: 1.7,
    },
    Sky {
        id: "night",
        label: "Night",
        mood: "a moonless night over a golf course",
        source: Source::PolyHaven,
        source_id: "moonless_golf",
        file: File {
            name: "sky.exr",
            url: "https://dl.polyhaven.org/file/ph-assets/HDRIs/exr/2k/moonless_golf_2k.exr",
            bytes: 6109685,
            sha256: "4cf42c793ec3b0c7cc833f33e83d9f7638231f56da35fc2f3a8771bd0b948355",
            member: None,
        },
        reach: 60.0,
        height: 1.7,
    },
];

pub const SURFACES: &[Surface] = &[
    Surface {
        id: "worn-concrete",
        label: "Worn concrete",
        source: Source::PolyHaven,
        source_id: "concrete_floor_02",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/concrete_floor_02/concrete_floor_02_diff_2k.jpg",
                bytes: 3310792,
                sha256: "b08a20dcb306d08ee7f4a05ec216b19b7fd37e95745998ec5f81ecedaac1f0e9",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/concrete_floor_02/concrete_floor_02_nor_gl_2k.jpg",
                bytes: 935810,
                sha256: "ce12d18f283f884f4be6f6c110f81582376049caada1e226958659d3d5fbaae1",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/concrete_floor_02/concrete_floor_02_arm_2k.jpg",
                bytes: 702807,
                sha256: "bea1da529cfaf1dba9d127b8ae89793530d261f199409cdebb23abf750306c74",
                member: None,
            }),
            height: None,
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "concrete",
    },
    Surface {
        id: "boards",
        label: "Floorboards",
        source: Source::PolyHaven,
        source_id: "wood_floor",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/wood_floor/wood_floor_diff_2k.jpg",
                bytes: 2983667,
                sha256: "7c3ff1164c8dd0758ef2c048e9a266d28174120de01052ec40e6ca486177345c",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/wood_floor/wood_floor_nor_gl_2k.jpg",
                bytes: 1863576,
                sha256: "eff2e4db46bab930dc05997faf5085157eec4fd652cdfc6cd01fa11edd56ef10",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/wood_floor/wood_floor_arm_2k.jpg",
                bytes: 1928292,
                sha256: "dc024a5c535c2c513d91d9d0e541f9c4d249b9a4110f3819d60c29631bc98145",
                member: None,
            }),
            height: None,
        },
        metres: 1.7,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "wood",
    },
    Surface {
        id: "dark-wood",
        label: "Dark wood",
        source: Source::PolyHaven,
        source_id: "dark_wood",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/dark_wood/dark_wood_diff_2k.jpg",
                bytes: 2894186,
                sha256: "ff811f97ab46f1148f2753451fd9d64abf0ab9101e85922ed9f45fc3595a3cf2",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/dark_wood/dark_wood_nor_gl_2k.jpg",
                bytes: 1603278,
                sha256: "624c7262c726cbc7da8ad02941dc6c95dec104fdc20e2804560ea112814b1d5d",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/dark_wood/dark_wood_arm_2k.jpg",
                bytes: 2604559,
                sha256: "92583d92c722eb58db4c5e32e35041898f7fee1ce9eca2ae63250ffb7a286fdb",
                member: None,
            }),
            height: None,
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "wood",
    },
    Surface {
        id: "oak",
        label: "Oak veneer",
        source: Source::PolyHaven,
        source_id: "oak_veneer_01",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/oak_veneer_01/oak_veneer_01_diff_2k.jpg",
                bytes: 2831117,
                sha256: "0718c2e1a209afe6138ccb41d70e1a18cd825d1e73db33ad7cf80806fa9ce5a4",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/oak_veneer_01/oak_veneer_01_nor_gl_2k.jpg",
                bytes: 2429019,
                sha256: "e74a9d3ddcd86473a21815a28464f4dac4ceb8f86e7f170226dede8ed70d8eb9",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/oak_veneer_01/oak_veneer_01_arm_2k.jpg",
                bytes: 4469311,
                sha256: "c1a3453f517fe566ca01f431c72b0ab29120ffce33922f88f3b1100a720b17ce",
                member: None,
            }),
            height: None,
        },
        metres: 1.83,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "wood",
    },
    Surface {
        id: "plywood",
        label: "Plywood",
        source: Source::PolyHaven,
        source_id: "plywood",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/plywood/plywood_diff_2k.jpg",
                bytes: 4009658,
                sha256: "050a15a796413b91c9cd5ca026dd3c4df83746bb1103ae14ae91503577dead8c",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/plywood/plywood_nor_gl_2k.jpg",
                bytes: 2836023,
                sha256: "2391dbe49aaecd6584d12731d4470bf91ba33b5c7f05c78ec5900fcae28f0310",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/plywood/plywood_arm_2k.jpg",
                bytes: 4039721,
                sha256: "d3f2901628fd8532ad9580b87ed5218072826786ecc118610f79c0e1a42341da",
                member: None,
            }),
            height: None,
        },
        metres: 0.5,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "wood",
    },
    Surface {
        id: "limestone",
        label: "Limestone tiles",
        source: Source::PolyHaven,
        source_id: "marble_01",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/marble_01/marble_01_diff_2k.jpg",
                bytes: 1269188,
                sha256: "d403786171716f86718bdd67eba923d4fb6125c0636bacef0e6a21dd5d623a48",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/marble_01/marble_01_nor_gl_2k.jpg",
                bytes: 409581,
                sha256: "d5e17ccb2913adbf28fcb781fddf0aa711259ddea6c1c918442f9a3589aa4660",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/marble_01/marble_01_arm_2k.jpg",
                bytes: 214100,
                sha256: "28a022c868faf8d893a23082c54494fdc3381db302b05bcbf7f310d353d7464a",
                member: None,
            }),
            height: None,
        },
        metres: 1.5,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "tile",
    },
    Surface {
        id: "terrazzo",
        label: "Terrazzo",
        source: Source::PolyHaven,
        source_id: "terrazzo_tiles",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/terrazzo_tiles/terrazzo_tiles_diff_2k.jpg",
                bytes: 4554044,
                sha256: "26cc390c19e468de03fc9699198398590a7adc1ddd4972e6d6fb65d76403bb66",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/terrazzo_tiles/terrazzo_tiles_nor_gl_2k.jpg",
                bytes: 509402,
                sha256: "48f79a943f626c90cfeac4528b765d9f7df862883890a9d05ddf00a2209e0fa4",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/terrazzo_tiles/terrazzo_tiles_arm_2k.jpg",
                bytes: 2023471,
                sha256: "4480ba6a92d33d475b730126bb9608cfaa93d9b4b668b57181102cf23c380f1e",
                member: None,
            }),
            height: None,
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "tile",
    },
    Surface {
        id: "ceramic",
        label: "Ceramic tiles",
        source: Source::PolyHaven,
        source_id: "interior_tiles",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/interior_tiles/interior_tiles_diff_2k.jpg",
                bytes: 2879908,
                sha256: "57d3ce95255500e7b0fa677b99b258427a1b1676bd452e90f710eb4ac41f531f",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/interior_tiles/interior_tiles_nor_gl_2k.jpg",
                bytes: 1924372,
                sha256: "67dc47321ca45fc71123eb3c285f7859ca47147d2a93655ee53d44f6a284bffe",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/interior_tiles/interior_tiles_arm_2k.jpg",
                bytes: 2472830,
                sha256: "a0c9e96712f5184f569537b3efaf7179d15d4a6398c1fa69ededefc8227e30e1",
                member: None,
            }),
            height: None,
        },
        metres: 1.9,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "tile",
    },
    Surface {
        id: "granite",
        label: "Granite tiles",
        source: Source::PolyHaven,
        source_id: "granite_tile_03",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/granite_tile_03/granite_tile_03_diff_2k.jpg",
                bytes: 4086873,
                sha256: "afb8a91d3f8d9a091698285025b50dfa46e4dd27c4f55645ed458dbf68ac302c",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/granite_tile_03/granite_tile_03_nor_gl_2k.jpg",
                bytes: 3183841,
                sha256: "dcc19d681cbf97a1cd4c16eeef0e6a82198d89183860abadb94049ade1216c94",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/granite_tile_03/granite_tile_03_arm_2k.jpg",
                bytes: 2024120,
                sha256: "ccea1c0304ec2fae9510c4d07f9a5b1d9521e31ec217a152533ef9de4e6c6e38",
                member: None,
            }),
            height: None,
        },
        metres: 1.802,
        aspect: 1.0,
        repeat: Repeat::Grid,
        painted: "tile",
    },
    Surface {
        id: "asphalt",
        label: "Asphalt",
        source: Source::PolyHaven,
        source_id: "asphalt_02",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/asphalt_02/asphalt_02_diff_2k.jpg",
                bytes: 3075676,
                sha256: "28f5ba8690553f192c0e5e1a5ff40f34765b4b93f4cc7059b1a3e9c795b6c28c",
                member: None,
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/asphalt_02/asphalt_02_nor_gl_2k.jpg",
                bytes: 4943950,
                sha256: "ffe49db71a0fd34c1e259625df66a302a237597d6ef655307987ec4e45bc6f21",
                member: None,
            },
            arm: Arm::Packed(File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/asphalt_02/asphalt_02_arm_2k.jpg",
                bytes: 1299186,
                sha256: "ed70e88640e4ed51cf1c3e57cb20db26983599b20b867c2526439e3a2c849fea",
                member: None,
            }),
            height: None,
        },
        metres: 3.0,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "concrete",
    },
    // The ground PaceMap draws near the eye (its `pace-map-bake materials`), from ambientCG at
    // 1K: what a map's ground needs, under any sky. Sizes are ambientCG's where it gives them.
    // Its size isn't given: drawn at 2 m, as PaceMap draws it.
    Surface {
        id: "road",
        label: "Road",
        source: Source::AmbientCg,
        source_id: "Asphalt031",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Asphalt031_1K-JPG.zip",
                bytes: 855584,
                sha256: "d8301ee35f486ba073bdd5fda3ea9ed7e40f768aa1def75c420bcc5c055e3534",
                member: Some("Asphalt031_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Asphalt031_1K-JPG.zip",
                bytes: 2010745,
                sha256: "8afb3f4090793dc9055b861220f5ada95fce232c02e3b3095e2bb10e8fc69775",
                member: Some("Asphalt031_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Asphalt031_1K-JPG.zip",
                    bytes: 760025,
                    sha256: "bf8ac1621f095bc99e6456edc7f846ba4ee82f81292d2c74bdd19e3af29cd40b",
                    member: Some("Asphalt031_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Asphalt031_1K-JPG.zip",
                    bytes: 838751,
                    sha256: "b6211415277cad253d6d41330ac1b4b8b3edf631ac56561f7193670935e3d200",
                    member: Some("Asphalt031_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Asphalt031_1K-JPG.zip",
                bytes: 695243,
                sha256: "f4db2fb0be7b52dd9847977108d7d32e5e9c85d3eb1c31a147690f7e9b98c069",
                member: Some("Asphalt031_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "concrete",
    },
    // Board-marked, 1.1 by 0.55 m.
    Surface {
        id: "cast-concrete",
        label: "Cast concrete",
        source: Source::AmbientCg,
        source_id: "Concrete034",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Concrete034_1K-JPG.zip",
                bytes: 269501,
                sha256: "8ceb9186d990b31fce785e06fdc6974c160f1d27c43f6160266f164deba713aa",
                member: Some("Concrete034_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Concrete034_1K-JPG.zip",
                bytes: 821681,
                sha256: "e509eb9dfa978e780fbebfd2acacc2ce158b5b7ced722ddc0759039dd51e18ca",
                member: Some("Concrete034_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: None,
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Concrete034_1K-JPG.zip",
                    bytes: 217708,
                    sha256: "a4a9e39857a19afd23a778e5abf44fcdf6bd7f93918f1cf6878b41933e553511",
                    member: Some("Concrete034_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Concrete034_1K-JPG.zip",
                bytes: 189234,
                sha256: "136226ea667221e6a62ce23853148ecda4309222c1dea253fa6245709ded9a8a",
                member: Some("Concrete034_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 1.1,
        aspect: 0.5,
        repeat: Repeat::Free,
        painted: "concrete",
    },
    Surface {
        id: "grass",
        label: "Grass",
        source: Source::AmbientCg,
        source_id: "Grass004",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Grass004_1K-JPG.zip",
                bytes: 1985561,
                sha256: "9e1c60da44b34a9738b1256ba827541f097dc583521b1d281e61b5f4b4217bc5",
                member: Some("Grass004_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Grass004_1K-JPG.zip",
                bytes: 2339612,
                sha256: "8014a81d896a5c589b60612a769bc39eb1213e48d96f6146f485ea36e9e9610f",
                member: Some("Grass004_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Grass004_1K-JPG.zip",
                    bytes: 904824,
                    sha256: "04dde15209751196f5d0fc84507e6e2fbd7876a766ba3ab158e061dd9b756b95",
                    member: Some("Grass004_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Grass004_1K-JPG.zip",
                    bytes: 851664,
                    sha256: "706580983860f942e141acdd68c4128dd683be50fcc5d85b7c67a9a3a8c7bac0",
                    member: Some("Grass004_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Grass004_1K-JPG.zip",
                bytes: 918011,
                sha256: "8268bbb7075ea22714913ab3f38a9ff35a2c759cb7d4961a2e87d0ef29b1b849",
                member: Some("Grass004_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 1.4,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "plain",
    },
    // Fallen leaves and needles.
    Surface {
        id: "forest-floor",
        label: "Forest floor",
        source: Source::AmbientCg,
        source_id: "ScatteredLeaves009",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=ScatteredLeaves009_1K-JPG.zip",
                bytes: 1827962,
                sha256: "065e776d22c4f27320be525128760f7abb30c208063c91ec7d3eda7888f8b8e8",
                member: Some("ScatteredLeaves009_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=ScatteredLeaves009_1K-JPG.zip",
                bytes: 2314815,
                sha256: "7f12f8ada52f91102086eac4a97de4da79e7ff3a660722437da816693f689bb8",
                member: Some("ScatteredLeaves009_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=ScatteredLeaves009_1K-JPG.zip",
                    bytes: 969655,
                    sha256: "5e05a0b2b5f72cfa3885bd465f5063ba8c79d979d618db842a4d8dc545dfd716",
                    member: Some("ScatteredLeaves009_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=ScatteredLeaves009_1K-JPG.zip",
                    bytes: 837531,
                    sha256: "c671c39afe19b62ebab03437581e5570df1d24dc45fcb1b368efef92d9acfc5c",
                    member: Some("ScatteredLeaves009_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=ScatteredLeaves009_1K-JPG.zip",
                bytes: 796368,
                sha256: "86e164f62e7723f411781036d95fd449ada09f8cc933f27e41891d6a023c052a",
                member: Some("ScatteredLeaves009_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 1.7,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "plain",
    },
    Surface {
        id: "soil",
        label: "Soil",
        source: Source::AmbientCg,
        source_id: "Ground048",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Ground048_1K-JPG.zip",
                bytes: 2057859,
                sha256: "5ed6949bbe77332e12f9fdcfcadcd1d851ae2240ea0a46196e9a171fac201e8b",
                member: Some("Ground048_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Ground048_1K-JPG.zip",
                bytes: 2401117,
                sha256: "25913cd978fa3ca5e7984fc1a5f16a62b16049d4c0014678c9a800b409bbc72f",
                member: Some("Ground048_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Ground048_1K-JPG.zip",
                    bytes: 855981,
                    sha256: "b0d54c243c66eb6cf23cf6ee741e6afbc3ecf9cf5b55752433cef0d549a61833",
                    member: Some("Ground048_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Ground048_1K-JPG.zip",
                    bytes: 674211,
                    sha256: "d01edc56c96ccfba1ae307d02d294fe13e470d9e913b9f421fddb4f308a05398",
                    member: Some("Ground048_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Ground048_1K-JPG.zip",
                bytes: 642808,
                sha256: "74f7f22fa10fdea8ba324a9814d87ed79b8b4a5078a73f49b3d951ae1b715554",
                member: Some("Ground048_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 1.4,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "plain",
    },
    // Its size isn't given: drawn at 2 m, as PaceMap draws it.
    Surface {
        id: "sand",
        label: "Sand",
        source: Source::AmbientCg,
        source_id: "Ground080",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Ground080_1K-JPG.zip",
                bytes: 1054251,
                sha256: "99c3ed6b80e59253f5755460f527d2a37f1c3d8088be624ad10469f41998f5be",
                member: Some("Ground080_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Ground080_1K-JPG.zip",
                bytes: 1513641,
                sha256: "b4c67014a863ff4e89499edf2673a1f58813f5e761f0d31d64e62a9a95f59a5c",
                member: Some("Ground080_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Ground080_1K-JPG.zip",
                    bytes: 558874,
                    sha256: "34091e37c36cfc778fcdd77a4f1c64c7a4cc12c9b5bfbc1ecace700e2605d68b",
                    member: Some("Ground080_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Ground080_1K-JPG.zip",
                    bytes: 493875,
                    sha256: "93752e01f9b4a5de77d43567d4ca245372d2a55a8fefa8e2aca4be669f74cbdf",
                    member: Some("Ground080_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Ground080_1K-JPG.zip",
                bytes: 325683,
                sha256: "6d30eaac740d83a8ac06fdd166f43edd8e91529b8fff510b6f562564b59b69be",
                member: Some("Ground080_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "plain",
    },
    Surface {
        id: "snow",
        label: "Snow",
        source: Source::AmbientCg,
        source_id: "Snow006",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Snow006_1K-JPG.zip",
                bytes: 668846,
                sha256: "bf29965ab1e05abf3fdc7f103a2338a1ad454ac49d8ba2b766023bd1b91a64ec",
                member: Some("Snow006_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Snow006_1K-JPG.zip",
                bytes: 2081501,
                sha256: "6fe9ba49ce22b243a9c26d1aa7efe73455c782a75a18cdf2cc1be435a505b018",
                member: Some("Snow006_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Snow006_1K-JPG.zip",
                    bytes: 489185,
                    sha256: "949466be6c4ab509e356a7aaf4cc4379189b20acf4f2029c891fab8cea183cbe",
                    member: Some("Snow006_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Snow006_1K-JPG.zip",
                    bytes: 501335,
                    sha256: "dc51a768a2fe83f4c52aed680edc79000bcd51c847e3c887d2a64354013388a4",
                    member: Some("Snow006_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Snow006_1K-JPG.zip",
                bytes: 463467,
                sha256: "400747f78a1ccd3e5e78d2348a7c4124b3cc398cedb6322bae4cc070b39b5c40",
                member: Some("Snow006_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 2.5,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "plain",
    },
    // Its size isn't given: drawn at 2 m, as PaceMap draws it.
    Surface {
        id: "rock",
        label: "Rock",
        source: Source::AmbientCg,
        source_id: "Rock030",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Rock030_1K-JPG.zip",
                bytes: 1483352,
                sha256: "1dca8a336518ce0adca4b5cbe2ab30819c8769388f1c15278082a99f022c615a",
                member: Some("Rock030_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Rock030_1K-JPG.zip",
                bytes: 2528233,
                sha256: "8fd1d22eb6c7b6e4a374196c0de791f724538b8b86eb9c7a946fec1f5834cb94",
                member: Some("Rock030_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Rock030_1K-JPG.zip",
                    bytes: 568556,
                    sha256: "405ab1943485560bc01cd0c6c10065195adf7ef9c554f9b24914c3311751dde6",
                    member: Some("Rock030_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Rock030_1K-JPG.zip",
                    bytes: 669875,
                    sha256: "f37850f72994458994716d084683d80611528d1685264bde3071569e8ca53489",
                    member: Some("Rock030_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Rock030_1K-JPG.zip",
                bytes: 348477,
                sha256: "7739ae7883e6f7600e2a87319e7eada73fb654241909f3da24ef301a10c5665b",
                member: Some("Rock030_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 2.0,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "concrete",
    },
    Surface {
        id: "gravel",
        label: "Gravel",
        source: Source::AmbientCg,
        source_id: "Gravel022",
        maps: Maps {
            base: File {
                name: "base.jpg",
                url: "https://ambientcg.com/get?file=Gravel022_1K-JPG.zip",
                bytes: 1424058,
                sha256: "5906254cb658d14ea9cd4531d04b296d86db7ec8d55acfa000c27f029fb82ee7",
                member: Some("Gravel022_1K-JPG_Color.jpg"),
            },
            normal: File {
                name: "normal.jpg",
                url: "https://ambientcg.com/get?file=Gravel022_1K-JPG.zip",
                bytes: 2460248,
                sha256: "46dc87e9a36b93dea4967b37ba5aaf23abf31c0327ff9e36b0cb8b36c9da5059",
                member: Some("Gravel022_1K-JPG_NormalGL.jpg"),
            },
            arm: Arm::Apart {
                occlusion: Some(File {
                    name: "occlusion.jpg",
                    url: "https://ambientcg.com/get?file=Gravel022_1K-JPG.zip",
                    bytes: 880026,
                    sha256: "cbb2fe04884cd7f4203696192f5cbe3a538b113d849a47f89ef270f09645da60",
                    member: Some("Gravel022_1K-JPG_AmbientOcclusion.jpg"),
                }),
                roughness: File {
                    name: "roughness.jpg",
                    url: "https://ambientcg.com/get?file=Gravel022_1K-JPG.zip",
                    bytes: 542531,
                    sha256: "582fc37a8c90839eea0aea1ad027f32527126845c916d5288d36f049f18ca93e",
                    member: Some("Gravel022_1K-JPG_Roughness.jpg"),
                },
            },
            height: Some(File {
                name: "height.jpg",
                url: "https://ambientcg.com/get?file=Gravel022_1K-JPG.zip",
                bytes: 702515,
                sha256: "8aad3ea4f4077110e50b40763c9d3142293f44fee891ce6f89471d94b9f83b41",
                member: Some("Gravel022_1K-JPG_Displacement.jpg"),
            }),
        },
        metres: 1.5,
        aspect: 1.0,
        repeat: Repeat::Free,
        painted: "concrete",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_files_pinned() {
        let mut ids: Vec<&str> = SKIES
            .iter()
            .map(|s| s.id)
            .chain(SURFACES.iter().map(|s| s.id))
            .collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "an id is used twice");
        let files = SKIES
            .iter()
            .map(|s| s.file)
            .chain(SURFACES.iter().flat_map(|s| s.maps.files()));
        for f in files {
            assert_eq!(f.sha256.len(), 64, "{}", f.url);
            assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{}", f.url);
            assert!(f.url.starts_with("https://"), "{}", f.url);
            assert!(f.bytes > 0);
        }
        for s in SURFACES {
            assert!(
                ["plain", "concrete", "wood", "tile"].contains(&s.painted),
                "{}",
                s.id
            );
            assert!(s.metres > 0.1, "{}", s.id);
            assert!(s.aspect > 0.1 && s.aspect <= 10.0, "{}", s.id);
            // No two maps of a surface land on the same name in its folder, nor on the ARM
            // packed there.
            let mut names: Vec<&str> = s.maps.files().iter().map(|f| f.name).collect();
            if let Arm::Apart { .. } = s.maps.arm {
                names.push(PACKED_ARM);
            }
            let n = names.len();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), n, "{}", s.id);
        }
    }

    #[test]
    fn zipped_files_name_their_member_and_its_source_packs_no_arm() {
        for s in SURFACES {
            for f in s.maps.files() {
                match s.source {
                    // ambientCG offers zips only: each map is the file inside one zip.
                    Source::AmbientCg => {
                        let member = f.member.unwrap_or_else(|| panic!("{} {}", s.id, f.name));
                        assert!(f.url.ends_with(".zip"), "{}", f.url);
                        assert!(member.starts_with(s.source_id), "{member}");
                        assert!(!member.contains(".."), "{member}");
                    }
                    Source::PolyHaven => assert_eq!(f.member, None, "{}", f.url),
                }
            }
            let apart = matches!(s.maps.arm, Arm::Apart { .. });
            assert_eq!(apart, s.source == Source::AmbientCg, "{}", s.id);
            // One zip a surface: fetched once for all its maps.
            let mut urls: Vec<&str> = s.maps.files().iter().map(|f| f.url).collect();
            urls.dedup();
            if s.source == Source::AmbientCg {
                assert_eq!(urls.len(), 1, "{}", s.id);
            }
        }
    }
}
