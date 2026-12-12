//! W1 done-when: the generator's output is pinned bit for bit. CI runs this on x86-64 and on
//! aarch64 runners, so passing on both means matching hashes on two machines (I1, P4). A deliberate
//! generator change bumps GENERATOR_VERSION and updates these values in the same commit.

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
    assert_eq!(GENERATOR_VERSION, 3);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "467f281e6b6f75c1"),
            ("cascade_level_08", "e8672065609e8043"),
            ("cascade_level_12", "882c6ea9671dd5c7"),
            ("cascade_level_16", "22a306b7652329cc"),
            ("cascade_level_20", "ec8a5fa54d5ec4bb"),
            ("generator_version", "3"),
            ("global", "fa0e463cca6e07f1"),
            ("micro_45cm", "4548df65eb0f2c4c"),
            ("patch_64m", "e46d23a7e6749766"),
            ("site", "2b375a321f09a2e1"),
            ("wash_128m", "b277bd730c8df3da"),
        ],
    );
}

#[test]
fn seed_77_is_pinned() {
    check(
        77,
        &[
            ("astronomy", "25a3f4a4d19345cc"),
            ("cascade_level_04", "0b26152c72c0dd17"),
            ("cascade_level_08", "634e973bc8d892a7"),
            ("cascade_level_12", "63cc39ac7853e2a7"),
            ("cascade_level_16", "14ab71bfeb8cc97e"),
            ("cascade_level_20", "e573660968ab53c7"),
            ("generator_version", "3"),
            ("global", "f107a42038703a78"),
            ("micro_45cm", "fc9ec1db81214f25"),
            ("patch_64m", "8ab12df4c3b50852"),
            ("site", "7031b798190e594d"),
            ("wash_128m", "ac09291e7a8fbbf6"),
        ],
    );
}
