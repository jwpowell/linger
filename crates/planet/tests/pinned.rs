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
    assert_eq!(GENERATOR_VERSION, 14);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "ec38d23d48bcc442"),
            ("cascade_level_08", "fb81dccc3af4dc58"),
            ("cascade_level_12", "1724e534fdc84ad8"),
            ("cascade_level_16", "dbbc45d8a0464a00"),
            ("cascade_level_20", "a72314da42d18132"),
            ("generator_version", "14"),
            ("global", "e38d96c9bd63d2be"),
            ("tiles", "49170144251d80e1"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "4e7083a6699095e0"),
            ("cascade_level_08", "75ba92f1d96b492b"),
            ("cascade_level_12", "1b74a8644cbb639f"),
            ("cascade_level_16", "2a5c394cf462c774"),
            ("cascade_level_20", "597739aa644d9fdb"),
            ("generator_version", "14"),
            ("global", "ca41802a20aec0d5"),
            ("tiles", "7add05eecbf3f951"),
        ],
    );
}
