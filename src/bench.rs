//! Measured speed. Nothing here is a claim until `julienne bench` prints it on a named machine.

use crate::recipe::Recipe;
use crate::render::{Field, render, render_scalar};
use std::time::Instant;

/// The frame every kernel number is measured on: Douady's rabbit, whose inside costs the full
/// iteration budget and whose outside costs a handful, like most frames worth keeping.
pub fn rabbit() -> Recipe {
    let mut r = Recipe::quadratic(-0.123, 0.745);
    r.max_iter = 1000;
    r
}

/// Applications of the map that a field took.
pub fn iterations(f: &Field) -> u64 {
    f.n.iter().map(|&n| n as u64).sum()
}

/// Fastest of `repeats` runs: the machine may be busy, and the minimum is the least-disturbed run.
pub fn fastest<T>(repeats: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best: Option<(f64, T)> = None;
    for _ in 0..repeats {
        let t = Instant::now();
        let v = f();
        let dt = t.elapsed().as_secs_f64();
        if best.as_ref().is_none_or(|b| dt < b.0) {
            best = Some((dt, v));
        }
    }
    best.expect("repeats > 0")
}

/// Pixel-iterations per second of the rabbit at 1600 x 1034, one orbit at a time (`scalar`) or
/// batched, with or without the derivative that the distance estimate needs.
pub fn kernel(scalar: bool, de: bool, repeats: usize) -> f64 {
    let r = rabbit();
    let (dt, f) =
        fastest(
            repeats,
            || if scalar { render_scalar(&r, 1600, 1034, de) } else { render(&r, 1600, 1034, de) },
        );
    iterations(&f) as f64 / dt
}

/// Run `f` on a pool of one thread.
pub fn single_thread<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("a one-thread pool").install(f)
}
