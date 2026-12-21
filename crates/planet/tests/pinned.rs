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
    assert_eq!(GENERATOR_VERSION, 21);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "8a5b954104c14ac1"),
            ("cascade_level_08", "7a8c0a970cf7909d"),
            ("cascade_level_12", "bc2d7d20a9b25704"),
            ("cascade_level_16", "a1f22a86ce825041"),
            ("cascade_level_20", "1e2cbacc6e6bc7dd"),
            ("generator_version", "21"),
            ("global", "757414ea10df7e63"),
            ("tiles", "b20d16dad857e634"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "91877b342d0e309a"),
            ("cascade_level_08", "574c812891dded41"),
            ("cascade_level_12", "24fde2cef915d326"),
            ("cascade_level_16", "e94068b8c3b7c003"),
            ("cascade_level_20", "3e6c78f9b8037aff"),
            ("generator_version", "21"),
            ("global", "be6e0d93cab9f0e4"),
            ("tiles", "d74abe9fc9c7afa7"),
        ],
    );
}
