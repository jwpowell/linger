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
    assert_eq!(GENERATOR_VERSION, 18);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "9c62f9e6b2e58629"),
            ("cascade_level_08", "f4477a1e45f055ec"),
            ("cascade_level_12", "7dec670d994d2ffb"),
            ("cascade_level_16", "4738fe3e5c1a5954"),
            ("cascade_level_20", "e2bd89dbfb42bb79"),
            ("generator_version", "18"),
            ("global", "7c1368ba8a01d5be"),
            ("tiles", "e037ca6e0824307b"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "0789a4032927244c"),
            ("cascade_level_08", "349830ebe5827e43"),
            ("cascade_level_12", "b0b11f70fdaa1c4f"),
            ("cascade_level_16", "145b046bb602faf2"),
            ("cascade_level_20", "8b168c86f0b0957b"),
            ("generator_version", "18"),
            ("global", "1157df1740ec0928"),
            ("tiles", "3a22d40c9d7c9496"),
        ],
    );
}
