# Studio's skies and surfaces

Studio's 3D scenes can be lit by a photographed sky and stand on a scanned floor. This page says where
they come from, why those sources, what was chosen, and how the light is taken out of a photograph.
The code is the `look` crate (`crates/look`), which PaceMap shares: see the end of this page.

Sources and licences were checked on 2026-12-06. Check them again before you add a source or lean on
a term below.

## What makes a scene look photographed

In order of how much each one buys:

1. **Light from a real place.** An HDRI is a 360° photograph that keeps the true brightness of
   everything in it, so the sun is thousands of times brighter than the sky. Lit by one, a surface
   gets the light and the reflections of a real place. No painted gradient comes close.
2. **Surfaces scanned from real ones.** A PBR material is a set of maps of one surface: its colour
   with the light taken out (base colour), its bumps (normal), and how rough and how metallic each
   point is with its ambient occlusion (ARM: occlusion, roughness, metalness in the red, green and
   blue channels). Measured at a known size, so it tiles at real scale.
3. **A tone curve made for it.** Real light runs far past what a screen shows. A good curve rolls
   the highlights off without bending the colours (Khronos PBR Neutral) or like film (AgX).
4. **The rest Studio already had:** soft shadows from a sun of the right size, contact shadows,
   reflections that blur with roughness, haze, depth of field and grain.

## Sources

| Source | Licence | What it has | Used |
|---|---|---|---|
| [Poly Haven](https://polyhaven.com/license) | CC0, no attribution required | HDRIs, PBR materials and models | Yes: every sky and surface today |
| [ambientCG](https://docs.ambientcg.com/license/) | CC0 | PBR materials, some HDRIs | Nine ground surfaces (`Source::AmbientCg`): PaceMap's ground near the eye, and Studio's floors |
| [Physically Based](https://github.com/AntonPalmqvist/physically-based-api) | CC0 | Measured base colour, IOR and roughness of real materials | Reference values for painted surfaces and metals |
| Megascans on Fab | Fab licence | Very good scans, free since 2026-11 ([CG Channel](https://www.cgchannel.com/2026/11/epic-has-made-megascans-free-again-for-good-this-time/)) | No: see below |
| Making our own | Ours | Photographs with a 360° camera, scans with a phone | Only a person's own sky (below) |

**Why not Megascans.** The [Fab licence](https://dev.epicgames.com/documentation/fab/licenses-and-pricing-in-fab)
lets you use an asset in your own work but not hand out the files themselves. Scrawl fetches each
file to each person's Mac, which is handing it out. CC0 has no such limit, and lets Scrawl's public
repository name each file and its checksum.

**Why not make our own.** Poly Haven's skies are shot with bracketed exposures and calibrated, which
a phone can't match, and its surfaces are measured at a known size. Making our own would cost weeks
for something worse. What is worth making is a person's own sky: *Your own sky…* reads any `.hdr` or
`.exr`, such as one from a 360° camera of their desk.

**What Poly Haven asks, and what Scrawl does.** Read on 2026-12-06 from their
[license](https://polyhaven.com/license), the API's [terms](https://github.com/Poly-Haven/Public-API/blob/master/ToS.md)
and their [corporate page](https://polyhaven.com/corporate):

- *Every request names the software* (terms 2.4), so they can count an app's use together. Every
  download Scrawl makes, and the one-off reads of the API that built the catalogue, send
  `Scrawl/<version> (+https://github.com/turbotobias/scrawl)`.
- *Say where the content comes from, lightly, and never as if Poly Haven made or endorses the
  product* (terms 2.5, for products that show content from the live API; the CC0 assets
  themselves need no credit, "although it is appreciated"). Scrawl credits them anyway: the
  picker names each one "· Poly Haven", and under the chosen one says who made it, from where and
  under what licence ("By Greg Zaal and Jarod Guest, from Poly Haven (CC0 1.0)"), with a link to
  the asset's own page and one to support Poly Haven. `scrawl looks` prints the same.
- *Don't degrade the service* (terms 2.6). Each file is fetched once per Mac, at 2K rather than
  the largest, only when a scene uses it, and kept; an export never fetches what is already
  here.
- *Support, if you benefit* (license page; terms 2.7). Poly Haven is funded mostly by its patrons:
  the picker and `scrawl looks` point to [its Patreon](https://www.patreon.com/polyhaven). A
  company that depends on the library can also fund it directly or buy a bulk snapshot (the
  corporate page). Whether Scrawl gives is the owner's decision, not the code's.

The files come from Poly Haven's own CDN, so their counts see every download. A mirror of our own
(`Fetcher::mirrors`) is only for when theirs fails, never in front of it, which would hide the
use they track.

## The set

Eight skies and ten surfaces, chosen to cover the moods a product shot needs, each tried under a
phone at rest and from a low camera. Skies are 2K EXR or HDR (5 MB each), enough for light and
blurred reflections; surfaces are 2K JPEG, three maps each (2 to 10 MB). All eighteen are 116 MB.
Then nine ground surfaces from ambientCG, which PaceMap draws near the eye (below).

| Sky | Poly Haven | By | Mood |
|---|---|---|---|
| Small studio | [`studio_small_09`](https://polyhaven.com/a/studio_small_09) | Sergej Majboroda | Softboxes, neutral |
| Warm studio | [`brown_photostudio_02`](https://polyhaven.com/a/brown_photostudio_02) | Sergej Majboroda | Warm, wood |
| Loft | [`photo_studio_loft_hall`](https://polyhaven.com/a/photo_studio_loft_hall) | Sergej Majboroda | Big windows, daylight |
| Clouds | [`kloofendal_48d_partly_cloudy_puresky`](https://polyhaven.com/a/kloofendal_48d_partly_cloudy_puresky) | Greg Zaal, Jarod Guest | Open sky, no ground |
| Sunrise | [`spruit_sunrise`](https://polyhaven.com/a/spruit_sunrise) | Greg Zaal | Low sun, long shadows |
| Plaza | [`canary_wharf`](https://polyhaven.com/a/canary_wharf) | Andreas Mischok | City, glass |
| River | [`shanghai_bund`](https://polyhaven.com/a/shanghai_bund) | Greg Zaal | City at dusk |
| Night | [`moonless_golf`](https://polyhaven.com/a/moonless_golf) | Greg Zaal | Dark, starlit |

| Surface | Poly Haven | By | Repeats every |
|---|---|---|---|
| Worn concrete | [`concrete_floor_02`](https://polyhaven.com/a/concrete_floor_02) | Rob Tuytel | 2 m, broken up |
| Boards | [`wood_floor`](https://polyhaven.com/a/wood_floor) | Dimitrios Savva | 1.7 m |
| Dark wood | [`dark_wood`](https://polyhaven.com/a/dark_wood) | Dimitrios Savva, Dario Barresi, Rico Cilliers | 2 m |
| Oak | [`oak_veneer_01`](https://polyhaven.com/a/oak_veneer_01) | Jenelle van Heerden | 1.83 m, broken up |
| Plywood | [`plywood`](https://polyhaven.com/a/plywood) | Rob Tuytel | 0.5 m, broken up |
| Limestone | [`marble_01`](https://polyhaven.com/a/marble_01) | Rob Tuytel | 1.5 m |
| Terrazzo | [`terrazzo_tiles`](https://polyhaven.com/a/terrazzo_tiles) | Amal Kumar | 2 m |
| Ceramic | [`interior_tiles`](https://polyhaven.com/a/interior_tiles) | Charlotte Baglioni | 1.9 m |
| Granite | [`granite_tile_03`](https://polyhaven.com/a/granite_tile_03) | Charlotte Baglioni | 1.8 m |
| Asphalt | [`asphalt_02`](https://polyhaven.com/a/asphalt_02) | Rob Tuytel | 3 m, broken up |

The makers are in `look::credits`, as Poly Haven's API names them; a test keeps every Poly
Haven asset in the catalogue credited.

| Surface | ambientCG | Repeats every |
|---|---|---|
| Road | `Asphalt031` | 2 m (size not given), broken up |
| Cast concrete | `Concrete034` | 1.1 × 0.55 m, broken up |
| Grass | `Grass004` | 1.4 m, broken up |
| Forest floor | `ScatteredLeaves009` | 1.7 m, broken up |
| Soil | `Ground048` | 1.4 m, broken up |
| Sand | `Ground080` | 2 m (size not given), broken up |
| Snow | `Snow006` | 2.5 m, broken up |
| Rock | `Rock030` | 2 m (size not given), broken up |
| Gravel | `Gravel022` | 1.5 m, broken up |

ambientCG offers each only as a zip (1K JPEG, 4 to 11 MB): the catalogue pins each map as the file
inside it, by that file's own SHA-256, so the same file zipped again still matches. The fetcher
takes them out with `unzip` and throws the zip away. ambientCG gives occlusion and roughness as two
maps and no metal; the fetcher packs them into the `arm.png` every renderer reads, and keeps the
height map, which PaceMap blends two grounds by (the higher shows through). They are 1K, as PaceMap
draws them; Studio's Poly Haven floors are 2K. A repeat that isn't square says so (`aspect`).

"Broken up" surfaces have no grid, so the shader hides the repeat (each tile of the pattern is
shifted and turned by a hash of where it is). Tiles and boards keep their grid.

Each sky also says how far its own ground reaches (`reach`) and how high the camera stood
(`height`), so beyond the floor the shader can show the photograph's own ground in place of an
endless one.

**Where they live.** Nothing ships in the app. A sky or surface is fetched the first time a scene
uses it, into `~/Library/Application Support/scrawl/assets/<id>/` (a `.part` file, checked against
its SHA-256, then renamed), and kept. `scrawl looks` lists them and what is here; `scrawl looks
--fetch all` fetches every one. An export fetches what its scene needs before it starts; the editor
fetches in the background and shows a spinner on the picker.

## The light, measured

`look::bake` reads a sky once and keeps the result in `~/Library/Caches/scrawl/sky-light/`:

- **The sun.** The brightest texel, and everything within 25° of it brighter than the sky around it,
  is the sun: one light with a direction, a colour and a size (its spread), which casts the
  shadows. Inside that cone, the photograph is capped at 16× its mean brightness, so the sun isn't
  counted twice.
- **The rest** becomes nine numbers per colour (spherical harmonics of order 2), the light that
  reaches a surface facing any way.
- **Exposure.** Every sky is metered alike: the light on a grey card facing up is brought to 1.2,
  unless that would make the horizon brighter than 1.25, as at night, when the horizon decides.
- The **zenith, horizon and ground** averages colour the haze and the painted parts.

The scene turns the sky so its sun comes from where `light.direction` says, so the shadow stays
where the shot wants it.

## Sharing with PaceMap

PaceMap draws terrain with Bevy (wgpu, WGSL) and needs the same things: skies, ground materials, an
exposure that holds from noon to night, a tone curve. The `look` crate is the one place for them:

- `look::catalogue`: every sky and surface, its source, licence and checksums. PaceMap's ground
  materials are its ambientCG surfaces (`pace-map-bake materials`).
- `look::credits`: who made each one, its credit line, and where to support its source.
- `look::fetch`: the checked download, from the source first and mirrors only behind it; zipped
  files taken out, ARM packed.
- `look::bake`: a sky's sun, ambient light and exposure. PaceMap measures the sky it draws with it
  (`pace_world::sky::light`), white-balanced (`Light::balanced`) as its photographs are.
- `look::shade` (`shade.wgsl`): functions with no bindings, prefixed `look_`: the BRDF, the sky's
  light on a surface, the ground projection, normal maps, the two tone curves. Bevy imports it as a
  shader module (PaceMap's highlights, Fresnel, reflections, normal maps and tone shoulder);
  Studio's Metal shader gets it translated by naga at build time.

PaceMap takes the crate by path (`../scrawl/crates/look`), as it takes `pace-geo` from Pace. A change
here reaches both on their next build, and each checks it against its own pictures: Studio's stills
here, PaceMap's golden views there. A change that helps one and hurts the other shows up in the
other's pictures before it ships.
