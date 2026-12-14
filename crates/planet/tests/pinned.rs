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
    assert_eq!(GENERATOR_VERSION, 11);
}

#[test]
fn seed_1_is_pinned() {
    check(
        1,
        &[
            ("astronomy", "a4737207ae0ee30e"),
            ("cascade_level_04", "d028fe5d7e834dcc"),
            ("cascade_level_08", "f5c52ff01ca298b6"),
            ("cascade_level_12", "446a6a1d11b673df"),
            ("cascade_level_16", "8e1f5659faf4eccf"),
            ("cascade_level_20", "149384492897f59b"),
            ("generator_version", "11"),
            ("global", "fa0e463cca6e07f1"),
            ("micro_45cm", "b1f21f9db971b8f1"),
            ("patch_64m", "c4ecbbbb94e3454a"),
            ("site", "66b9bd9f5c617b81"),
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
            ("cascade_level_04", "a99eda5a1371ef43"),
            ("cascade_level_08", "c892dbb5a8a45477"),
            ("cascade_level_12", "10b304236242e19d"),
            ("cascade_level_16", "1d7b6abcfdf68f1a"),
            ("cascade_level_20", "27526e8372b8bb77"),
            ("generator_version", "11"),
            ("global", "f107a42038703a78"),
            ("micro_45cm", "c79a07a44d279568"),
            ("patch_64m", "9d5ad183e16f9292"),
            ("site", "4ca2e4fa1f81107e"),
            ("wash_128m", "dba41c4d39ad756d"),
        ],
    );
}
