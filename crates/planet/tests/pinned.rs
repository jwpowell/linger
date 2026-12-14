//! W1 done-when: the generator's output is pinned bit for bit. CI runs this on x86-64 and on
//! aarch64 runners, so passing on both means matching hashes on two machines (I1, P4). A deliberate
//! generator change bumps GENERATOR_VERSION and updates these values in the same commit. `tiles`
//! pins the map tile set of `tile::sample_set` (M1: the same planet bit for bit on two machines).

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
    assert!(wrong.is_empty(), "seed {seed}, {}: {:#?}", std::env::consts::ARCH, wrong);
}

#[test]
fn generator_version_is_pinned() {
    assert_eq!(GENERATOR_VERSION, 12);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "c81a851a6ebe2b7c"),
            ("cascade_level_08", "e17d41ecc000b0b1"),
            ("cascade_level_12", "cd25ee4a30dc3cca"),
            ("cascade_level_16", "8108e03733aad4c2"),
            ("cascade_level_20", "04c543db36193a22"),
            ("generator_version", "12"),
            ("global", "e38d96c9bd63d2be"),
            ("micro_45cm", "b1f21f9db971b8f1"),
            ("patch_64m", "c4ecbbbb94e3454a"),
            ("site", "66b9bd9f5c617b81"),
            ("tiles", "0e803390767300f4"),
            ("wash_128m", "f5d96500f12c8a72"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "0a9b1f037a4563b2"),
            ("cascade_level_08", "4c1eecf105cacae1"),
            ("cascade_level_12", "193651e4801cd2d5"),
            ("cascade_level_16", "57a87d70b07c0662"),
            ("cascade_level_20", "9400c4154c66f187"),
            ("generator_version", "12"),
            ("global", "ca41802a20aec0d5"),
            ("micro_45cm", "c79a07a44d279568"),
            ("patch_64m", "9d5ad183e16f9292"),
            ("site", "4ca2e4fa1f81107e"),
            ("tiles", "7b0726e8e9447785"),
            ("wash_128m", "dba41c4d39ad756d"),
        ],
    );
}
