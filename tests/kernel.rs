//! The batched kernel against the one-orbit-at-a-time kernel it replaces: same bits, or it is a bug.

use julienne::recipe::{Family, Look, Recipe, View};
use julienne::render::{C, critical_orbit, render, render_map, render_scalar};

fn recipe(n: u32, c: [f64; 2], center: [f64; 2], height: f64, angle: f64, max_iter: u32) -> Recipe {
    Recipe {
        family: Family::Poly { n },
        c,
        view: View { center, height, angle },
        max_iter,
        look: Look::default(),
    }
}

/// Every polynomial degree, whole views and deep crops, with and without the derivative: the
/// integer counts, the smooth counts and the distance estimates are bit-identical. Widths that are
/// not a multiple of the eight lanes, and frames smaller than eight pixels, are in on purpose.
#[test]
fn batched_equals_scalar_bit_for_bit() {
    let mut pixels = 0;
    for n in 2..=8 {
        for (c, center, height, angle, max_iter) in [
            ([-0.8, 0.156], [0.0, 0.0], 2.4, 0.0, 300),
            ([-0.123, 0.745], [0.31, -0.2], 0.07, 37.5, 700),
            ([0.0, 0.0], [0.0, 0.0], 2.5, 0.0, 64),
            ([0.4, 0.21], [0.9, 0.9], 1e-9, 90.0, 400),
            ([3.0, 3.0], [0.0, 0.0], 9.0, 0.0, 50),
        ] {
            let r = recipe(n, c, center, height, angle, max_iter);
            for (w, h) in [(203, 131), (64, 40), (5, 3), (1, 1)] {
                for de in [false, true] {
                    let (a, b) = (render(&r, w, h, de), render_scalar(&r, w, h, de));
                    assert_eq!(a.n, b.n, "counts: n = {n}, c = {c:?}, {w}x{h}, de = {de}");
                    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                    assert_eq!(
                        bits(&a.mu),
                        bits(&b.mu),
                        "smooth counts: n = {n}, c = {c:?}, {w}x{h}, de = {de}"
                    );
                    assert_eq!(bits(&a.de), bits(&b.de), "distance: n = {n}, c = {c:?}, {w}x{h}, de = {de}");
                    pixels += w * h;
                }
            }
        }
    }
    eprintln!("batched == scalar on {pixels} pixels");
}

/// The parameter plane goes through the batched kernel too (each lane with its own c): every
/// pixel must equal the critical orbit computed on its own.
#[test]
fn batched_map_equals_critical_orbits() {
    for n in 2..=6 {
        let view = View { center: [-0.3, 0.1], height: 2.9, angle: 0.0 };
        let (w, h) = (131, 77);
        let map = render_map(Family::Poly { n }, &view, 200, w, h);
        let g = julienne::render::Grid::new(&view, w, h);
        for k in 0..w * h {
            let c: C = g.at((k % w) as f64 + 0.5, (k / w) as f64 + 0.5);
            assert_eq!(map.n[k], critical_orbit(Family::Poly { n }, c, 200).n, "n = {n}, pixel {k}");
        }
    }
}

/// A count of `max_iter` always means unresolved. Newton from 0.7 + 0.4i settles on its sixth
/// step: with seven steps allowed that is a count of 6 and a root; with six allowed it is not told
/// from an orbit that never settles (it used to come back with a count of 6 and a smooth count of
/// 5.84, which the painter then took for the filled set while the score took it for a root).
#[test]
fn newton_settling_on_the_last_step_is_unresolved() {
    use julienne::render::iterate;
    let (f, c, z0) = (Family::Newton { n: 3 }, C(1.0, 0.0), C(0.7, 0.4));
    let seven = iterate(f, c, z0, 7, false);
    assert_eq!(seven.n, 6);
    assert!(seven.mu > 5.0 && seven.mu < 6.0, "smooth count {}", seven.mu);
    let six = iterate(f, c, z0, 6, false);
    assert_eq!((six.n, six.mu, six.aux), (6, 6.0, 0));
}
