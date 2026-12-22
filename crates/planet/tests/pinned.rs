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
    assert_eq!(GENERATOR_VERSION, 23);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "50edd4ed5f2b71b0"),
            ("cascade_level_08", "b97f31b3d20b1e79"),
            ("cascade_level_12", "dab1030f04dafe51"),
            ("cascade_level_16", "9478800645309375"),
            ("cascade_level_20", "73cc2fea89477d34"),
            ("generator_version", "23"),
            ("global", "b10050572c79708a"),
            ("tiles", "cb112505cac3a5a8"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "f9e3e00a1c8bf5ed"),
            ("cascade_level_08", "c61244ee520ce304"),
            ("cascade_level_12", "df1502090c8ba0c5"),
            ("cascade_level_16", "12b89dd6f14c8947"),
            ("cascade_level_20", "e0f704bf472517a1"),
            ("generator_version", "23"),
            ("global", "1627243bf54c8c72"),
            ("tiles", "60284164a389f0a5"),
        ],
    );
}
