//! Baked planets on disk (Jeremy, 2026-12-22: the planet may bake). The erosion solve at 1.2 km
//! cells takes about a minute and 10 GB, so its result, the coarse levels (`coarse`), is written
//! once per seed and mapped from disk after that: a planet opens at once and holds in memory only
//! the places that are looked at.
//!
//! A bake belongs to the build that made it: its name carries a fingerprint of the sources that
//! decide it (`build.rs`), so a change to the solve bakes again instead of showing a stale
//! planet. The newest KEEP bakes are kept; older ones are removed when a new one is written.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::coarse::{self, Buf, Coarse, Flat};
use crate::cube;
use crate::erode;
use crate::global::Global;

/// The level a baked planet's solve ends at: 1.2 km cells, so a 90 km view shows a valley network
/// (about 75 cells across). LINGER_BAKE_LEVEL overrides it (5: a quarter of the time and space).
pub const LEVEL: u8 = 6;
/// Bakes kept on disk (about 8 GB each at level 6).
const KEEP: usize = 6;
const MAGIC: &[u8; 16] = b"linger planet 01";
const FINGERPRINT: &str = env!("LINGER_BAKE_FINGERPRINT");
/// Arrays start on page boundaries, so a mapped f32 array is aligned.
const ALIGN: usize = 4096;
/// Arrays of a level, in file order: elevation, roughness, drainage, rivers, discharge, crossings.
const ARRAYS: usize = 6;

/// The level baked planets are solved to.
pub fn level() -> u8 {
    let l = std::env::var("LINGER_BAKE_LEVEL").ok().and_then(|s| s.parse().ok()).unwrap_or(LEVEL);
    l.min(erode::MAX_LEVEL)
}

/// Where bakes are kept: LINGER_BAKE_DIR, or `linger/planets` in the user's cache directory.
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LINGER_BAKE_DIR") {
        return d.into();
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    cache.join("linger").join("planets")
}

fn path(seed: u64, root: u8) -> PathBuf {
    dir().join(format!("s{seed}-l{root}-{FINGERPRINT}.planet"))
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: an f32 is four bytes with no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn arrays(f: &Flat) -> [&[u8]; ARRAYS] {
    [bytes(&f.elev), bytes(&f.rough), &f.drain, &f.river, bytes(&f.q), bytes(&f.cross)]
}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Writes the coarse levels of planet `seed` to `path`, whole or not at all.
pub fn save(c: &Coarse, seed: u64, path: &Path) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let write = || -> io::Result<()> {
        let mut f = File::create(&tmp)?;
        let mut head = Vec::with_capacity(ALIGN);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&seed.to_le_bytes());
        head.extend_from_slice(&(c.root as u64).to_le_bytes());
        let mut at = ALIGN;
        for flat in &c.levels {
            for a in arrays(flat) {
                head.extend_from_slice(&(at as u64).to_le_bytes());
                head.extend_from_slice(&(a.len() as u64).to_le_bytes());
                at = (at + a.len()).next_multiple_of(ALIGN);
            }
        }
        assert!(head.len() <= ALIGN);
        head.resize(ALIGN, 0);
        f.write_all(&head)?;
        let pad = [0u8; ALIGN];
        for flat in &c.levels {
            for a in arrays(flat) {
                f.write_all(a)?;
                f.write_all(&pad[..a.len().next_multiple_of(ALIGN) - a.len()])?;
            }
        }
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Maps the coarse levels of planet `seed`, solved to `root`, from `path`.
pub fn load(path: &Path, seed: u64, root: u8) -> io::Result<Coarse> {
    let file = File::open(path)?;
    // SAFETY: bakes are written whole under another name and renamed into place, and never
    // written again, so the mapped bytes do not change under us.
    let map = Arc::new(unsafe { memmap2::Mmap::map(&file)? });
    let word = |at: usize| map.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    if map.get(..16) != Some(&MAGIC[..]) || word(16) != Some(seed) || word(24) != Some(root as u64) {
        return Err(bad("not this planet's bake"));
    }
    let mut levels = Vec::new();
    for l in 0..=root {
        let n = 6 * (cube::cells_per_edge(l) as usize).pow(2);
        let entry = |a: usize, size: usize, len: usize| -> io::Result<(usize, usize)> {
            let at = 32 + (l as usize * ARRAYS + a) * 16;
            let (off, bytes) = (word(at).unwrap_or(0) as usize, word(at + 8).unwrap_or(0) as usize);
            let fits = off % ALIGN == 0 && off.checked_add(bytes).is_some_and(|end| end <= map.len());
            if !fits || bytes != len * size {
                return Err(bad("a level of the bake is cut short"));
            }
            Ok((off, len))
        };
        let f32s = |a: usize, len: usize| -> io::Result<Buf<f32>> {
            let (offset, len) = entry(a, 4, len)?;
            Ok(Buf::Mapped { map: map.clone(), offset, len })
        };
        let u8s = |a: usize| -> io::Result<Buf<u8>> {
            let (offset, len) = entry(a, 1, n)?;
            Ok(Buf::Mapped { map: map.clone(), offset, len })
        };
        levels.push(Flat {
            elev: f32s(0, n)?,
            rough: f32s(1, n)?,
            drain: u8s(2)?,
            river: u8s(3)?,
            q: f32s(4, n)?,
            cross: f32s(5, if l < root { n } else { 0 })?,
        });
    }
    Ok(Coarse { root, levels })
}

/// The coarse levels of planet `g.seed` solved to `root`: from disk if this build baked it
/// before; otherwise solved now, which takes about a minute at level 6, and kept.
pub fn open(g: &Global, root: u8, threads: usize) -> Coarse {
    let path = path(g.seed, root);
    if let Ok(c) = load(&path, g.seed, root) {
        // Mark it used, so the bakes removed are the ones not opened for longest.
        let _ = File::options().append(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
        return c;
    }
    let cell_m = std::f64::consts::FRAC_PI_2 * g.radius_m / cube::cells_per_edge(root) as f64;
    eprintln!("linger: baking planet {} with {cell_m:.0} m cells, once (about a minute at 1.2 km)...", g.seed);
    let t = Instant::now();
    let c = coarse::build(erode::solve_to(g, root, threads), threads);
    let solved = t.elapsed().as_secs_f64();
    match save(&c, g.seed, &path).and_then(|()| load(&path, g.seed, root)) {
        Ok(mapped) => {
            prune(&path);
            eprintln!(
                "linger: planet {} baked in {:.0} s ({solved:.0} s of it the solve), kept as {}",
                g.seed,
                t.elapsed().as_secs_f64(),
                path.display()
            );
            mapped
        }
        Err(err) => {
            eprintln!(
                "linger: planet {} could not be kept in {} ({err}); holding it in memory",
                g.seed,
                path.display()
            );
            c
        }
    }
}

/// Removes all but the KEEP most recently used bakes, never `keep`, and files left by a bake
/// that did not finish.
fn prune(keep: &Path) {
    let Some(Ok(entries)) = keep.parent().map(fs::read_dir) else { return };
    let mut bakes = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        let Ok(used) = e.metadata().and_then(|m| m.modified()) else { continue };
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        if ext == "planet" && p != keep {
            bakes.push((used, p));
        } else if ext.starts_with("tmp") && used.elapsed().is_ok_and(|age| age > Duration::from_secs(3600)) {
            let _ = fs::remove_file(&p);
        }
    }
    bakes.sort();
    bakes.reverse();
    for (_, p) in bakes.into_iter().skip(KEEP - 1) {
        let _ = fs::remove_file(&p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bake read back from disk is the planet that was written, and a file for another planet
    /// or a file cut short is refused.
    #[test]
    fn a_bake_reads_back_as_it_was_written() {
        let g = Global::generate_at(5, 1);
        let dir = std::env::temp_dir().join(format!("linger-bake-test-{}", std::process::id()));
        let path = dir.join("planet");
        save(&g.coarse, 5, &path).unwrap();
        let back = load(&path, 5, 1).unwrap();
        assert_eq!(back.levels.len(), g.coarse.levels.len());
        for (a, b) in g.coarse.levels.iter().zip(&back.levels) {
            assert_eq!(arrays(a), arrays(b));
        }
        assert!(load(&path, 6, 1).is_err(), "another seed's bake was accepted");
        assert!(load(&path, 5, 2).is_err(), "another level's bake was accepted");
        let whole = fs::read(&path).unwrap();
        fs::write(&path, &whole[..whole.len() - ALIGN]).unwrap();
        assert!(load(&path, 5, 1).is_err(), "a bake cut short was accepted");
        fs::remove_dir_all(&dir).unwrap();
    }
}
