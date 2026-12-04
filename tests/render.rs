//! Analytic oracles for the renderer: facts about Julia sets that are known without a computer, checked
//! against `render` and `iterate`.
//!
//! Every test prints what it measures (`cargo test --release --test render -- --nocapture`), and every
//! numeric limit sits about 1.5x above the value measured when the test was written; that value is in
//! the comment next to the limit. Where floating point makes a fact exact, the test asks for equality.

use julienne::recipe::{Family, Look, Recipe, View};
use julienne::render::{C, Field, Grid, critical_orbit, iterate, render};
use std::f64::consts::{PI, TAU};

/// A c with no symmetry of its own.
const GENERIC: [f64; 2] = [-0.8, 0.156];

fn recipe(family: Family, c: [f64; 2], height: f64, max_iter: u32) -> Recipe {
    Recipe {
        family,
        c,
        view: View { center: [0.0, 0.0], height, angle: 0.0 },
        max_iter,
        look: Look::default(),
    }
}

fn fixtures() -> Vec<Recipe> {
    let text = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/recipes.json"));
    let all: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    all.iter().map(|v| Recipe::from_json(&v.to_string()).unwrap()).collect()
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// Bit for bit, so that a NaN or a signed zero cannot hide a difference.
fn same_field(a: &Field, b: &Field) -> bool {
    (a.w, a.h, a.max_iter) == (b.w, b.h, b.max_iter)
        && a.n == b.n
        && a.aux == b.aux
        && bits(&a.mu) == bits(&b.mu)
        && bits(&a.de) == bits(&b.de)
}

/// How many pixels `k` of `a` differ from pixel `to(k)` of `b`, in (n, mu, de); mu and de bit for bit.
fn differ(a: &Field, b: &Field, to: impl Fn(usize) -> usize) -> [usize; 3] {
    let mut d = [0; 3];
    for k in 0..a.n.len() {
        let q = to(k);
        d[0] += (a.n[k] != b.n[q]) as usize;
        d[1] += (a.mu[k].to_bits() != b.mu[q].to_bits()) as usize;
        d[2] += (a.de[k].to_bits() != b.de[q].to_bits()) as usize;
    }
    d
}

/// splitmix64, as a uniform double in [0, 1).
fn uniform(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// `count` points uniform in the disc |z| < radius.
fn disc(seed: u64, count: usize, radius: f64) -> Vec<C> {
    let mut s = seed;
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let (x, y) = (2.0 * uniform(&mut s) - 1.0, 2.0 * uniform(&mut s) - 1.0);
        if x * x + y * y < 1.0 {
            out.push(C(x * radius, y * radius));
        }
    }
    out
}

/// exp(2 pi i / order) from square roots alone: IEEE rounds a square root correctly and promises
/// nothing for a cosine, so with these the rotated points, and the tallies in `rotation_general`, are
/// the same on every machine.
fn root_of_unity(order: u32) -> C {
    match order {
        2 => C(-1.0, 0.0),
        3 => C(-0.5, 3f64.sqrt() / 2.0),
        4 => C(0.0, 1.0),
        5 => C((5f64.sqrt() - 1.0) / 4.0, (10.0 + 2.0 * 5f64.sqrt()).sqrt() / 4.0),
        6 => C(0.5, 3f64.sqrt() / 2.0),
        _ => unreachable!("no closed form written down for order {order}"),
    }
}

/// Of `points`, how many change their count under z -> w z, and the smallest count among those.
fn disagree(family: Family, c: C, w: C, points: &[C], max_iter: u32) -> (usize, u32) {
    let n = |z: C| iterate(family, c, z, max_iter, false).n;
    let mut out = (0, u32::MAX);
    for z in points {
        let (a, b) = (n(*z), n(C(w.0 * z.0 - w.1 * z.1, w.0 * z.1 + w.1 * z.0)));
        if a != b {
            out = (out.0 + 1, out.1.min(a.min(b)));
        }
    }
    out
}

/// FNV-1a, 64 bits, over the counts as little-endian u32.
fn fnv1a(n: &[u32]) -> u64 {
    n.iter()
        .flat_map(|v| v.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// The number of 4-connected components of the true pixels of a mask `w` pixels wide.
fn components(mask: &[bool], w: usize) -> usize {
    let mut seen = vec![false; mask.len()];
    let mut stack = Vec::new();
    let mut count = 0;
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        count += 1;
        seen[start] = true;
        stack.push(start);
        while let Some(k) = stack.pop() {
            let mut visit = |q: usize| {
                if mask[q] && !seen[q] {
                    seen[q] = true;
                    stack.push(q);
                }
            };
            if k % w > 0 {
                visit(k - 1);
            }
            if k % w + 1 < w {
                visit(k + 1);
            }
            if k >= w {
                visit(k - w);
            }
            if k + w < mask.len() {
                visit(k + w);
            }
        }
    }
    count
}

/// The filled Julia set of z^n + 0 is the closed unit disc, for every n.
#[test]
fn unit_disc() {
    const W: usize = 1000;
    let step = 2.5 / W as f64;
    // Which pixel centres are inside the unit circle, in integers: the centre of pixel (i, j) is
    // (2i + 1 - W, W - 2j - 1) * step / 2, so it is inside when a^2 + b^2 < (2 / step)^2 = 800^2. None
    // is on the circle (a and b are odd, so a^2 + b^2 = 2 mod 8), and the nearest miss it by 1.5e-6,
    // which z -> z^n turns into an escape or a collapse within 25 steps. So the mask is known exactly.
    let in_disc = |k: usize| {
        let (a, b) = (2 * (k % W) as i64 + 1 - W as i64, W as i64 - 2 * (k / W) as i64 - 1);
        a * a + b * b < 800 * 800
    };
    for n in 2..=6 {
        let f = render(&recipe(Family::Poly { n }, [0.0, 0.0], 2.5, 200), W, W, false);
        let wrong = (0..W * W).filter(|&k| f.inside(k) != in_disc(k)).count();
        let inside = (0..W * W).filter(|&k| f.inside(k)).count();
        let err = (inside as f64 * step * step / PI - 1.0).abs();
        eprintln!("unit disc, n = {n}: {inside} pixels inside, {wrong} wrong, |area / pi - 1| = {err:.3e}");
        assert_eq!(wrong, 0, "n = {n}"); // measured 0: the mask is the lattice disc, pixel for pixel
        assert!(err < 8.5e-6, "n = {n}: {err:e}"); // measured 5.619e-6 (502652 pixels), every n
    }
}

/// For even n, z -> -z commutes with z^n + c exactly in floating point (negation is exact), so a
/// centred, unrotated picture is bit-identical to itself turned by half a turn; for n = 4 the same
/// holds for the quarter turn z -> iz, which only swaps and negates the two parts.
#[test]
fn rotation_exact_for_even_n() {
    let (w, h) = (300, 200);
    for n in [2, 4, 6] {
        let f = render(&recipe(Family::Poly { n }, GENERIC, 3.0, 300), w, h, true);
        let mut distinct = f.n.clone();
        distinct.sort_unstable();
        distinct.dedup();
        // pixel (W-1-i, H-1-j) is index W*H-1-k
        let d = differ(&f, &f, |k| w * h - 1 - k);
        eprintln!(
            "half turn, n = {n}: (n, mu, de) differ at {d:?} pixels; {} distinct counts",
            distinct.len()
        );
        assert!(distinct.len() >= 54, "n = {n}: a flat picture proves nothing"); // measured 295, 54, 261
        assert_eq!(d, [0, 0, 0], "n = {n}"); // measured [0, 0, 0]
    }
    // the quarter turn takes pixel (i, j) of a square frame to (j, W-1-i)
    let w = 240;
    let f = render(&recipe(Family::Poly { n: 4 }, GENERIC, 3.0, 300), w, w, true);
    let d = differ(&f, &f, |k| (w - 1 - k % w) * w + k / w);
    eprintln!("quarter turn, n = 4: (n, mu, de) differ at {d:?} pixels");
    assert_eq!(d, [0, 0, 0]); // measured [0, 0, 0]
}

/// z^n + c commutes with the rotation by a turn / n, z^n + c/z^m with a turn / (n + m), relaxed Newton
/// for z^n - 1 with a turn / n: z and w z have the same count, until rounding gets a say.
#[test]
fn rotation_general() {
    let points = disc(3, 20_000, 1.5);
    // (map, c, order of its rotation, points allowed to disagree). w z is rounded (except for orders 2
    // and 4, where it is exact), and a point that takes long enough to resolve amplifies that rounding
    // until its count changes. The tallies are the same on every machine: see `root_of_unity`.
    let cases = [
        (Family::Poly { n: 2 }, GENERIC, 2, 0), // measured 0 of 20,000
        (Family::Poly { n: 3 }, GENERIC, 3, 0), // measured 0
        (Family::Poly { n: 4 }, GENERIC, 4, 0), // measured 0
        (Family::Poly { n: 5 }, GENERIC, 5, 0), // measured 0
        (Family::Poly { n: 6 }, GENERIC, 6, 9), // measured 6: 99.970% agree
        (Family::Rational { n: 2, m: 2 }, [-0.06, 0.02], 4, 0), // measured 0
        (Family::Rational { n: 3, m: 2 }, [0.05, -0.11], 5, 0), // measured 0
        (Family::Rational { n: 2, m: 1 }, [-0.06, 0.02], 3, 1820), // measured 1213: 93.935% agree
        (Family::Newton { n: 3 }, [1.0, 0.3], 3, 0), // measured 0
        (Family::Newton { n: 5 }, [1.4, -0.5], 5, 5), // measured 3: 99.985% agree
    ];
    for (family, c, order, allowed) in cases {
        assert_eq!(family.free_rotation(), order);
        let (bad, earliest) = disagree(family, C(c[0], c[1]), root_of_unity(order), &points, 300);
        eprintln!(
            "rotation, {} by a turn / {order}: {bad} of {} disagree ({:.3}% agree), none below count {}",
            family.name(),
            points.len(),
            100.0 - 100.0 * bad as f64 / points.len() as f64,
            if bad > 0 { earliest.to_string() } else { "300".into() }
        );
        assert!(bad <= allowed, "{}: {bad} disagree", family.name());
        // rounding needs time to grow: a point that resolves quickly must agree
        assert!(earliest >= 40, "{}: disagreement at count {earliest}", family.name()); // measured 61 (z^2+c/z), 116, 172
    }
    // and a rotation the map does not have must show: z^3 + c under the half turn
    let (bad, _) = disagree(Family::Poly { n: 3 }, C(GENERIC[0], GENERIC[1]), C(-1.0, 0.0), &points, 300);
    eprintln!("rotation, control: z^3+c by half a turn: {bad} of {} disagree", points.len());
    assert!(bad >= 7700, "{bad}"); // measured 11592 (58%)
}

/// When c^(n-1) is real the set has a mirror line too: the real axis for n = 2 with real c, the
/// imaginary axis for n = 3 with imaginary c (z -> -conj z). Both maps are exact in floating point.
#[test]
fn mirror_symmetry() {
    let (w, h) = (300, 200);
    let rows = |k: usize| (h - 1 - k / w) * w + k % w; // row j <-> row H-1-j
    let columns = |k: usize| (k / w) * w + (w - 1 - k % w); // column i <-> column W-1-i
    let picture = |n: u32, c: [f64; 2]| render(&recipe(Family::Poly { n }, c, 3.0, 300), w, h, true);

    let f = picture(2, [-1.1, 0.0]);
    eprintln!("mirror, z^2 - 1.1, rows: (n, mu, de) differ at {:?} pixels", differ(&f, &f, rows));
    assert_eq!(differ(&f, &f, rows), [0, 0, 0]); // measured [0, 0, 0]

    let f = picture(3, [0.0, 0.6]);
    eprintln!("mirror, z^3 + 0.6i, columns: (n, mu, de) differ at {:?} pixels", differ(&f, &f, columns));
    assert_eq!(differ(&f, &f, columns), [0, 0, 0]); // measured [0, 0, 0]
    // its rows are not mirrored: c is not real
    eprintln!("mirror, z^3 + 0.6i, rows (control): {:?} of {}", differ(&f, &f, rows), w * h);
    assert!(differ(&f, &f, rows)[0] >= 10_700); // measured 16124 of 60000 counts (27%)

    // and a generic c has no mirror line at all
    let f = picture(2, GENERIC);
    eprintln!("mirror, generic c, rows (control): {:?} of {}", differ(&f, &f, rows), w * h);
    assert!(differ(&f, &f, rows)[0] >= 15_400); // measured 23128 of 60000 counts (39%)
}

/// The Julia set of z^2 - 2 is the segment [-2, 2] (z = w + 1/w carries w -> w^2 on the unit circle to it).
#[test]
fn c_minus_two_is_a_segment() {
    let (family, c, max_iter) = (Family::Poly { n: 2 }, C(-2.0, 0.0), 2000);
    // On the segment nothing escapes, and rounding cannot change that. For |x| <= 2 the rounded x*x is
    // in [0, 4] (rounding is monotone, and 0 and 4 are doubles), so the rounded x*x - 2 is in [-2, 2]
    // for the same reason; the imaginary part is x*0 + 0*x + 0 = 0. So the orbit stays in [-2, 2].
    for k in 0..=4000 {
        let x = (k as f64 - 2000.0) / 1000.0;
        let s = iterate(family, c, C(x, 0.0), max_iter, true);
        assert_eq!((s.n, s.de), (max_iter, 0.0), "x = {x}");
    }
    // Off the segment everything escapes, and the estimate brackets the distance, which is known exactly.
    let (mut lo, mut hi, mut slowest, mut count) = (f64::INFINITY, 0f64, 0, 0);
    for jy in 0..=200 {
        for ix in 0..=500 {
            let (x, y) = ((ix as f64 - 250.0) / 100.0, (jy as f64 - 100.0) / 100.0);
            let d = if x.abs() <= 2.0 { y.abs() } else { (x.abs() - 2.0).hypot(y) };
            if d < 0.01 {
                continue;
            }
            let s = iterate(family, c, C(x, y), max_iter, true);
            let ratio = s.de as f64 / d;
            (lo, hi, slowest, count) = (lo.min(ratio), hi.max(ratio), slowest.max(s.n), count + 1);
        }
    }
    eprintln!(
        "segment: {count} points off it, slowest escape {slowest} steps, de / distance in [{lo:.7}, {hi:.7}]"
    );
    assert_eq!(count, 100_298);
    assert_eq!(slowest, 11); // measured 11, of a budget of 2000: integer arithmetic, the same everywhere
    // Theory (Koebe's quarter theorem): near a connected set, distance / 2 <= de <= 2 distance, a factor
    // of 4 end to end, and the tip of a segment is the extreme case, de -> 2 distance. Further out the
    // upper end drifts up (de ~ |z| ln|z| far away). In closed form de = ln|w| |w - 1/w| here, which is
    // the distance next to the middle of the segment and 3 ln 2 = 2.07944 times it at z = 2.5 (w = 2),
    // the two ends of what this box can show. The escape radius 256 leaves a few 1e-5 on top.
    assert!(lo > 1.0 - 2.4e-5, "{lo}"); // measured 0.9999845 = 1 - 1.55e-5, at (-0.78, -0.01)
    assert!(hi < 3.0 * 2f64.ln() * (1.0 + 5.0e-5), "{hi}"); // measured 2.0795107 = 3 ln 2 (1 + 3.33e-5), at (-2.5, 0)
}

/// For c = 0 the distance estimate is |z| ln|z| in closed form for every degree, and the distance is |z| - 1.
#[test]
fn distance_estimate_for_c_zero() {
    let mut s = 6;
    let point = |r: f64, turn: f64| C(r * (TAU * turn).cos(), r * (TAU * turn).sin());
    for n in [2, 5] {
        let sample = |z: C| iterate(Family::Poly { n }, C(0.0, 0.0), z, 200, true);
        let mut worst = 0f64;
        for _ in 0..20_000 {
            let z = point(1.001 + 1.999 * uniform(&mut s), uniform(&mut s));
            let r = z.0.hypot(z.1);
            worst = worst.max((sample(z).de as f64 / (r * r.ln()) - 1.0).abs());
        }
        let (mut lo, mut hi) = (f64::INFINITY, 0f64);
        for _ in 0..20_000 {
            let z = point(1.1 - 0.1 * uniform(&mut s), uniform(&mut s));
            let ratio = sample(z).de as f64 / (z.0.hypot(z.1) - 1.0);
            (lo, hi) = (lo.min(ratio), hi.max(ratio));
        }
        let mut bad = 0;
        for _ in 0..20_000 {
            let got = sample(point(uniform(&mut s), uniform(&mut s)));
            bad += (got.de != 0.0 || got.n != 200) as usize;
        }
        eprintln!(
            "de for c = 0, n = {n}: worst |de / (r ln r) - 1| = {worst:.3e}; \
             de / (r - 1) in [{lo:.9}, {hi:.9}]; {bad} points inside with de != 0"
        );
        // de is stored as f32, whose rounding is at most 2^-24 = 5.96e-8: that is all the error there is
        assert!(worst < 9e-8, "n = {n}: {worst:e}"); // measured 5.876e-8 (n = 2), 5.907e-8 (n = 5)
        // r ln r / (r - 1) rises from 1 at the circle to 1.04841198 at r = 1.1
        assert!(lo >= 1.0, "n = {n}: {lo}"); // measured 1.000000914, 1.000001022 (closest point 1.9e-6 out)
        assert!(hi < 1.048_412_1, "n = {n}: {hi}"); // measured 1.048411896, 1.048411658
        assert_eq!(bad, 0, "n = {n}"); // measured 0
    }
}

/// A Julia set is connected exactly when the critical orbit stays bounded (Fatou, Julia), read off the
/// level sets L_k = {count >= k}: neighbourhoods of the filled set, each bounded by an equipotential.
#[test]
fn connected_iff_critical_orbit_bounded() {
    // the counter first: blobs that touch only at a corner are two, an L is one, nothing is none
    assert_eq!(components(&[true, false, false, true], 2), 2);
    assert_eq!(components(&[true, false, true, true], 2), 1);
    assert_eq!(components(&[false; 4], 2), 0);

    // The count is the number of steps before |z| > 256 is first seen. So L_k is where the first k - 1
    // iterates stay in that disc, L_k is the preimage of L_(k-1), and 0 is in L_k exactly when
    // k <= n_c, the count of the critical point. The preimage of a disc under z^2 + c is one disc if
    // the disc holds the critical value c and two discs if not. Theory, then: L_k is one piece for
    // k <= n_c and 2^(k - n_c) pieces after; a bounded critical orbit (n_c infinite) never splits.
    //
    // L_1..L_3 fill the frame and L_4 can cross it; they count as the one piece they are. From L_5 on
    // every level lies strictly inside the frame (asserted), so no piece is cut by it.
    const W: usize = 1200;
    const BUDGET: u32 = 100_000;
    let family = Family::Poly { n: 2 };
    let pieces = |c: [f64; 2], top: u32| -> Vec<usize> {
        let f = render(&recipe(family, c, 4.4, top + 1), W, W, false);
        let level = |k: u32| {
            let mask: Vec<bool> = f.n.iter().map(|&n| n >= k).collect();
            let edge = (0..W).any(|i| mask[i] || mask[(W - 1) * W + i] || mask[i * W] || mask[i * W + W - 1]);
            assert!(k < 5 || !edge, "c = {c:?}: L_{k} reaches the edge of the frame");
            components(&mask, W)
        };
        (1..=top).map(level).collect()
    };
    // Bounded: 0 is fixed, -1 has period 2, -0.123 + 0.745i is the rabbit, and the orbit of i is
    // 0, i, -1 + i, -i, -1 + i, ... exactly in floating point. One piece at every level a pixel can
    // resolve: at 1200 pixels that is k <= 12 for all four (the dendrite of c = i falls into 3 pixel
    // pieces at k = 13, where its neighbourhood is thinner than a pixel; at 600 pixels, into 5 at k = 12).
    for c in [[0.0, 0.0], [-1.0, 0.0], [-0.123, 0.745], [0.0, 1.0]] {
        assert_eq!(critical_orbit(family, C(c[0], c[1]), BUDGET).n, BUDGET, "c = {c:?}");
        let found = pieces(c, 12);
        eprintln!("connected, c = {c:?}: critical orbit bounded; pieces of L_1..L_12: {found:?}");
        assert_eq!(found, [1; 12], "c = {c:?}"); // measured all 1
    }
    // Escaping, with the measured n_c. For the first three the split is where theory puts it, and so
    // is each doubling after it: 1 piece up to L_(n_c), then exactly 2, 4, 8, 16. For -0.8 + 0.156i the
    // split is at level 256, a neighbourhood far thinner than any pixel: all that can be shown is that
    // nothing splits early (one piece for k <= 12; pixels start to lose it at k = 16).
    for (c, n_c) in [([1.0, 0.0], 5), ([0.3, 0.0], 15), ([0.5, 0.5], 8), ([-0.8, 0.156], 255)] {
        assert_eq!(critical_orbit(family, C(c[0], c[1]), BUDGET).n, n_c, "c = {c:?}");
        let found = pieces(c, if n_c <= 15 { n_c + 4 } else { 12 });
        let theory: Vec<usize> = (1..=found.len() as u32).map(|k| 1 << k.saturating_sub(n_c)).collect();
        eprintln!("connected, c = {c:?}: critical orbit escapes at n_c = {n_c}; pieces of L_1..: {found:?}");
        assert_eq!(found, theory, "c = {c:?}"); // measured equal, also at 600 and 2400 pixels
    }
}

/// The smooth count has no steps in it: for c = 0, n = 2 it is 1 + log2(ln 256 / ln|z|).
#[test]
fn smooth_count() {
    // `escaped` computes mu = n + 1 - log2(ln|z_n| / ln 256). For c = 0, |z_n| = |z|^(2^n), and the n cancels.
    let closed = |r: f64| 1.0 + (256f64.ln() / r.ln()).log2();
    let r = recipe(Family::Poly { n: 2 }, [0.0, 0.0], 6.0, 200);
    let (w, h) = (400, 400);
    let f = render(&r, w, h, false);
    let g = Grid::new(&r.view, w, h);
    let (mut worst, mut lo, mut hi, mut top) = (0f64, f64::INFINITY, f64::NEG_INFINITY, 0);
    for k in (0..w * h).filter(|&k| !f.inside(k)) {
        let z = g.at((k % w) as f64 + 0.5, (k / w) as f64 + 0.5);
        worst = worst.max((f.mu[k] as f64 - closed(z.0.hypot(z.1))).abs());
        let frac = f.mu[k] as f64 - f.n[k] as f64;
        (lo, hi, top) = (lo.min(frac), hi.max(frac), top.max(f.n[k]));
    }
    eprintln!(
        "smooth count: worst |mu - closed form| = {worst:.3e}, counts up to {top}; mu - n in [{lo:.6}, {hi:.6}]"
    );
    assert!(worst < 7e-7, "{worst:e}"); // measured 4.666e-7, half an f32 step at mu = 15
    // n <= mu < n + 1: the count is the floor of the smooth count on every pixel of this frame
    assert!(lo >= 0.0 && hi < 1.0, "[{lo}, {hi}]"); // measured [0.000091, 0.999975]

    // Across each integer step: the count drops from k + 1 to k as |z| passes 256^(1 / 2^k), and mu does not notice.
    let (mut jump, mut on_the_step) = (0f64, 0);
    for k in 1..=12u32 {
        let edge = (256f64.ln() / 2f64.powi(k as i32)).exp();
        let at = |r: f64| {
            iterate(Family::Poly { n: 2 }, C(0.0, 0.0), C(r * 0.7f64.cos(), r * 0.7f64.sin()), 200, false)
        };
        let (a, b) = (at(edge * (1.0 - 1e-9)), at(edge * (1.0 + 1e-9)));
        assert_eq!((a.n, b.n), (k + 1, k));
        jump = jump.max((a.mu as f64 - b.mu as f64).abs());
        // mu < n + 1 analytically, but 1e-9 short of the step f32 rounds it up to n + 1: so n <= mu <= n + 1
        // is what holds as implemented, and floor(mu) = n only away from the steps
        for s in [a, b] {
            assert!(s.n as f32 <= s.mu && s.mu <= (s.n + 1) as f32, "n = {}, mu = {}", s.n, s.mu);
        }
        on_the_step += (b.mu == (b.n + 1) as f32) as usize;
    }
    eprintln!(
        "smooth count: largest |mu jump| across a step = {jump:.3e}; mu == n + 1 just outside {on_the_step} of 12 steps"
    );
    assert!(jump < 2.9e-6, "{jump:e}"); // measured 1.907e-6: two f32 steps at mu = 13, where 2e-9 in r moves mu by 2.1e-6
}

/// A recipe is the whole input: the same field and the same bytes every time, on one thread or many.
#[test]
fn determinism() {
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let mut kinds = Vec::new();
    for r in fixtures() {
        // the first fixture of each family
        let kind = std::mem::discriminant(&r.family);
        if kinds.contains(&kind) {
            continue;
        }
        kinds.push(kind);
        let name = r.family.name();
        let field = render(&r, 320, 200, true);
        assert!(same_field(&field, &render(&r, 320, 200, true)), "{name}: field, twice");
        assert!(same_field(&field, &one.install(|| render(&r, 320, 200, true))), "{name}: field, one thread");
        let image = julienne::colour::image(&r, 320, 200, 2);
        assert_eq!(image.len(), 320 * 200 * 3);
        assert!(image == julienne::colour::image(&r, 320, 200, 2), "{name}: image, twice");
        assert!(
            image == one.install(|| julienne::colour::image(&r, 320, 200, 2)),
            "{name}: image, one thread"
        );
        eprintln!("determinism, {name}: field and image identical twice and on one thread");
    }
    assert_eq!(kinds.len(), 4);
}

/// Any change of arithmetic shows: a digest of the integer counts of every fixture recipe at 160 x 104.
/// The counts use only + - * / and comparisons, each rounded separately, so they are the same on every
/// IEEE 754 machine (docs/SPEC.md); the digests are not tied to this one.
#[test]
fn golden_counts() {
    // to re-pin after a deliberate change, paste the lines this test prints
    const GOLDEN: [u64; 15] = [
        0x9cc57410e99384f5, // z^2+c
        0xbedb6ec848aa4e3f, // z^2+c
        0x50dc832a77313798, // z^3+c
        0x0314ab93593e5625, // z^6+c
        0xc96c97a48e8054c5, // z^2+c/z^2
        0xbf8e0bbcef78ddb8, // z^3+c/z^2
        0x90c02a492043b27c, // newton z^3-1
        0x80c64c9cba27d515, // newton z^5-1
        0x89dd34a42096f0b9, // phoenix
        0x52f2960fc67a7e6c, // phoenix
        // the five deep zooms (height 1e-12), where one rounding difference moves thousands of pixels
        0xf8a6e314474b1b04, // z^2+c
        0x80e1d38c493d9576, // z^6+c
        0x4066fd30792b7508, // z^2+c/z^2
        0x49bd3afd55bc3e27, // newton z^5-1
        0x23a6b7ad26dc7714, // phoenix
    ];
    let digests: Vec<u64> = fixtures()
        .iter()
        .map(|r| {
            let digest = fnv1a(&render(r, 160, 104, false).n);
            eprintln!("        {digest:#018x}, // {}", r.family.name());
            // the distance estimate rides along and must not change a count
            assert_eq!(digest, fnv1a(&render(r, 160, 104, true).n), "{}: counts with de", r.family.name());
            digest
        })
        .collect();
    assert_eq!(digests, GOLDEN);
}

/// Pixels and the plane: `at` and `pixel` undo each other, the middle of the frame is `center`, and a
/// view turned by a quarter turn shows exactly the picture turned by a quarter turn.
#[test]
fn pixel_mapping() {
    let (w, h) = (640, 400);
    let mut s = 11;
    // (angle, its cosine and sine as `Grid` takes them, limit on the round trip in pixels)
    let (sin, cos) = 37.5f64.to_radians().sin_cos();
    for (angle, ca, sa, limit) in [
        (0.0, 1.0, 0.0, 9e-14),  // measured 5.684e-14 = 2^-44, half a step of a double near 640
        (90.0, 0.0, 1.0, 9e-14), // measured 5.684e-14
        (37.5, cos, sin, 2e-13), // measured 1.279e-13
    ] {
        let (cx, cy) = (0.3, -0.2);
        let g = Grid::new(&View { center: [cx, cy], height: 1.7, angle }, w, h);
        let mut worst = 0f64;
        for _ in 0..20_000 {
            let (px, py) = (w as f64 * uniform(&mut s), h as f64 * uniform(&mut s));
            let (qx, qy) = g.pixel(g.at(px, py));
            worst = worst.max((qx - px).abs()).max((qy - py).abs());
        }
        eprintln!("pixel mapping, angle {angle}: worst round trip {worst:.3e} px");
        assert!(worst < limit, "angle {angle}: {worst:e}");
        // the middle is the centre; the right edge is half a frame width along the view's x axis, which
        // is the plane's x axis turned counter-clockwise by the angle; the top edge likewise along y
        let (u, v) = (w as f64 * 0.5 * g.step, h as f64 * 0.5 * g.step);
        assert_eq!(g.step, 1.7 / h as f64);
        assert_eq!(g.at(w as f64 * 0.5, h as f64 * 0.5), C(cx, cy), "angle {angle}");
        assert_eq!(g.at(w as f64, h as f64 * 0.5), C(cx + u * ca, cy + u * sa), "angle {angle}");
        assert_eq!(g.at(w as f64 * 0.5, 0.0), C(cx - v * sa, cy + v * ca), "angle {angle}");
    }
    // at 90 degrees pixel (i, j) of a centred square frame sees the point that pixel (j, W-1-i) sees at 0
    let w = 240;
    let mut r = recipe(Family::Poly { n: 2 }, GENERIC, 3.0, 300);
    let flat = render(&r, w, w, true);
    r.view.angle = 90.0;
    let d = differ(&render(&r, w, w, true), &flat, |k| (w - 1 - k % w) * w + k / w);
    eprintln!("pixel mapping, quarter-turned view: (n, mu, de) differ at {d:?} pixels");
    assert_eq!(d, [0, 0, 0]); // measured [0, 0, 0]
}

/// Recipes come from files people edit: nonsense is refused, for the right reason, and every fixture passes.
#[test]
fn validation() {
    let base = r#"{"family": {"kind": "poly", "n": 2}, "c": [-0.8, 0.156], "center": [0, 0], "height": 2.4, "max_iter": 300, "palette": "saffron-smoke"}"#;
    Recipe::from_json(base).unwrap();
    // (what to replace in `base`, with what, what the refusal must say)
    let bad = [
        (r#""n": 2"#, r#""n": 1"#, "n must be 2..=8, got 1"),
        (r#""n": 2"#, r#""n": 9"#, "n must be 2..=8, got 9"),
        (r#""kind": "poly", "n": 2"#, r#""kind": "newton", "n": 1"#, "n must be 2..=8, got 1"),
        (r#""kind": "poly", "n": 2"#, r#""kind": "rational", "n": 2, "m": 0"#, "m must be 1..=8, got 0"),
        (r#""kind": "poly", "n": 2"#, r#""kind": "rational", "n": 2, "m": 9"#, "m must be 1..=8, got 9"),
        (r#""kind": "poly""#, r#""kind": "mandelbox""#, "unknown variant `mandelbox`"),
        (r#""height": 2.4"#, r#""height": 0"#, "height must be positive"),
        (r#""height": 2.4"#, r#""height": -2.4"#, "height must be positive"),
        (r#""height": 2.4"#, r#""height": NaN"#, "expected value"),
        (r#""height": 2.4"#, r#""height": "NaN""#, "invalid type: string"),
        (r#""height": 2.4"#, r#""height": null"#, "invalid type: null"),
        (r#""height": 2.4"#, r#""height": 1e999"#, "number out of range"),
        (r#"[-0.8, 0.156]"#, r#"[-0.8, Infinity]"#, "expected value"),
        (r#""max_iter": 300"#, r#""max_iter": 0"#, "max_iter must be 1..=100000, got 0"),
        (r#""max_iter": 300"#, r#""max_iter": 100001"#, "max_iter must be 1..=100000, got 100001"),
        (r#""palette": "saffron-smoke""#, r#""palette": "beige""#, "unknown palette \"beige\""),
    ];
    for (from, to, why) in bad {
        assert!(base.contains(from), "{from} is not in the base recipe");
        let refusal = Recipe::from_json(&base.replace(from, to)).expect_err(to);
        eprintln!("validation, {to}: {refusal}");
        assert!(refusal.contains(why), "{to}: {refusal}");
    }
    // JSON cannot say NaN, so the finiteness check is reached only from code
    for height in [f64::NAN, f64::INFINITY] {
        let mut r = Recipe::quadratic(0.0, 0.0);
        r.view.height = height;
        assert!(r.validate().expect_err("not finite").contains("must be finite"), "height {height}");
    }
    assert_eq!(fixtures().len(), 15); // `fixtures` goes through `from_json` and unwraps each
}

/// z after `steps` applications of a map, written from the table in docs/DETAILS.md and from
/// nothing in src/render.rs. (Newton is left out: it has no distance estimate.)
fn orbit(family: Family, c: C, z0: C, steps: u32) -> C {
    let mul = |a: C, b: C| C(a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let pow = |z: C, n: u32| (1..n).fold(z, |w, _| mul(w, z));
    let (mut z, mut before) = (z0, C(0.0, 0.0));
    for _ in 0..steps {
        let next = match family {
            Family::Poly { n } => {
                let w = pow(z, n);
                C(w.0 + c.0, w.1 + c.1)
            }
            Family::Rational { n, m } => {
                let (w, q) = (pow(z, n), pow(z, m));
                let d = q.0 * q.0 + q.1 * q.1;
                C(w.0 + (c.0 * q.0 + c.1 * q.1) / d, w.1 + (c.1 * q.0 - c.0 * q.1) / d)
            }
            Family::Phoenix { p } => {
                let (w, t) = (mul(z, z), mul(C(p[0], p[1]), before));
                C(w.0 + c.0 + t.0, w.1 + c.1 + t.1)
            }
            Family::Newton { .. } => unreachable!(),
        };
        (before, z) = (z, next);
    }
    z
}

/// The distance estimate is |z_N| ln|z_N| / |dz_N/dz_0| for every family that has one. The orbit
/// is a rational function of its starting point, so its derivative can be had without knowing
/// any formula for it: by central differences. That is what the kernels' `dz` must be.
#[test]
fn distance_estimate_is_the_derivative_of_the_orbit() {
    let points = disc(21, 4000, 2.0);
    for (family, c) in [
        (Family::Poly { n: 3 }, GENERIC),
        (Family::Rational { n: 2, m: 2 }, [-0.06, 0.02]),
        (Family::Rational { n: 3, m: 2 }, [0.05, -0.11]),
        (Family::Phoenix { p: [-0.4, 0.1] }, [0.3, 0.2]),
    ] {
        let c = C(c[0], c[1]);
        let (mut worst, mut used) = (0f64, 0);
        for z0 in &points {
            let s = iterate(family, c, *z0, 300, true);
            // quick escapes only: the orbit is smooth on the scale of the step below
            if !(1..=7).contains(&s.n) {
                continue;
            }
            let h = 1e-6;
            let (zn, a, b) = (
                orbit(family, c, *z0, s.n),
                orbit(family, c, C(z0.0 - h, z0.1), s.n),
                orbit(family, c, C(z0.0 + h, z0.1), s.n),
            );
            let (r, slope) = (zn.0.hypot(zn.1), (b.0 - a.0).hypot(b.1 - a.1) / (2.0 * h));
            assert!(r > 256.0, "{}: the test's orbit has not left where the kernel's has", family.name());
            // points next to a pole or a critical point: a difference over 2e-6 says nothing there
            if !(1.0..=1e9).contains(&slope) {
                continue;
            }
            worst = worst.max((s.de as f64 * slope / (r * r.ln()) - 1.0).abs());
            used += 1;
        }
        eprintln!(
            "de against central differences, {}: {used} points, worst relative error {worst:.3e}",
            family.name()
        );
        assert!(used >= 1000, "{}: only {used} points", family.name());
        // measured: 1.5e-6, 9.0e-6, 3.2e-5, 6.0e-8; what is left is the rounding of a difference over 2e-6
        // of numbers as large as 256^3. A wrong term in a derivative is an error of order 1.
        assert!(worst < 1e-4, "{}: {worst:e}", family.name());
    }
}

/// The smooth count for every degree: for c = 0 it is 1 + log_n(ln 256 / ln|z|), whatever n.
#[test]
fn smooth_count_for_every_degree() {
    let mut s = 8;
    for n in 2..=8u32 {
        let mut worst = 0f64;
        for _ in 0..5000 {
            let (r, turn) = (1.01 + 1.99 * uniform(&mut s), uniform(&mut s));
            let z = C(r * (TAU * turn).cos(), r * (TAU * turn).sin());
            let got = iterate(Family::Poly { n }, C(0.0, 0.0), z, 200, false);
            let closed = 1.0 + (256f64.ln() / z.0.hypot(z.1).ln()).ln() / (n as f64).ln();
            worst = worst.max((got.mu as f64 - closed).abs());
        }
        eprintln!("smooth count, c = 0, n = {n}: worst |mu - closed form| = {worst:.3e}");
        assert!(worst < 1.5e-6, "n = {n}: {worst:e}");
    }
}

/// The critical points are critical, the parameter plane starts every family at its own, and an
/// orbit that lands on the pole of z^n + c/z^m has escaped.
#[test]
fn critical_points_and_the_pole() {
    use julienne::render::{critical_point, render_map};
    let mul = |a: C, b: C| C(a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let pow = |z: C, n: u32| (1..n).fold(z, |w, _| mul(w, z));
    let near = |a: C, b: C| (a.0 - b.0).hypot(a.1 - b.1) < 1e-14;
    // z^n + c/z^m: n z^(n-1) = m c / z^(m+1), so z^(n+m) = m c / n
    for (n, m, c) in [(2, 2, C(-0.06, 0.02)), (3, 2, C(0.05, -0.11)), (2, 3, C(0.3, 0.4))] {
        let z = critical_point(Family::Rational { n, m }, c);
        let want = C(c.0 * m as f64 / n as f64, c.1 * m as f64 / n as f64);
        assert!(near(pow(z, n + m), want), "z^{n}+c/z^{m}: {z:?}");
    }
    // relaxed Newton for z^n - 1: N'(z) = 0 where z^n = c (n - 1) / (n - c)
    for (n, c) in [(3, C(1.4, -0.5)), (5, C(0.7, 0.3))] {
        let z = critical_point(Family::Newton { n }, c);
        let (num, den) = (C(c.0 * (n - 1) as f64, c.1 * (n - 1) as f64), C(n as f64 - c.0, -c.1));
        assert!(near(mul(pow(z, n), den), num), "newton z^{n}-1: {z:?}");
    }
    // the parameter plane of a family without a batched kernel: each pixel its own critical orbit
    let view = View { center: [0.1, 0.05], height: 1.2, angle: 0.0 };
    for family in
        [Family::Rational { n: 3, m: 2 }, Family::Newton { n: 3 }, Family::Phoenix { p: [-0.5, 0.0] }]
    {
        let (w, h) = (60, 40);
        let (map, g) = (render_map(family, &view, 150, w, h), Grid::new(&view, w, h));
        let mut distinct = map.n.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert!(distinct.len() >= 10, "{}: a flat map proves nothing", family.name());
        for k in 0..w * h {
            let c = g.at((k % w) as f64 + 0.5, (k / w) as f64 + 0.5);
            assert_eq!(map.n[k], critical_orbit(family, c, 150).n, "{}, pixel {k}", family.name());
        }
    }
    // z = 0 is the pole: the next z is not a number, and that counts as gone, with no estimate
    let s = iterate(Family::Rational { n: 2, m: 2 }, C(-0.06, 0.02), C(0.0, 0.0), 100, true);
    assert_eq!((s.n, s.mu, s.de), (1, 1.0, f32::INFINITY));
}

/// Newton's smooth count is its count less a fraction: where, between the last two steps, the
/// step length crossed the tolerance (on a log scale). So n - 1 <= mu <= n wherever the method
/// settled, and the fraction takes every value in between.
#[test]
fn newton_smooth_count_sits_just_under_its_count() {
    let points = disc(31, 20_000, 1.5);
    for (n, c) in [(3, C(1.0, 0.3)), (5, C(1.4, -0.5))] {
        let (mut lo, mut hi, mut settled) = (f64::INFINITY, f64::NEG_INFINITY, 0);
        for z in &points {
            let s = iterate(Family::Newton { n }, c, *z, 300, false);
            if s.n < 300 {
                let under = s.n as f64 - s.mu as f64;
                (lo, hi, settled) = (lo.min(under), hi.max(under), settled + 1);
                assert!((s.aux as u32) < n && s.de == f32::INFINITY);
            }
        }
        eprintln!("newton z^{n}-1: {settled} of 20000 settled, n - mu in [{lo:.6}, {hi:.6}]");
        assert!(settled >= 19_000, "n = {n}: {settled}");
        assert!(lo >= 0.0 && hi <= 1.0 && hi - lo > 0.9, "n = {n}: [{lo}, {hi}]");
    }
}
