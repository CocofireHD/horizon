//! Deterministic retained-heap bench for `PoiSnapshot` (#24426): live allocator bytes held by
//! a snapshot built from synthetic custom types at several scales, so packing changes can be
//! measured against the identical shapes. Query behaviour is spot-checked against the same
//! states the snapshot was built from.
use horizon_world::chunk::BlockState;
use horizon_world::poi::{PoiIdentity, PoiSnapshot};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

struct Counting;
static ON: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicI64 = AtomicI64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ON.load(Ordering::Relaxed) {
            LIVE.fetch_add(layout.size() as i64, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Ordering::Relaxed) {
            LIVE.fetch_add(-(layout.size() as i64), Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn live() -> i64 {
    LIVE.load(Ordering::Relaxed)
}

/// `states_total` custom states over `types` POI types, each state a modded block
/// name with two properties (the usual modded-block shape). Deterministic.
fn fixture(types: usize, states_total: usize) -> Vec<(String, Vec<BlockState>)> {
    let mut out = Vec::with_capacity(types);
    for t in 0..types {
        let count = states_total / types + usize::from(t < states_total % types);
        let mut states = Vec::with_capacity(count);
        for s in 0..count {
            let mut properties = BTreeMap::new();
            properties.insert(
                "facing".to_string(),
                if s % 4 == 0 {
                    "north".to_string()
                } else {
                    "south".to_string()
                },
            );
            properties.insert("level".to_string(), ((s % 16) + 1).to_string());
            states.push(BlockState {
                name: format!("some_mod:block_{t}_{}", s % 13),
                properties: properties.into(),
            });
        }
        out.push((format!("some_mod:poi_{t}"), states));
    }
    out
}

fn main() {
    ON.store(true, Ordering::Relaxed);
    let base = live();
    for (types, states) in [(10usize, 1_000usize), (50, 10_000), (100, 50_000)] {
        let input = fixture(types, states);
        let snapshot = PoiSnapshot::prepare(input).expect("fixture prepares");
        let retained = live() - base;
        // The first fixture state, rebuilt to probe the snapshot (after measuring).
        let mut properties = BTreeMap::new();
        properties.insert("facing".to_string(), "north".to_string());
        properties.insert("level".to_string(), "1".to_string());
        let probe = BlockState {
            name: "some_mod:block_0_0".to_string(),
            properties: properties.into(),
        };
        let found = snapshot.custom(&probe);
        assert!(found.is_some(), "fixture state resolves");
        println!(
            "types={types} states={states} retained_bytes={retained} per_state={:.1} probe={found:?}",
            retained as f64 / states as f64
        );
        drop(snapshot);
        drop(probe);
        assert!(
            live() - base <= 4096,
            "snapshot drop releases everything it retained (slack for stdio buffers)"
        );
    }
    let _ = PoiIdentity::Custom(0);
}
