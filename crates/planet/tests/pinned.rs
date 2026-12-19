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
    assert_eq!(GENERATOR_VERSION, 16);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "403c850fcc82989f"),
            ("cascade_level_08", "be0c86806eb66589"),
            ("cascade_level_12", "08b1bea2ddec2f25"),
            ("cascade_level_16", "69380b892e404c9f"),
            ("cascade_level_20", "9332a6b2e6f91ef3"),
            ("generator_version", "16"),
            ("global", "e38d96c9bd63d2be"),
            ("tiles", "86fb92fb479ac67c"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "011a132252d3ed1e"),
            ("cascade_level_08", "fa4d5ed0a6173cb8"),
            ("cascade_level_12", "efe386b7a4cebd86"),
            ("cascade_level_16", "82b90c71cd381328"),
            ("cascade_level_20", "283bfa4929747bc8"),
            ("generator_version", "16"),
            ("global", "ca41802a20aec0d5"),
            ("tiles", "2dfb46217e9e1625"),
        ],
    );
}
