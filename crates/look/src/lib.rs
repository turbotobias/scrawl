//! The look of a 3D world, shared by Scrawl Studio and PaceMap, so what one learns the other has:
//!
//! - [`catalogue`]: the skies and surfaces a world can be made of, where each comes from, its
//!   licence and its files pinned by SHA-256.
//! - [`credits`]: who made each one, its credit line, and where to support its source.
//! - [`fetch`] (feature `fetch`): getting those files into a folder, checked, once; a zipped
//!   source's files taken out of their zip, and a surface's ARM packed when its source gives its
//!   maps apart.
//! - [`bake`]: a sky's light measured from its photograph: the sun as a light that casts
//!   shadows, the rest as nine numbers of ambient light, and an exposure that meters every sky
//!   alike.
//! - [`shade`]: the shading both renderers draw with, in WGSL (Metal by translation): the
//!   surface's response to light, the sky's light on a surface, a sky's own ground on the floor,
//!   and the tone curve.
//!
//! Scrawl takes it as a workspace member, PaceMap by path (`../scrawl/crates/look`), as it takes
//! `pace-geo` from Pace. A change here reaches both on their next build; each checks it against
//! its own pictures (Scrawl's Studio stills, PaceMap's golden views).

pub mod bake;
pub mod catalogue;
pub mod credits;
#[cfg(feature = "fetch")]
pub mod fetch;
pub mod shade;
