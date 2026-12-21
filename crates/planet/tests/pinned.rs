//! The generator's output is pinned bit for bit, so a run at any later time, on this machine or an
//! identical one, must give the same planet (I1, P4). A deliberate generator change bumps
//! GENERATOR_VERSION and updates these values in the same commit. `tiles` pins the map tile set of
//! `tile::sample_set` (M1: "the same seed gives the same planet bit for bit on two machines").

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
    assert_eq!(GENERATOR_VERSION, 22);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "a7e2e5cb2bae5877"),
            ("cascade_level_08", "23a6471e4e97c6ef"),
            ("cascade_level_12", "29210bcd74e2ea4c"),
            ("cascade_level_16", "b66c41c576b5c4bb"),
            ("cascade_level_20", "ffe49645a04b104b"),
            ("generator_version", "22"),
            ("global", "0d05d20a249016e4"),
            ("tiles", "0c2713400faf4869"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "6b77a41b6a7365cb"),
            ("cascade_level_08", "f8023c87361e29a3"),
            ("cascade_level_12", "8ccd430a3b9cc5ac"),
            ("cascade_level_16", "dc764c992f978bcf"),
            ("cascade_level_20", "36b1b9ef1cd6691b"),
            ("generator_version", "22"),
            ("global", "6fa6845ad8cf0ae1"),
            ("tiles", "74d1846721bbac8c"),
        ],
    );
}
