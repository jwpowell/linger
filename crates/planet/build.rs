//! A fingerprint of the sources that decide a baked planet (`bake.rs`): a bake on disk is used only
//! by a build whose fingerprint matches, so a change to the solve never shows a stale planet.

use std::path::Path;

/// The modules a bake depends on. The cascade and everything below it are not among them: they
/// refine a bake, they do not change it.
const SOURCES: [&str; 9] =
    ["bake.rs", "channel.rs", "coarse.rs", "cube.rs", "det.rs", "erode.rs", "global.rs", "piedmont.rs", "river.rs"];

fn main() {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for name in SOURCES {
        let path = Path::new("src").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        for b in std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())) {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=LINGER_BAKE_FINGERPRINT={h:016x}");
    // A region (`region.rs`) also depends on the cascade it blends into and on where the site is.
    for name in ["alluvium.rs", "cascade.rs", "region.rs", "site.rs"] {
        let path = Path::new("src").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        for b in std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())) {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=LINGER_REGION_FINGERPRINT={h:016x}");
}
