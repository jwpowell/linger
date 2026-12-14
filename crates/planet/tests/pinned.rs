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
            ("cascade_level_04", "86452837b4d992d7"),
            ("cascade_level_08", "5a736215325ec401"),
            ("cascade_level_12", "92c3707209a31381"),
            ("cascade_level_16", "9f14b698716a6130"),
            ("cascade_level_20", "ed17c9992a776ab9"),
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
            ("cascade_level_04", "91fb432807236aed"),
            ("cascade_level_08", "e69828f5288d183e"),
            ("cascade_level_12", "e05d1ff1e7ae1815"),
            ("cascade_level_16", "d5af30950b41f2be"),
            ("cascade_level_20", "994591d8379d3b38"),
            ("generator_version", "11"),
            ("global", "f107a42038703a78"),
            ("micro_45cm", "c79a07a44d279568"),
            ("patch_64m", "9d5ad183e16f9292"),
            ("site", "4ca2e4fa1f81107e"),
            ("wash_128m", "dba41c4d39ad756d"),
        ],
    );
}
