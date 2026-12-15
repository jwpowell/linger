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
    assert_eq!(GENERATOR_VERSION, 13);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "8dc6a7fd5c47e861"),
            ("cascade_level_08", "a070b434f2b358b6"),
            ("cascade_level_12", "6a22ee7775d074e8"),
            ("cascade_level_16", "5917ed313215f52e"),
            ("cascade_level_20", "f801f065b374211d"),
            ("generator_version", "13"),
            ("global", "e38d96c9bd63d2be"),
            ("tiles", "5915efb96b283d95"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "6e72b1860302af5d"),
            ("cascade_level_08", "88953b3bba674b47"),
            ("cascade_level_12", "cbb647697d91d4d0"),
            ("cascade_level_16", "2438accbe106fc76"),
            ("cascade_level_20", "9c5542e93e969611"),
            ("generator_version", "13"),
            ("global", "ca41802a20aec0d5"),
            ("tiles", "1ba4b68053cecdb9"),
        ],
    );
}
