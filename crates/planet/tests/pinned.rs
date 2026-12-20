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
    assert_eq!(GENERATOR_VERSION, 19);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "e7595197176cc485"),
            ("cascade_level_08", "9f37f8f8fe1e0df0"),
            ("cascade_level_12", "215769bb87293fd9"),
            ("cascade_level_16", "2596acafd1edf5b6"),
            ("cascade_level_20", "e9cce7de90303625"),
            ("generator_version", "19"),
            ("global", "0ed17fba400ac6e2"),
            ("tiles", "3fb24d49d3a594b3"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "9ed145ca4ebdcc20"),
            ("cascade_level_08", "57f8691d1034370e"),
            ("cascade_level_12", "96a1eb92365d9860"),
            ("cascade_level_16", "6d898bf93e0b1e82"),
            ("cascade_level_20", "c719b7c108cb86a7"),
            ("generator_version", "19"),
            ("global", "1f8f583568a21f8e"),
            ("tiles", "ff7ae130fb6faa1f"),
        ],
    );
}
