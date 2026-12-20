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
            ("cascade_level_04", "34cfdefefd2eeba1"),
            ("cascade_level_08", "8e29fde3f2e81f3d"),
            ("cascade_level_12", "86cca7d2eb349468"),
            ("cascade_level_16", "bfaa32145030e308"),
            ("cascade_level_20", "62e5e0478f3ee70c"),
            ("generator_version", "18"),
            ("global", "bb251fc5a310c214"),
            ("tiles", "411e765e76619c7a"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "5f7db335088d9556"),
            ("cascade_level_08", "1aa920ffd148e77e"),
            ("cascade_level_12", "e87358653fd8a6e0"),
            ("cascade_level_16", "e3c579645c8c78d2"),
            ("cascade_level_20", "f5992b4319eb9c29"),
            ("generator_version", "18"),
            ("global", "624c45205a966631"),
            ("tiles", "34f6b548f5d7787a"),
        ],
    );
}
