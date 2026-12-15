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
    assert_eq!(GENERATOR_VERSION, 15);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "5afc4a237ae339af"),
            ("cascade_level_08", "457d3a83837c32bb"),
            ("cascade_level_12", "c3d1906232353415"),
            ("cascade_level_16", "a955a795f1f48bde"),
            ("cascade_level_20", "168e4c3b141722be"),
            ("generator_version", "15"),
            ("global", "e38d96c9bd63d2be"),
            ("tiles", "e9a92e913ddf7542"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "509cc9d6a079ced0"),
            ("cascade_level_08", "0af8f587c25d3e72"),
            ("cascade_level_12", "c3dbdadfc785d727"),
            ("cascade_level_16", "ebd17ea579935d0d"),
            ("cascade_level_20", "0ca4418e86e967f8"),
            ("generator_version", "15"),
            ("global", "ca41802a20aec0d5"),
            ("tiles", "24b0085d993aafd0"),
        ],
    );
}
