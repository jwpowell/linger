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
    assert_eq!(GENERATOR_VERSION, 20);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "6653b660c86c6fa3"),
            ("cascade_level_08", "a72ebb12388ef69d"),
            ("cascade_level_12", "95a192fd4808e624"),
            ("cascade_level_16", "2c36e6f45c316c4c"),
            ("cascade_level_20", "0620b7b7a6541514"),
            ("generator_version", "20"),
            ("global", "eae4a01572420b2d"),
            ("tiles", "0b6e7472e8a39fb1"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "f2450b6ba85b9bb0"),
            ("cascade_level_08", "d03ee8d757457604"),
            ("cascade_level_12", "f9985fe19a4e26ef"),
            ("cascade_level_16", "c47c7778360320c3"),
            ("cascade_level_20", "5e4dd03a11338e1e"),
            ("generator_version", "20"),
            ("global", "d8252d2ed007e04c"),
            ("tiles", "7b46548f884db978"),
        ],
    );
}
