# look

The look of a 3D world, shared by Scrawl Studio (Metal) and PaceMap (Bevy, wgpu), so what one learns
the other has.

- `catalogue`: photographed skies and scanned surfaces (Poly Haven, ambientCG; CC0), each with its
  page, licence, real size and files pinned by SHA-256.
- `credits`: who made each asset (as its source names them), its credit line ("by Greg Zaal and
  Jarod Guest, from Poly Haven (CC0 1.0)") and where to support its source. Show it beside the
  asset: CC0 needs no credit, but Poly Haven appreciates it and its API terms ask for a light one.
- `fetch`: the files into a folder with `curl`, checked against their SHA-256 and renamed into
  place; mirrors are tried first.
- `bake` (feature `decode`, on by default): a sky's light from its photograph. The sun as one light
  that casts shadows, the rest as order-2 spherical harmonics, and an exposure that meters every
  sky alike.
- `shade`: `shade.wgsl`, functions with no bindings, all prefixed `look_`: GGX lighting, the
  environment BRDF, the sky's light on a surface, its ground projected under the camera, normal
  maps, and the Khronos PBR Neutral and AgX tone curves. `shade::msl()` (feature `msl`) translates it
  to Metal with naga, for a renderer that isn't wgpu.

Directions are y up, with the equirect convention `u = 0.5 + atan2(x, −z)/2π`, `v = acos(y)/π`
(the bake's tests and the WGSL agree on it).

```bash
cargo test -p look
cargo run -p look --example bake -- sky.exr             # the light of a sky, as JSON
cargo run -p look --example msl --features msl          # the shading, in Metal
```

## Using it

Scrawl takes it as a workspace member. PaceMap takes it by path, as it takes `pace-geo` from Pace:

```toml
look = { path = "../scrawl/crates/look" }
```

In Bevy, add `look::shade::WGSL` as a shader with `#define_import_path look::shade` put before it,
then `#import look::shade::{look_tone, …}` from your own material.

A change here reaches both on their next build. Before you change it, look at it in both: Studio's
stills (`scrawl studio B --still P.png`) and PaceMap's golden views. What the sources are, why they
were chosen, and how the light is measured: [docs/studio-assets.md](../../docs/studio-assets.md).
