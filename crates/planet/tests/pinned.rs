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
            ("cascade_level_04", "38f3fe02a775a93e"),
            ("cascade_level_08", "a533ed8851251217"),
            ("cascade_level_12", "c41979a501c13cbe"),
            ("cascade_level_16", "636f5083f1604409"),
            ("cascade_level_20", "8d8ffe543b50d30d"),
            ("generator_version", "19"),
            ("global", "b2c3a69d65f730eb"),
            ("tiles", "e004789130def3ac"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "e6dc76a295564238"),
            ("cascade_level_08", "2bcaf304bfafac69"),
            ("cascade_level_12", "bc606035da0051b5"),
            ("cascade_level_16", "8f1451e985907827"),
            ("cascade_level_20", "23867860b14b491d"),
            ("generator_version", "19"),
            ("global", "96326a2ee40fff7c"),
            ("tiles", "9964c73536affdf8"),
        ],
    );
}
