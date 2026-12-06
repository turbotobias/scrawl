//! Who made each asset, and where to thank them.
//!
//! CC0 asks for no credit, but Poly Haven says it is appreciated, and its API terms (2.5) ask a
//! product that shows its content to say where it comes from, lightly, without implying that
//! the product is made or endorsed by Poly Haven. So beside each sky and surface a picker shows
//! its makers and its source, links to the asset's own page, and offers the source's page for
//! support. Poly Haven is funded mostly by its patrons, and its license page asks anyone who
//! uses its assets often to consider supporting it.
//!
//! The makers live here, beside the catalogue rather than in it, so a catalogue entry stays its
//! files and their physical sizes. A test holds the two together.

use crate::catalogue::Source;

/// Each asset's makers, by its source's id, as the source names them (Poly Haven:
/// `https://api.polyhaven.com/info/<id>`, `authors`, read 2026-12-06). The order is theirs.
const MAKERS: &[(&str, &[&str])] = &[
    // Skies
    ("studio_small_09", &["Sergej Majboroda"]),
    ("brown_photostudio_02", &["Sergej Majboroda"]),
    ("photo_studio_loft_hall", &["Sergej Majboroda"]),
    (
        "kloofendal_48d_partly_cloudy_puresky",
        &["Greg Zaal", "Jarod Guest"],
    ),
    ("spruit_sunrise", &["Greg Zaal"]),
    ("canary_wharf", &["Andreas Mischok"]),
    ("shanghai_bund", &["Greg Zaal"]),
    ("moonless_golf", &["Greg Zaal"]),
    // Surfaces
    ("concrete_floor_02", &["Rob Tuytel"]),
    ("wood_floor", &["Dimitrios Savva"]),
    (
        "dark_wood",
        &["Dimitrios Savva", "Dario Barresi", "Rico Cilliers"],
    ),
    ("oak_veneer_01", &["Jenelle van Heerden"]),
    ("plywood", &["Rob Tuytel"]),
    ("marble_01", &["Rob Tuytel"]),
    ("terrazzo_tiles", &["Amal Kumar"]),
    ("interior_tiles", &["Charlotte Baglioni"]),
    ("granite_tile_03", &["Charlotte Baglioni"]),
    ("asphalt_02", &["Rob Tuytel"]),
];

/// The people who made an asset (none known: empty, as for ambientCG, which names no one).
pub fn makers(source_id: &str) -> &'static [&'static str] {
    MAKERS
        .iter()
        .find(|(id, _)| *id == source_id)
        .map_or(&[], |(_, names)| names)
}

/// Where a source takes support from its users.
pub fn support(source: Source) -> &'static str {
    match source {
        Source::PolyHaven => "https://www.patreon.com/polyhaven",
        Source::AmbientCg => "https://www.patreon.com/ambientcg",
    }
}

/// The credit line for an asset: "by Greg Zaal and Jarod Guest, from Poly Haven (CC0 1.0)".
pub fn line(source: Source, source_id: &str) -> String {
    let from = format!("from {} ({})", source.name(), source.licence());
    match makers(source_id) {
        [] => from,
        [one] => format!("by {one}, {from}"),
        [rest @ .., last] => format!("by {} and {last}, {from}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::{SKIES, SURFACES};

    #[test]
    fn every_poly_haven_asset_names_its_makers() {
        let assets = SKIES
            .iter()
            .map(|s| (s.source, s.source_id))
            .chain(SURFACES.iter().map(|s| (s.source, s.source_id)));
        for (source, id) in assets {
            if source == Source::PolyHaven {
                assert!(!makers(id).is_empty(), "{id} names no makers");
            }
        }
        // And no maker is left for an asset the catalogue no longer has.
        for (id, _) in MAKERS {
            let known = SKIES.iter().any(|s| s.source_id == *id)
                || SURFACES.iter().any(|s| s.source_id == *id);
            assert!(known, "{id} isn't in the catalogue");
        }
    }

    #[test]
    fn a_credit_reads_as_a_sentence() {
        assert_eq!(
            line(Source::PolyHaven, "kloofendal_48d_partly_cloudy_puresky"),
            "by Greg Zaal and Jarod Guest, from Poly Haven (CC0 1.0)"
        );
        assert_eq!(
            line(Source::PolyHaven, "dark_wood"),
            "by Dimitrios Savva, Dario Barresi and Rico Cilliers, from Poly Haven (CC0 1.0)"
        );
        assert_eq!(
            line(Source::AmbientCg, "Ground048"),
            "from ambientCG (CC0 1.0)"
        );
    }
}
