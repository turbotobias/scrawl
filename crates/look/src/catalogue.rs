//! What a world can be made of: every sky and surface, where it comes from, under what licence,
//! and its exact bytes, pinned by SHA-256, so a download is the file chosen here or nothing.
//!
//! Chosen 2026-12-06 from Poly Haven's most used (CC0; its API terms ask that the software be
//! named in each request and that Poly Haven be named where people pick an asset). Ids are ours
//! and stable: a document keeps `"studio"` whatever the source renames. Adding an entry here
//! makes it a choice in every app that reads this list.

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

/// A surface's maps: colour (sRGB), normal (OpenGL convention, green up) and the packed
/// ambient occlusion, roughness and metalness (R, G, B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Maps {
    pub base: File,
    pub normal: File,
    pub arm: File,
}

impl Maps {
    pub fn files(&self) -> [File; 3] {
        [self.base, self.normal, self.arm]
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
    /// The edge of one repeat, metres.
    pub metres: f32,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/concrete_floor_02/concrete_floor_02_nor_gl_2k.jpg",
                bytes: 935810,
                sha256: "ce12d18f283f884f4be6f6c110f81582376049caada1e226958659d3d5fbaae1",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/concrete_floor_02/concrete_floor_02_arm_2k.jpg",
                bytes: 702807,
                sha256: "bea1da529cfaf1dba9d127b8ae89793530d261f199409cdebb23abf750306c74",
            },
        },
        metres: 2.0,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/wood_floor/wood_floor_nor_gl_2k.jpg",
                bytes: 1863576,
                sha256: "eff2e4db46bab930dc05997faf5085157eec4fd652cdfc6cd01fa11edd56ef10",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/wood_floor/wood_floor_arm_2k.jpg",
                bytes: 1928292,
                sha256: "dc024a5c535c2c513d91d9d0e541f9c4d249b9a4110f3819d60c29631bc98145",
            },
        },
        metres: 1.7,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/dark_wood/dark_wood_nor_gl_2k.jpg",
                bytes: 1603278,
                sha256: "624c7262c726cbc7da8ad02941dc6c95dec104fdc20e2804560ea112814b1d5d",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/dark_wood/dark_wood_arm_2k.jpg",
                bytes: 2604559,
                sha256: "92583d92c722eb58db4c5e32e35041898f7fee1ce9eca2ae63250ffb7a286fdb",
            },
        },
        metres: 2.0,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/oak_veneer_01/oak_veneer_01_nor_gl_2k.jpg",
                bytes: 2429019,
                sha256: "e74a9d3ddcd86473a21815a28464f4dac4ceb8f86e7f170226dede8ed70d8eb9",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/oak_veneer_01/oak_veneer_01_arm_2k.jpg",
                bytes: 4469311,
                sha256: "c1a3453f517fe566ca01f431c72b0ab29120ffce33922f88f3b1100a720b17ce",
            },
        },
        metres: 1.83,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/plywood/plywood_nor_gl_2k.jpg",
                bytes: 2836023,
                sha256: "2391dbe49aaecd6584d12731d4470bf91ba33b5c7f05c78ec5900fcae28f0310",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/plywood/plywood_arm_2k.jpg",
                bytes: 4039721,
                sha256: "d3f2901628fd8532ad9580b87ed5218072826786ecc118610f79c0e1a42341da",
            },
        },
        metres: 0.5,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/marble_01/marble_01_nor_gl_2k.jpg",
                bytes: 409581,
                sha256: "d5e17ccb2913adbf28fcb781fddf0aa711259ddea6c1c918442f9a3589aa4660",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/marble_01/marble_01_arm_2k.jpg",
                bytes: 214100,
                sha256: "28a022c868faf8d893a23082c54494fdc3381db302b05bcbf7f310d353d7464a",
            },
        },
        metres: 1.5,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/terrazzo_tiles/terrazzo_tiles_nor_gl_2k.jpg",
                bytes: 509402,
                sha256: "48f79a943f626c90cfeac4528b765d9f7df862883890a9d05ddf00a2209e0fa4",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/terrazzo_tiles/terrazzo_tiles_arm_2k.jpg",
                bytes: 2023471,
                sha256: "4480ba6a92d33d475b730126bb9608cfaa93d9b4b668b57181102cf23c380f1e",
            },
        },
        metres: 2.0,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/interior_tiles/interior_tiles_nor_gl_2k.jpg",
                bytes: 1924372,
                sha256: "67dc47321ca45fc71123eb3c285f7859ca47147d2a93655ee53d44f6a284bffe",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/interior_tiles/interior_tiles_arm_2k.jpg",
                bytes: 2472830,
                sha256: "a0c9e96712f5184f569537b3efaf7179d15d4a6398c1fa69ededefc8227e30e1",
            },
        },
        metres: 1.9,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/granite_tile_03/granite_tile_03_nor_gl_2k.jpg",
                bytes: 3183841,
                sha256: "dcc19d681cbf97a1cd4c16eeef0e6a82198d89183860abadb94049ade1216c94",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/granite_tile_03/granite_tile_03_arm_2k.jpg",
                bytes: 2024120,
                sha256: "ccea1c0304ec2fae9510c4d07f9a5b1d9521e31ec217a152533ef9de4e6c6e38",
            },
        },
        metres: 1.802,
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
            },
            normal: File {
                name: "normal.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/asphalt_02/asphalt_02_nor_gl_2k.jpg",
                bytes: 4943950,
                sha256: "ffe49db71a0fd34c1e259625df66a302a237597d6ef655307987ec4e45bc6f21",
            },
            arm: File {
                name: "arm.jpg",
                url: "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/2k/asphalt_02/asphalt_02_arm_2k.jpg",
                bytes: 1299186,
                sha256: "ed70e88640e4ed51cf1c3e57cb20db26983599b20b867c2526439e3a2c849fea",
            },
        },
        metres: 3.0,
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
        }
    }
}
