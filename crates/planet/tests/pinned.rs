//! The generator's output is pinned, so a run at any later time on the same build gives the same
//! planet (the requirement is agreement to a millimetre; pinning the bits is the cheap way to
//! notice any change at all). These are the small planets solved in memory at 9.8 km cells
//! (`Planet::generate`), which run the same code as the baked one at a coarser root. A deliberate
//! generator change bumps GENERATOR_VERSION and updates these values in the same commit. `tiles`
//! pins the map tile set of `tile::sample_set`.

use linger_planet::{GENERATOR_VERSION, Planet};

fn check(seed: u64, expected: &[(&str, &str)]) {
    let got = Planet::generate(seed).hashes();
    let mut wrong = Vec::new();
    for (k, v) in expected {
        if got.get(*k).map(String::as_str) != Some(*v) {
            wrong.push(format!("{k}: pinned {v}, got {:?}", got.get(*k)));
        }
    }
    assert_eq!(got.len(), expected.len(), "a digest was added or removed");
    assert!(wrong.is_empty(), "seed {seed}: {wrong:#?}");
}

#[test]
fn generator_version_is_pinned() {
    assert_eq!(GENERATOR_VERSION, 24);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "9d3449155d713bc5"),
            ("cascade_level_08", "0dbb5c215a4ac74a"),
            ("cascade_level_12", "93704c8de409d51f"),
            ("cascade_level_16", "9ff3e6efafb74ef4"),
            ("cascade_level_20", "ec130d46d390220a"),
            ("generator_version", "24"),
            ("global", "83a5a106e7ab6357"),
            ("tiles", "ced3cd56f7e6fa53"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "9a806c764c4ebb69"),
            ("cascade_level_08", "ae16fd32fbd97f96"),
            ("cascade_level_12", "ab75f9ba3626a2d3"),
            ("cascade_level_16", "455f476b3476bf19"),
            ("cascade_level_20", "2efdab9d76a513e1"),
            ("generator_version", "24"),
            ("global", "ff851372dffdf60e"),
            ("tiles", "4f1e3c19f01d5463"),
        ],
    );
}
