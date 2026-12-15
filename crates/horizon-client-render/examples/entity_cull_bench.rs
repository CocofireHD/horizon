//! Deterministic entity-cull query bench (#24180): a fixed-seed mixed
//! entity set (boxes in a shell around the camera frustum), queried with
//! `intersects` / `intersects_sphere` / `contains` / `contains_point`.
//! The visible-set hash printed must stay identical base vs branch.
//!
//! `cargo run --release -p horizon-client-render --example entity_cull_bench
//!   -- [--repeats N] [--seed S] [--entities N]`
use glam::Vec3;
use horizon_client_render::gfx::Frustum;
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn main() {
    let mut repeats = 7usize;
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut entities = 4096usize;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--repeats" => {
                repeats = args
                    .next()
                    .expect("--repeats N")
                    .parse()
                    .expect("--repeats N")
            }
            "--seed" => seed = args.next().expect("--seed S").parse().expect("--seed S"),
            "--entities" => {
                entities = args
                    .next()
                    .expect("--entities N")
                    .parse()
                    .expect("--entities N")
            }
            other => panic!("unknown argument {other}"),
        }
    }
    let frustum = Frustum::boxed(
        Vec3::new(-120.0, -80.0, -120.0),
        Vec3::new(120.0, 90.0, 120.0),
    );
    let mut rng = Rng(seed);
    let mut boxes: Vec<(Vec3, Vec3)> = Vec::with_capacity(entities);
    for _ in 0..entities {
        // Random direction, radius biased far so most entities are culled.
        let mut d = Vec3::new(
            rng.unit() * 2.0 - 1.0,
            rng.unit() * 2.0 - 1.0,
            rng.unit() * 2.0 - 1.0,
        );
        if d.length_squared() < 1e-6 {
            d = Vec3::X;
        }
        let r = 20.0 + 300.0 * rng.unit() * rng.unit();
        let c = d.normalize() * r;
        let s = 0.15 + rng.unit() * 2.85;
        let half = Vec3::splat(s * 0.5);
        boxes.push((c - half, c + half));
    }
    let query = |hash: &mut u64| {
        for (min, max) in &boxes {
            let inside = frustum.intersects(*min, *max);
            let center = (*min + *max) * 0.5;
            let sphere = frustum.intersects_sphere(center, (*max - *min).x * 0.5);
            let contained = frustum.contains(*min, *max);
            let point = frustum.contains_point(center);
            let mut mix = |v: bool| {
                *hash = (*hash ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
            };
            mix(inside);
            mix(sphere);
            mix(contained);
            mix(point);
        }
    };
    let mut hash = 0xcbf2_9ce4_8425_u64 ^ seed;
    query(&mut hash);
    let mut again = 0xcbf2_9ce4_8425_u64 ^ seed;
    query(&mut again);
    assert_eq!(hash, again, "visible-set hash is not deterministic");
    println!("visible_hash={hash:016x} entities={entities}");
    let mut times: Vec<f64> = Vec::new();
    for _ in 0..repeats {
        let mut h = 0xcbf2_9ce4_8425_u64 ^ seed;
        let start = Instant::now();
        query(&mut h);
        assert_eq!(h, hash);
        times.push(start.elapsed().as_nanos() as f64);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let median = times[times.len() / 2];
    println!(
        "cull_queries: median_ns={median:.0} ns_per_entity={:.1}",
        median / entities as f64
    );
}
