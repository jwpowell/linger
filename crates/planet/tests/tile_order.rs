//! M1 done-when: "The same seed gives the same planet bit for bit on two machines, whatever order
//! tiles were asked for." The pinned `tiles` digest in pinned.rs covers runs at different times;
//! this test covers the order. The same tile set is built four ways: in id
//! order, in reverse with another planet's tiles interleaved, shuffled on eight threads sharing one
//! planet, and finest level first on a planet generated again. Every tile must give the same bits
//! every time (I1, P4).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use linger_planet::Global;
use linger_planet::det;
use linger_planet::tile::{self, TileId};

type Digests = BTreeMap<TileId, u64>;

fn in_order(g: &Global, ids: &[TileId]) -> Digests {
    ids.iter().map(|&id| (id, tile::digest(g, id))).collect()
}

/// Reverse order, with a tile of a different planet built before each one.
fn reversed_interleaved(g: &Global, other: &Global, ids: &[TileId]) -> Digests {
    let mut d = Digests::new();
    for &id in ids.iter().rev() {
        tile::digest(other, id);
        d.insert(id, tile::digest(g, id));
    }
    d
}

/// Shuffled, taken by whichever of eight threads asks next.
fn threaded_shuffled(g: Arc<Global>, ids: &[TileId]) -> Digests {
    let mut order: Vec<TileId> = ids.to_vec();
    order.sort_by_key(|id| det::mix(id.key() ^ 0x5EED));
    let order = Arc::new(order);
    let next = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (g, order, next) = (g.clone(), order.clone(), next.clone());
            std::thread::spawn(move || {
                let mut out = Vec::new();
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&id) = order.get(k) else { break };
                    out.push((id, tile::digest(&g, id)));
                }
                out
            })
        })
        .collect();
    handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
}

/// Finest level first: children are built before the parents they average to.
fn finest_first(g: &Global, ids: &[TileId]) -> Digests {
    let mut order: Vec<TileId> = ids.to_vec();
    order.sort_by_key(|id| (std::cmp::Reverse(id.level), id.y, id.x, id.face));
    in_order(g, &order)
}

// A test for each seed, so they run side by side.
#[test]
fn seed_1_tiles_are_the_same_whatever_order_they_are_asked_for() {
    same_in_any_order(1);
}

#[test]
fn seed_2_tiles_are_the_same_whatever_order_they_are_asked_for() {
    same_in_any_order(2);
}

fn same_in_any_order(seed: u64) {
    let g = Global::generate(seed);
    let ids = tile::sample_set(seed);
    assert!(ids.len() >= 390, "{}", ids.len());
    let reference = in_order(&g, &ids);
    let other = Global::generate(seed + 1000);
    let runs = [
        ("reversed, interleaved", reversed_interleaved(&g, &other, &ids)),
        ("8 threads, shuffled", threaded_shuffled(Arc::new(Global::generate(seed)), &ids)),
        ("finest first, planet generated again", finest_first(&Global::generate(seed), &ids)),
    ];
    for (name, run) in runs {
        assert_eq!(run.len(), reference.len(), "{name}");
        let differ: Vec<_> = reference.iter().filter(|(id, d)| run.get(id) != Some(d)).map(|(id, _)| id).collect();
        assert!(differ.is_empty(), "seed {seed}, {name}: {} tiles differ, first {:?}", differ.len(), differ[0]);
        assert_eq!(tile::set_digest(&run), tile::set_digest(&reference), "{name}");
    }
}
