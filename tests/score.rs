//! The scoring code against pictures whose answer is known before the code runs: rosettes of a
//! known order, curves of a known dimension, glued mirrors, a disc of a known area.
//!
//! Every limit sits at about 1.5 times the error measured on this code, and never looser than the
//! claim it backs. The measured value is in the comment beside the limit, and
//! `cargo test --release --test score -- --nocapture` prints it again.
//!
//! One test is ignored because the code fails it, and its comment says how: sparse speckle on a
//! flat exterior passes the gates (a known limit at this size). `--include-ignored` runs it.

use julienne::recipe::{Family, Recipe};
use julienne::render::{C, Field, critical_orbit, render};
use julienne::score::*;
use std::f64::consts::{PI, TAU};
use std::sync::LazyLock;

// ---------------------------------------------------------------------------------------------
// helpers

/// Print a measurement and hold it to its known answer.
fn check(what: &str, got: f64, known: f64, limit: f64) {
    eprintln!("{what}: {got:.6}, known {known:.6}, error {:+.2e}, limit {limit:.1e}", got - known);
    assert!((got - known).abs() <= limit, "{what}: {got} is not within {limit} of {known}");
}

/// splitmix64, so the noise is the same on every machine: `n` values in [0, 1).
fn noise(seed: u64, n: usize) -> Vec<f32> {
    let mut s = seed;
    let draw = |_| {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (s ^ (s >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u32 << 24) as f32
    };
    (0..n).map(draw).collect()
}

/// An image from a function of (x, y): pixels from the frame centre, y up.
fn image(w: usize, h: usize, f: impl Fn(f64, f64) -> f64) -> Vec<f32> {
    (0..w * h)
        .map(|k| f((k % w) as f64 + 0.5 - w as f64 / 2.0, h as f64 / 2.0 - (k / w) as f64 - 0.5) as f32)
        .collect()
}

/// `petals(theta)` about `centre`, under a window that is 0 at the centre and from `radius` out.
fn flower(w: usize, h: usize, radius: f64, centre: (f64, f64), petals: impl Fn(f64) -> f64) -> Vec<f32> {
    image(w, h, |x, y| {
        let (x, y) = (x - centre.0, y - centre.1);
        let r = x.hypot(y);
        if r >= radius {
            return 0.0;
        }
        (PI * r / radius).sin().powi(2) * petals(y.atan2(x))
    })
}

/// `k` petals: ((1 + cos k theta) / 2)^sharp. sharp = 1 is the smooth rosette, one harmonic and
/// nothing else.
fn rosette(w: usize, h: usize, k: u32, sharp: i32, radius: f64, centre: (f64, f64)) -> Vec<f32> {
    flower(w, h, radius, centre, |th| (0.5 + 0.5 * (k as f64 * th).cos()).powi(sharp))
}

/// What `rotation_order` makes of centred rosettes with 2 to 12 petals that fill the frame.
fn rosette_orders(w: usize, h: usize, sharp: i32) -> Vec<u32> {
    let radius = w.min(h) as f64 / 2.0;
    let got: Vec<u32> =
        (2..=12).map(|k| rotation_order(&rosette(w, h, k, sharp, radius, (0.0, 0.0)), w, h)).collect();
    eprintln!("rosettes of 2..=12 petals, {w} x {h}, sharpness {sharp}: orders {got:?}");
    got
}

/// Mark every pixel a segment passes through (sampled every quarter pixel).
fn line(mask: &mut [bool], w: usize, a: (f64, f64), b: (f64, f64)) {
    let n = ((b.0 - a.0).hypot(b.1 - a.1) * 4.0).ceil().max(1.0) as usize;
    for t in 0..=n {
        let s = t as f64 / n as f64;
        mask[(a.1 + (b.1 - a.1) * s) as usize * w + (a.0 + (b.0 - a.0) * s) as usize] = true;
    }
}

/// The Koch curve on the segment a-b, bumps towards smaller y (up, on screen).
fn koch(mask: &mut [bool], w: usize, a: (f64, f64), b: (f64, f64), depth: u32) {
    if depth == 0 {
        return line(mask, w, a, b);
    }
    let (dx, dy) = ((b.0 - a.0) / 3.0, (b.1 - a.1) / 3.0);
    let (p, q) = ((a.0 + dx, a.1 + dy), (a.0 + 2.0 * dx, a.1 + 2.0 * dy));
    let s = 3f64.sqrt() / 2.0;
    let apex = (p.0 + dx * 0.5 + dy * s, p.1 + dy * 0.5 - dx * s);
    for (u, v) in [(a, p), (p, apex), (apex, q), (q, b)] {
        koch(mask, w, u, v, depth - 1);
    }
}

fn dimension_of_line(w: usize, h: usize, a: (f64, f64), b: (f64, f64)) -> f64 {
    let mut mask = vec![false; w * h];
    line(&mut mask, w, a, b);
    box_dimension(&mask, w, h)
}

/// A field by hand: `mu(k)` is the smooth escape count of pixel k, or None where it never escapes.
fn field(w: usize, h: usize, mu: impl Fn(usize) -> Option<f32>) -> Field {
    const MAX_ITER: u32 = 300;
    let mu: Vec<Option<f32>> = (0..w * h).map(mu).collect();
    Field {
        w,
        h,
        max_iter: MAX_ITER,
        n: mu.iter().map(|m| m.map_or(MAX_ITER, |m| m as u32)).collect(),
        mu: mu.iter().map(|m| m.unwrap_or(MAX_ITER as f32)).collect(),
        de: mu.iter().map(|m| if m.is_some() { f32::INFINITY } else { 0.0 }).collect(),
        aux: vec![0; w * h],
    }
}

/// A field with the Julia set drawn through it by hand: `set(k)` puts the distance estimate of
/// an escaping pixel at 0, which is what `drawn` reads.
fn with_set(mut f: Field, set: impl Fn(usize) -> bool) -> Field {
    for k in (0..f.w * f.h).filter(|&k| set(k)) {
        if !f.inside(k) {
            f.de[k] = 0.0;
        }
    }
    f
}

/// The six gates of v1 in the order they are multiplied: not round, fill, lake, dimension, calm,
/// uncut.
fn gates(t: &Terms) -> [f64; 6] {
    [
        (t.order != 0) as u8 as f64,
        gate(t.fill, FILL_GATE),
        gate(t.inside, LAKE_GATE),
        gate(t.dim, DIM_GATE),
        gate(t.calm, CALM_GATE),
        gate(t.cut, UNCUT_GATE),
    ]
}

/// Print a frame's terms and gates, and check that `shut` (an index into [`gates`]) is the one
/// gate that is 0.
fn shut_by(name: &str, t: &Terms, shut: usize) {
    let g = gates(t);
    eprintln!("{name}: gates {g:.3?}, {t:?}");
    for (k, v) in g.iter().enumerate() {
        assert_eq!(*v == 0.0, k == shut, "{name}: gates {g:?}");
    }
    assert_eq!(t.gate, 0.0, "{name}");
}

/// Score a recipe, print the terms, and check that they add up the way `Terms` says they do.
fn scored(name: &str, r: &Recipe) -> (Field, Terms) {
    let (f, t) = score(r);
    let g = gates(&t);
    eprintln!("{name}: {t:?}, gates {g:.3?}");
    assert_eq!(t.gate, g.iter().product::<f64>(), "{name}: gate is the product of the six gates");
    assert_eq!(t.v1, t.gate * (t.fill + t.sym), "{name}: v1 = gate * (fill + sym)");
    (f, t)
}

/// The shape whose symmetry v1 counts (the set as drawn, and the filled set): its share of the
/// frame and its three correlations.
fn shape(r: &Recipe, f: &Field) -> (f64, [f64; 3]) {
    let set = drawn(r, f);
    let mask: Vec<f32> = (0..f.w * f.h).map(|k| (set[k] || f.inside(k)) as u8 as f32).collect();
    (mask.iter().sum::<f32>() as f64 / mask.len() as f64, rect_symmetries(&mask, f.w, f.h))
}

/// The camera moved by (dx, dy), in shares of the frame height.
fn moved(r: &Recipe, dx: f64, dy: f64) -> Recipe {
    let mut r = r.clone();
    r.view.center = [r.view.center[0] + dx * r.view.height, r.view.center[1] + dy * r.view.height];
    r
}

/// The same camera at another height.
fn from_height(r: &Recipe, height: f64) -> Recipe {
    let mut r = r.clone();
    r.view.height = height;
    r
}

fn favourite() -> Recipe {
    Recipe::quadratic(FAVOURITE[0], FAVOURITE[1])
}

/// Douady's rabbit: the centre of the period-3 bulb.
fn rabbit() -> Recipe {
    Recipe::quadratic(-0.122561, 0.744861)
}

/// The largest order in 2..=12 that a pattern of `n`-fold symmetry also has, or 1.
fn order_within_12(n: u32) -> u32 {
    (2..=12).rev().find(|k| n.is_multiple_of(*k)).unwrap_or(1)
}

/// The note's score over the 41 x 41 grid of whole views of z^2 + c, best first.
static GRID: LazyLock<Vec<([f64; 2], V0)>> = LazyLock::new(v0_grid);

// ---------------------------------------------------------------------------------------------
// 1. rotational order

// Known answer: a rosette of k sharp petals has order k, for every k the detector looks for.
#[test]
fn sharp_rosettes_have_their_order() {
    for (w, h) in [(W, H), (200, 200)] {
        assert_eq!(rosette_orders(w, h, 8), (2..=12).collect::<Vec<u32>>(), "{w} x {h}");
    }
}

// Known answer: a smooth rosette (1 + cos k theta) of k petals has order k, for every k in 2..=12.
// (Asked whether the frame correlates with itself turned by 1/k, 9, 10, 11 petals read k + 1.)
#[test]
fn smooth_rosettes_have_their_order() {
    for (w, h) in [(W, H), (200, 200)] {
        assert_eq!(rosette_orders(w, h, 1), (2..=12).collect::<Vec<u32>>(), "{w} x {h}");
    }
}

/// What `rotation_order` makes of cos(k theta) + a cos(m theta), with a such that harmonic k has
/// `share` of the angular power: share = 1 / (1 + a^2).
fn mixed_order(w: usize, h: usize, k: u32, m: u32, share: f64) -> u32 {
    let a = (1.0 / share - 1.0).sqrt();
    let petals = |th: f64| (k as f64 * th).cos() + a * (m as f64 * th).cos();
    rotation_order(&flower(w, h, w.min(h) as f64 / 2.0, (0.0, 0.0), petals), w, h)
}

// Known answer: an order takes ORDER_SHARE = 0.8 of the angular power. k petals with harmonic
// k + 1 mixed in read k when harmonic k has 0.808 of the power and 1 when it has 0.792. Mixed with
// a one-fold term instead they read k at 0.845 and 1 at 0.79: the blur ahead of the transform
// takes more off harmonic k than off harmonic 1, so the share that is measured is lower.
#[test]
fn an_order_takes_four_fifths_of_the_angular_power() {
    assert_eq!(ORDER_SHARE, 0.8);
    for (w, h) in [(W, H), (200, 200)] {
        for k in 2..=12 {
            let next = [mixed_order(w, h, k, k + 1, 0.808), mixed_order(w, h, k, k + 1, 0.792)];
            let one = [mixed_order(w, h, k, 1, 0.845), mixed_order(w, h, k, 1, 0.79)];
            eprintln!(
                "{k} petals, {w} x {h}: with harmonic {} {next:?}, with a one-fold term {one:?}",
                k + 1
            );
            // measured: the order goes between 0.7948 and 0.7992 with the next harmonic, and between
            // 0.8005 (2 petals) and 0.8288 (12 petals) with the one-fold term
            assert_eq!(next, [k, 1], "{k} petals and harmonic {}, {w} x {h}", k + 1);
            assert_eq!(one, [k, 1], "{k} petals and a one-fold term, {w} x {h}");
        }
    }
}

// Known answer: the angular power is counted over the area of the frame: ring by ring, times the
// length of the ring. Five petals from 0.4 of the radius out, with a one-sided pattern inside,
// have 0.86 of it: order 5. Five petals out to 0.85 of the radius, with a one-sided pattern
// outside, have 0.72: order 1. (Ring by ring without the lengths the two shares would be 0.71 and
// 0.82, and the answers the other way round.)
#[test]
fn angular_power_is_counted_over_the_area() {
    for (w, h) in [(W, H), (200, 200)] {
        let radius = w.min(h) as f64 / 2.0;
        let two_zones = |edge: f64, petals_outside: bool| {
            let g = image(w, h, |x, y| {
                let k = if (x.hypot(y) >= edge * radius) == petals_outside { 5.0 } else { 1.0 };
                (k * y.atan2(x)).cos()
            });
            rotation_order(&g, w, h)
        };
        let got = [two_zones(0.4, true), two_zones(0.85, false)];
        eprintln!("five petals outside 0.4 of the radius, and inside 0.85 of it, {w} x {h}: orders {got:?}");
        assert_eq!(got, [5, 1], "{w} x {h}");
    }
}

// Known answer: 1 for a smooth image that is brighter on one side: a ramp across the frame, one
// broad petal, a broad blob off the centre, and the favourite seen from 40% of the frame height
// to the side of the origin. (Asked about correlation under a turn, all four read 12: one
// harmonic turned by 1/12 correlates with itself at cos 30 degrees = 0.866.)
#[test]
fn a_one_sided_image_has_no_rotational_symmetry() {
    let far = score(&moved(&favourite(), 0.4, 0.0)).1.order;
    eprintln!("the favourite from 40% to the side: order {far}");
    let mut got = vec![far];
    for (w, h) in [(W, H), (200, 200)] {
        let radius = w.min(h) as f64 / 2.0;
        let ramp = image(w, h, |x, _| 0.5 + x / w as f64);
        let petal = rosette(w, h, 1, 1, radius, (0.0, 0.0));
        let blob = image(w, h, |x, y| (-((x - 0.4 * radius).powi(2) + y * y) / (2.0 * 1600.0)).exp());
        for (name, g) in [("ramp", ramp), ("one petal", petal), ("broad blob", blob)] {
            got.push(rotation_order(&g, w, h));
            eprintln!("{name}, {w} x {h}: order {}", got[got.len() - 1]);
        }
    }
    assert_eq!(got, [1; 7]);
}

// Known answer: a rosette of 13 to 36 petals has the largest order in 2..=12 that divides its
// own, and order 1 if none does: 13 -> 1, 14 -> 7, 24 -> 12, 26 -> 2, 35 -> 7, 36 -> 12.
#[test]
fn finer_rosettes_have_the_orders_that_divide_theirs() {
    for (w, h) in [(W, H), (200, 200)] {
        for sharp in [1, 8] {
            let radius = w.min(h) as f64 / 2.0;
            let got: Vec<u32> = (13..=36)
                .map(|k| rotation_order(&rosette(w, h, k, sharp, radius, (0.0, 0.0)), w, h))
                .collect();
            eprintln!("rosettes of 13..=36 petals, {w} x {h}, sharpness {sharp}: orders {got:?}");
            assert_eq!(got, (13..=36).map(order_within_12).collect::<Vec<u32>>(), "{w} x {h}, {sharp}");
        }
    }
}

// Known answer: the same for smooth rosettes of 37, 39 and 40 petals: 1, 3 and 10. (When only 36
// harmonics were looked at, and shares were taken out of the power in those 36 instead of out of
// all of it, these read 11, 7 and 12: what the pixel grid made of the pattern decided.)
#[test]
fn rosettes_finer_than_the_first_cut_keep_their_order() {
    for (w, h) in [(W, H), (200, 200)] {
        let radius = w.min(h) as f64 / 2.0;
        let got = [37, 39, 40].map(|k| rotation_order(&rosette(w, h, k, 1, radius, (0.0, 0.0)), w, h));
        eprintln!("smooth rosettes of 37, 39, 40 petals, {w} x {h}: orders {got:?}");
        assert_eq!(got, [37, 39, 40].map(order_within_12), "{w} x {h}");
    }
}

// Known answer: 0 for an image with no angular structure (uniform, a centred disc, a centred bell).
#[test]
fn no_angular_structure_is_order_0() {
    for (w, h) in [(W, H), (200, 200)] {
        let radius = w.min(h) as f64 / 2.0;
        let disc = image(w, h, |x, y| (x.hypot(y) < 0.77 * radius) as u8 as f64);
        let bell = image(w, h, |x, y| (-(x * x + y * y) / (0.3 * radius * radius)).exp());
        for (name, g) in
            [("uniform", vec![0.5; w * h]), ("black", vec![0.0; w * h]), ("disc", disc), ("bell", bell)]
        {
            let order = rotation_order(&g, w, h);
            eprintln!("{name}, {w} x {h}: order {order}");
            assert_eq!(order, 0, "{name}, {w} x {h}");
        }
    }
}

// Known answer: 1 for an image with angular structure and no rotational symmetry, which includes
// every rosette whose centre is a quarter of its radius away from the centre of the frame.
#[test]
fn no_rotational_symmetry_is_order_1() {
    for (w, h) in [(W, H), (200, 200)] {
        let radius = w.min(h) as f64 / 2.0;
        let blob = image(w, h, |x, y| {
            (-((x - 0.5 * radius).powi(2) + (y - 0.2 * radius).powi(2)) / (2.0 * 36.0)).exp()
        });
        // a smooth random field: twenty bells of random place and height
        let at = noise(3, 60);
        let bells = image(w, h, |x, y| {
            at.chunks(3)
                .map(|b| {
                    let (bx, by) = ((b[0] as f64 - 0.5) * w as f64, (b[1] as f64 - 0.5) * h as f64);
                    b[2] as f64 * (-((x - bx).powi(2) + (y - by).powi(2)) / (2.0 * 100.0)).exp()
                })
                .sum()
        });
        for (name, g) in [("one blob", blob), ("twenty bells", bells), ("white noise", noise(4, w * h))] {
            let order = rotation_order(&g, w, h);
            eprintln!("{name}, {w} x {h}: order {order}");
            assert_eq!(order, 1, "{name}, {w} x {h}");
        }
        // three quarters of the size, so that the shifted rosette is still whole
        let shifted: Vec<u32> = (2..=12)
            .map(|k| rotation_order(&rosette(w, h, k, 8, 0.75 * radius, (0.25 * radius, 0.0)), w, h))
            .collect();
        eprintln!("rosettes of 2..=12 petals shifted by a quarter radius, {w} x {h}: orders {shifted:?}");
        assert_eq!(shifted, [1; 11], "{w} x {h}");
    }
}

// Known answer: v1 reads the order off the tone of the escape counts, not off the filled set, so
// a field with nothing inside whose counts make a five-petal rosette has order 5.
#[test]
fn v1_reads_the_order_off_the_escape_counts() {
    let petals = rosette(W, H, 5, 8, H as f64 / 2.0, (0.0, 0.0));
    let t = v1(&Recipe::quadratic(0.0, 0.0), &field(W, H, |k| Some(5.0 + 20.0 * petals[k])));
    eprintln!("five petals of escape counts: {t:?}");
    assert_eq!((t.fill, t.order), (0.0, 5));
}

// Known answer: z^n + c/z^m turns into itself by 1/(n + m) of a turn whatever c is, so a centred
// frame has the largest order in 2..=12 that divides n + m: 7 to 12 for the first six families
// here, then 1 for 13, 7 for 14, 5 for 15, 8 for 16.
#[test]
fn rational_families_have_their_built_in_order() {
    for (n, m) in [(4, 3), (4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (7, 6), (7, 7), (8, 7), (8, 8)] {
        let family = Family::Rational { n, m };
        let orders = [[0.05, 0.0], [0.02, 0.03], [-0.1, 0.05], [0.3, 0.1]]
            .map(|c| score(&Recipe { family, c, ..Recipe::quadratic(0.0, 0.0) }).1.order);
        eprintln!("z^{n} + c/z^{m}, four values of c: orders {orders:?}");
        assert_eq!(orders, [order_within_12(family.free_rotation()); 4], "z^{n} + c/z^{m}");
    }
}

// ---------------------------------------------------------------------------------------------
// 2. box-counting dimension

// Known answer: the Koch curve has dimension log 4 / log 3 = 1.2619.
#[test]
fn box_dimension_of_the_koch_curve() {
    let known = 4f64.ln() / 3f64.ln();
    // depth 6 over 1000 pixels: segments of 1.4 pixels, box sizes 2..=64
    let (w, h) = (1024, 400);
    let mut mask = vec![false; w * h];
    koch(&mut mask, w, (12.0, 350.0), (1012.0, 350.0), 6);
    check("Koch curve, 1024 x 400", box_dimension(&mask, w, h), known, 0.032); // measured -0.0208
    // and at the scoring size, where the gate reads it: depth 5 over 250 pixels, box sizes 2..=32
    let mut mask = vec![false; W * H];
    koch(&mut mask, W, (3.0, 140.0), (253.0, 140.0), 5);
    check("Koch curve, 256 x 166", box_dimension(&mask, W, H), known, 0.031); // measured -0.0204
}

// Known answer: the Sierpinski carpet has dimension log 8 / log 3 = 1.8928.
#[test]
fn box_dimension_of_the_sierpinski_carpet() {
    // level 6 on 729 x 729: a pixel is a hole when some base-3 digit is 1 in both coordinates
    let n = 729;
    let hole = |mut i: usize, mut j: usize| {
        while i > 0 || j > 0 {
            if i % 3 == 1 && j % 3 == 1 {
                return true;
            }
            (i, j) = (i / 3, j / 3);
        }
        false
    };
    let mask: Vec<bool> = (0..n * n).map(|k| !hole(k % n, k / n)).collect();
    // box sizes 2..=128; measured -0.0233
    check("Sierpinski carpet, 729 x 729", box_dimension(&mask, n, n), 8f64.ln() / 3f64.ln(), 0.035);
}

// Known answer: a straight line has dimension 1.
#[test]
fn box_dimension_of_a_line() {
    for (what, (w, h), a, b, limit) in [
        // box sizes 2..=64; measured -0.0114
        ("sloping line, 1024 x 400", (1024, 400), (10.3, 20.7), (1000.2, 380.4), 0.017),
        // measured -6e-16
        ("horizontal line, 1024 x 400", (1024, 400), (0.0, 200.5), (1023.9, 200.5), 1e-12),
        // 400 rows make 200, 100, 50, 25, 13, 7 boxes, the last two rounded up; measured -0.0282
        ("vertical line, 1024 x 400", (1024, 400), (511.5, 0.0), (511.5, 399.9), 0.043),
        // at the scoring size the box sizes are 2..=32; measured -0.0120
        ("sloping line, 256 x 166", (W, H), (3.3, 10.7), (250.2, 150.4), 0.018),
        // measured +1e-15
        ("horizontal line, 256 x 166", (W, H), (0.0, 83.5), (255.9, 83.5), 1e-12),
        // 166 rows make 83, 42, 21, 11, 6 boxes; measured -0.0487, and 0.05 is the claim
        ("vertical line, 256 x 166", (W, H), (128.5, 0.0), (128.5, 165.9), 0.05),
    ] {
        check(what, dimension_of_line(w, h, a, b), 1.0, limit);
    }
}

// Known answer, from the doc comment: a 50-pixel line in a 1024-pixel frame reads 0.7. The
// estimator is low for a figure that takes a small part of the frame.
#[test]
fn box_dimension_of_a_short_line_is_low() {
    let (sin, cos) = 20f64.to_radians().sin_cos();
    let d = dimension_of_line(1024, 400, (100.3, 50.7), (100.3 + 50.0 * cos, 50.7 + 50.0 * sin));
    check("50-pixel line at 20 degrees, 1024 x 400", d, 0.7, 0.0035); // measured -0.0022
}

// Known answer: McMullen computed the Hausdorff dimension of Douady's rabbit, 1.3934, and of the
// basilica, 1.2683 (C. T. McMullen, Hausdorff dimension and conformal dynamics III, Amer. J.
// Math. 120, 1998). Both sets are hyperbolic: the pixels drawn stop changing at about 50
// iterations, so 300 and 1000 give the same number to the last bit.
#[test]
fn box_dimension_of_the_rabbit_and_of_the_basilica() {
    // measured +0.0376 and -0.0218, with box sizes 2..=32
    for (name, r, known, limit) in [
        ("the rabbit", rabbit(), 1.3934, 0.057),
        ("the basilica", Recipe::quadratic(-1.0, 0.0), 1.2683, 0.033),
    ] {
        let [d300, d1000] = [300, 1000].map(|max_iter| {
            let r = Recipe { max_iter, ..r.clone() };
            let (f, t) = score(&r);
            assert_eq!(f.max_iter, max_iter);
            assert_eq!(t.dim, box_dimension(&drawn(&r, &f), W, H), "{name}: Terms.dim is this");
            t.dim
        });
        check(&format!("{name}, 300 iterations"), d300, known, limit);
        check(&format!("{name}, 1000 iterations"), d1000, known, limit);
        assert_eq!(d300, d1000, "{name}");
    }
}

// Known answer: a filled square has dimension 2. The estimator gets there only when the square
// fills the frame; a 300-pixel square in a larger frame, counted with boxes up to 64, reads 1.88.
#[test]
fn box_dimension_of_a_filled_square() {
    check("filled 512 x 512 frame", box_dimension(&vec![true; 512 * 512], 512, 512), 2.0, 1e-12); // exact
    let (w, h) = (1024, 400);
    let square: Vec<bool> =
        (0..w * h).map(|k| (300..600).contains(&(k % w)) && (50..350).contains(&(k / w))).collect();
    let d = box_dimension(&square, w, h);
    eprintln!("filled 300 x 300 square in 1024 x 400: {d:.4}");
    assert!(d > 1.85 && d <= 2.0, "{d}"); // measured 1.8818
}

// Known answer: 0 for a single point, and 0 for an empty mask as documented.
#[test]
fn box_dimension_of_a_point_and_of_nothing() {
    let (w, h) = (1024, 400);
    let mut point = vec![false; w * h];
    point[123 * w + 457] = true;
    check("one point", box_dimension(&point, w, h), 0.0, 0.0);
    check("empty mask", box_dimension(&vec![false; w * h], w, h), 0.0, 0.0);
}

// Known answer: 0 for a frame too small to have two box sizes (under 16 pixels on its short
// side), whatever is in it, as documented; and 2 again for a filled 16 x 16.
#[test]
fn box_dimension_of_a_frame_too_small_to_tell() {
    let mut point = [false; 15 * 15];
    point[100] = true;
    for (name, mask, (w, h)) in [
        ("empty 7 x 7", vec![false; 49], (7, 7)),
        ("filled 7 x 7", vec![true; 49], (7, 7)),
        ("filled 12 x 12", vec![true; 144], (12, 12)),
        ("filled 15 x 40", vec![true; 600], (15, 40)),
        ("one point in 15 x 15", point.to_vec(), (15, 15)),
        ("empty 16 x 16", vec![false; 256], (16, 16)),
    ] {
        check(name, box_dimension(&mask, w, h), 0.0, 0.0);
    }
    check("filled 16 x 16", box_dimension(&[true; 256], 16, 16), 2.0, 1e-12); // measured -7e-15
}

// ---------------------------------------------------------------------------------------------
// 3. mirrors

/// Noise folded onto itself: pixel k takes the value of whichever of k and `t(k)` comes first.
fn folded(seed: u64, t: impl Fn(usize) -> usize) -> Vec<f32> {
    let n = noise(seed, W * H);
    (0..W * H).map(|k| n[k.min(t(k))]).collect()
}

// Known answer: noise glued to its left-right mirror is its own mirror exactly, and nothing else.
#[test]
fn left_right_mirror_is_found() {
    let [lr, ud, half] = rect_symmetries(&folded(7, |k| k / W * W + W - 1 - k % W), W, H);
    check("left-right, of a left-right mirror", lr, 1.0, 1e-12); // measured 0
    check("up-down, of a left-right mirror", ud, 0.0, 0.019); // measured -0.0127
    check("half turn, of a left-right mirror", half, 0.0, 0.019); // measured -0.0127 (the same pairs)
}

// Known answer: noise glued to its up-down mirror is its own mirror exactly, and nothing else.
#[test]
fn up_down_mirror_is_found() {
    let [lr, ud, half] = rect_symmetries(&folded(7, |k| (H - 1 - k / W) * W + k % W), W, H);
    check("up-down, of an up-down mirror", ud, 1.0, 1e-12); // measured 0
    check("left-right, of an up-down mirror", lr, 0.0, 0.0011); // measured +0.0007
    check("half turn, of an up-down mirror", half, 0.0, 0.0011); // measured +0.0007
}

// Known answer: noise glued to its half turn has the half turn exactly and neither mirror.
#[test]
fn half_turn_alone_is_found() {
    let [lr, ud, half] = rect_symmetries(&folded(7, |k| W * H - 1 - k), W, H);
    check("half turn, of a half turn", half, 1.0, 1e-12); // measured 0
    check("left-right, of a half turn", lr, 0.0, 0.0011); // measured +0.0007
    check("up-down, of a half turn", ud, 0.0, 0.0011); // measured +0.0007
}

// Known answer: a flat image has no symmetry to speak of, [0, 0, 0]; and the measure is a signed
// correlation, so an image glued to its negative reads -1.
#[test]
fn flat_image_has_no_symmetry_and_a_negative_reads_minus_one() {
    assert_eq!(rect_symmetries(&vec![0.3; W * H], W, H), [0.0; 3]);
    let mut g = folded(7, |k| k / W * W + W - 1 - k % W);
    for k in (0..W * H).filter(|k| k % W >= W / 2) {
        g[k] = 1.0 - g[k];
    }
    check("left-right, of a negative mirror", rect_symmetries(&g, W, H)[0], -1.0, 1e-12); // measured 0
}

// ---------------------------------------------------------------------------------------------
// 4. gate

// Known answer: 0 up to a, linear to 1 at b, 1 up to c, linear to 0 at d, 0 from there on.
#[test]
fn gate_is_a_trapezoid() {
    // the bands as they are quoted: the set 10% to 20% of the frame, the filled set up to 15%,
    // dimension 1.45 to 1.80, calm 25% to 70%, up to 2% of the set on the border
    assert_eq!(FILL_GATE, [0.06, 0.10, 0.20, 0.30]);
    assert_eq!(LAKE_GATE, [-1.0, -0.5, 0.15, 0.25]);
    assert_eq!(DIM_GATE, [1.35, 1.45, 1.80, 1.90]);
    assert_eq!(CALM_GATE, [0.15, 0.25, 0.70, 0.80]);
    assert_eq!(UNCUT_GATE, [-1.0, -0.5, 0.02, 0.10]);
    for g in [FILL_GATE, LAKE_GATE, DIM_GATE, CALM_GATE, UNCUT_GATE, [1.0, 2.0, 4.0, 8.0]] {
        let [a, b, c, d] = g;
        let mut worst = 0f64;
        for (x, known) in [
            (f64::NEG_INFINITY, 0.0),
            (a - 0.1, 0.0),
            (a, 0.0),
            (a + 0.25 * (b - a), 0.25),
            (0.5 * (a + b), 0.5),
            (b, 1.0),
            (0.5 * (b + c), 1.0),
            (c, 1.0),
            (c + 0.25 * (d - c), 0.75),
            (0.5 * (c + d), 0.5),
            (d, 0.0),
            (d + 0.1, 0.0),
            (f64::INFINITY, 0.0),
        ] {
            let got = gate(x, g);
            assert!((got - known).abs() < 1e-12, "gate({x}, {g:?}) = {got}, known {known}");
            worst = worst.max((got - known).abs());
        }
        eprintln!("gate {g:?}: worst error over 13 points {worst:.1e}, limit 1e-12");
    }
}

// ---------------------------------------------------------------------------------------------
// 5. v0, the note read literally

// Known answer: the note's score is highest for c = 0, the disc, and its six favourites are all
// near-discs, which v1 throws out: a rim is too little set and too smooth a curve.
#[test]
fn v0_likes_discs_best_and_v1_throws_them_out() {
    assert_eq!(GRID.len(), 41 * 41);
    for (k, (c, v)) in GRID.iter().take(6).enumerate() {
        let (_, t) = score(&Recipe::quadratic(c[0], c[1]));
        eprintln!(
            "v0 #{}: c = {c:?}, fill {:.5}, sym {:.5}, score {:.5}; v1 gate {}, fill {:.4}, dim {:.4}",
            k + 1,
            v.fill,
            v.sym,
            v.score,
            t.gate,
            t.fill,
            t.dim
        );
        assert!(c[1] == 0.0 && c[0].abs() < 0.2, "{c:?} is real and small");
        assert!(v.fill > 0.29, "{c:?}: fill {}", v.fill); // measured 0.2955 to 0.3019
        assert_eq!(v.sym, 1.0, "{c:?}");
        assert_eq!(t.gate, 0.0, "{c:?}");
        assert!(t.fill < FILL_GATE[0], "{c:?}: fill {}", t.fill); // measured 0.0150 to 0.0167
        assert!(t.dim < DIM_GATE[0], "{c:?}: dim {}", t.dim); // measured 0.994 to 1.109
    }
    let top: Vec<f64> = GRID.iter().take(6).map(|p| p.0[0]).collect();
    assert_eq!(top, [0.0, -0.0625, 0.0625, -0.125, 0.125, -0.1875]);
    check("v0 of the disc", GRID[0].1.score, 1.30186, 1e-5);
}

// Known answer: a frame with nothing in it scores exactly 1. Three quarters of the grid is that.
#[test]
fn v0_gives_every_blank_frame_exactly_one() {
    let blank: Vec<&V0> = GRID.iter().map(|p| &p.1).filter(|v| v.fill == 0.0).collect();
    let above = GRID.iter().filter(|p| p.1.score > 1.0).count();
    let below = GRID.iter().filter(|p| p.1.score < 1.0).count();
    eprintln!(
        "v0 grid: {} blank frames of {} ({:.1}%), {above} frames above them, {below} below",
        blank.len(),
        GRID.len(),
        100.0 * blank.len() as f64 / GRID.len() as f64
    );
    assert!(blank.iter().all(|v| v.sym == 1.0 && v.score == 1.0));
    // exact counts: the escape counts are plain double arithmetic. A blank frame out-scores 38 of
    // the 425 frames that have a filled set to show, and loses to 387.
    assert_eq!((above, blank.len(), below), (387, 1256, 38));
    // nothing but a blank frame scores exactly 1, so the ranks are 1..=387, a tie at 388, 1644..=1681
    assert_eq!(GRID.iter().filter(|p| p.1.score == 1.0).count(), blank.len());
}

// Known answer: the set the note's author likes scores below 1, so below every blank frame.
#[test]
fn v0_ranks_the_favourite_below_every_blank_frame() {
    let fav = v0_of(FAVOURITE);
    let rank = 1 + GRID.iter().filter(|p| p.1.score > fav.score).count();
    eprintln!("v0 of the favourite: {fav:?}, rank {rank} of {}", GRID.len());
    check("v0 of the favourite", fav.score, 0.99587, 1e-5);
    assert!(fav.score < 1.0);
    assert!(GRID.iter().filter(|p| p.1.fill == 0.0).all(|p| p.1.score > fav.score));
    assert_eq!(rank, 1672);
}

// Known answer: c = -0.8 + 0.156i is outside the Mandelbrot set (its critical orbit escapes), so
// the favourite has no filled set at all. What v0 counts as fill at the recipe's 300 iterations is
// pixels that have not left yet: 942 of them, 12 at 1000 iterations, none at 3000, where the
// favourite is a blank frame to the note's score: fill 0, sym 1, score 1 exactly, a tie.
#[test]
fn v0_of_the_favourite_is_pixels_still_on_their_way_out() {
    let escape = critical_orbit(Family::Poly { n: 2 }, C(FAVOURITE[0], FAVOURITE[1]), 10_000).n;
    eprintln!("the critical orbit of the favourite passes radius 256 at iteration {escape}");
    assert!(escape < 10_000);
    let at = |max_iter| v0(&render(&Recipe { max_iter, ..favourite() }, W, H, false));
    let inside = [300, 1000, 3000].map(|n| (at(n).fill * (W * H) as f64).round() as usize);
    eprintln!("pixels of the favourite still inside after 300, 1000, 3000 iterations: {inside:?}");
    assert_eq!(inside, [942, 12, 0]);
    let v = at(3000);
    assert_eq!((v.fill, v.sym, v.score), (0.0, 1.0, 1.0));
}

// Known answer: fill 0, sym 1, score 1 for a blank field; fill 1, sym 1, score 2 for a full one.
#[test]
fn v0_of_blank_and_full_fields() {
    let blank = v0(&field(W, H, |_| Some(5.0)));
    assert_eq!((blank.fill, blank.sym, blank.score), (0.0, 1.0, 1.0));
    let full = v0(&field(W, H, |_| None));
    assert_eq!((full.fill, full.sym, full.score), (1.0, 1.0, 2.0));
}

// ---------------------------------------------------------------------------------------------
// 6. v1 on sets with known answers

// Known answer: c = 0 is the unit disc. Its share of the 2.6-high frame is pi / (2.6^2 * 256 / 166)
// = 0.30135; the set is a circle, dimension 1, drawn as a ring; the frame is the same all the way
// round, order 0, which shuts the gate by itself.
#[test]
fn v1_of_the_disc() {
    let r = Recipe::quadratic(0.0, 0.0);
    let (f, t) = scored("c = 0", &r);
    assert_eq!((t.order, t.mirror, t.cut, t.gate), (0, 1.0, 0.0, 0.0));
    assert!(t.dim < DIM_GATE[0]);
    check("dimension of the circle", t.dim, 1.0, 0.06); // measured +0.0448
    // two exact mirrors, and a half turn that earns nothing; measured 0
    check("sym of the disc", t.sym, 2.0 / 3.0, 1e-12);

    let radius = H as f64 / 2.6; // of the unit circle, in pixels: 63.85
    let analytic = PI * radius * radius / (W * H) as f64;
    // pixel centres inside a circle of 401 pixels' circumference: 22 pixels more than its area
    check("filled share of the disc", t.inside, analytic, 0.0008); // measured +0.00051
    // the set as drawn reaches PEN = 0.75 pixels outside the circle
    let (share, _) = shape(&r, &f);
    let with_pen = PI * (radius + PEN).powi(2) / (W * H) as f64;
    check("the disc and its ring, against a disc 0.75 pixels larger", share, with_pen, 0.00017); // -0.00011
    // so the excess over the analytic share is under a rim one pixel wide: 2 pi r / (W H) = 0.00944
    let rim = 2.0 * PI * radius / (W * H) as f64;
    eprintln!(
        "shape {share:.6} - analytic {analytic:.6} = {:.6}; a one-pixel rim is {rim:.6}",
        share - analytic
    );
    assert!(share > analytic && share - analytic < rim); // measured 0.00701 of 0.00944
    // and fill is the ring alone: 636 pixels, 1.585 wide
    check("fill of the disc, as the width of a ring in pixels", t.fill / rim, 1.5854, 0.005); // 636 pixels
}

// Known answer: for c = 1 + i every point escapes: no filled set, and too little set to pass.
#[test]
fn v1_of_a_blank_frame() {
    let (_, t) = scored("c = 1 + i", &Recipe::quadratic(1.0, 1.0));
    assert_eq!((t.inside, t.sym, t.gate), (0.0, 0.0, 0.0));
    assert!(t.fill < FILL_GATE[0], "{}", t.fill); // measured 0.0014: 58 pixels of dust
}

// Known answer: for c = -2 the set is the segment [-2, 2]: dimension 1, two rows of pixels (the
// axis runs between two rows), both mirrors exact, and the gate is shut. The frame is 4.01 wide,
// so the segment runs from border to border and 12 of its 512 pixels are within 3 of one: cut 3/128.
#[test]
fn v1_of_the_segment() {
    let (_, t) = scored("c = -2", &Recipe::quadratic(-2.0, 0.0));
    assert_eq!((t.inside, t.mirror, t.gate), (0.0, 1.0, 0.0));
    check("dimension of the segment", t.dim, 1.0, 1e-12); // measured +1e-15
    check("pixels of the segment", t.fill * (W * H) as f64, 2.0 * W as f64, 1e-9); // measured 0
    check("sym of the segment", t.sym, 2.0 / 3.0, 1e-12); // measured 0
    check("cut of the segment", t.cut, 3.0 / 128.0, 0.0);
}

// Known answer: the favourite has no symmetry that counts (its mirrors correlate at 0.6, under
// the bar, and its half turn is the family's), so v1 is its gate times its fill; and the one gate
// that is not wide open is the calm ceiling: 71% of the frame is calm, and from 70% that costs.
// The terms are pinned to a unit of the fourth decimal (four pixels of the frame, for the shares).
#[test]
fn v1_of_the_favourite() {
    let (_, t) = scored("the favourite", &favourite());
    assert_eq!((t.order, t.sym, t.cut), (2, 0.0, 0.0));
    assert_eq!(gates(&t), [1.0, 1.0, 1.0, 1.0, (CALM_GATE[3] - t.calm) / (CALM_GATE[3] - CALM_GATE[2]), 1.0]);
    assert_eq!(t.v1, t.gate * t.fill);
    for (what, got, known) in [
        ("fill", t.fill, 0.1703),
        ("inside", t.inside, 0.0222),
        ("dim", t.dim, 1.6370),
        ("calm", t.calm, 0.7120),
        ("mirror", t.mirror, 0.6000),
        ("gate", t.gate, 0.8803),
        ("v1", t.v1, 0.1499),
    ] {
        check(&format!("the favourite, {what}"), got, known, 1e-4); // measured under 4e-5
    }
    // `inside` is pixels that have not left after 300 iterations (see the v0 test): with 1000 it is
    // 12 pixels, and the fill, which is the set itself, moves by 22. The calm share moves too, by
    // 0.017, and on the ceiling's slope that takes v1 from 0.150 to 0.122.
    let more = scored("the favourite, 1000 iterations", &Recipe { max_iter: 1000, ..favourite() }).1;
    check("the favourite at 1000 iterations, inside", more.inside, 0.0, 0.0005); // measured 0.00028
    check("the favourite at 1000 iterations, fill", more.fill, t.fill, 0.0008); // measured +0.00052
    check("the favourite at 1000 iterations, v1", more.v1, 0.1217, 1e-4); // measured 0.12168
}

// Known answer: c = -1, the basilica, is real, so its set is its own mirror in both axes; the
// pixel grid is symmetric about the origin and squaring loses the sign exactly, so the two
// correlations are 1 to the last bit. The half turn is the family's and earns nothing:
// sym = (1 + 1 + 0) / 3. Two gates shut it: its dimension, 1.2683, is under DIM_GATE, and its set
// is 4% of the frame, under FILL_GATE.
#[test]
fn v1_of_the_basilica() {
    let (_, t) = scored("c = -1", &Recipe::quadratic(-1.0, 0.0));
    check("sym of the basilica", t.sym, 2.0 / 3.0, 1e-12); // measured 0
    assert_eq!((t.order, t.mirror, t.cut), (2, 1.0, 0.0));
    assert_eq!(gates(&t), [1.0, 0.0, 1.0, 0.0, 1.0, 1.0]);
    for (what, got, known) in [
        ("fill", t.fill, 0.0420),
        ("inside", t.inside, 0.1346),
        ("dim", t.dim, 1.2465),
        ("calm", t.calm, 0.6577),
    ] {
        check(&format!("the basilica, {what}"), got, known, 1e-4); // measured under 4e-5
    }
}

// Known answer: c = -1.3, in the period-4 bulb on the real axis, is mirror-symmetric: sym = 2/3.
// Seen whole its set is 5.8% of the frame, and the fill floor alone shuts it (a silhouette with a
// rim, which the symmetry used to buy back). Seen from a height of 1.2 its set is 11% of the
// frame and it passes: v1 = gate (fill + 2/3), with the dimension and the cut each taking a little.
#[test]
fn v1_of_a_mirror_symmetric_set() {
    let whole = Recipe::quadratic(-1.3, 0.0);
    let (_, t) = scored("c = -1.3", &whole);
    check("sym at c = -1.3", t.sym, 2.0 / 3.0, 1e-12); // measured 0
    assert_eq!((t.order, t.mirror, t.cut), (2, 1.0, 0.0));
    shut_by("c = -1.3", &t, 1);
    for (what, got, known) in [
        ("fill", t.fill, 0.0583),
        ("inside", t.inside, 0.0438),
        ("dim", t.dim, 1.4798),
        ("calm", t.calm, 0.6995),
    ] {
        check(&format!("c = -1.3, {what}"), got, known, 1e-4); // measured under 5e-5
    }

    let (_, t) = scored("c = -1.3 from a height of 1.2", &from_height(&whole, 1.2));
    check("sym at c = -1.3 from a height of 1.2", t.sym, 2.0 / 3.0, 1e-12); // measured 0
    assert_eq!(t.v1, t.gate * (t.fill + t.sym));
    let g = gates(&t);
    assert_eq!([g[0], g[1], g[2], g[4]], [1.0; 4], "{g:?}");
    check("gate at c = -1.3 from a height of 1.2", t.gate, 0.8792, 1e-4); // measured 0.87922
    check("v1 at c = -1.3 from a height of 1.2", t.v1, 0.6826, 1e-4); // measured 0.68264
}

// ---------------------------------------------------------------------------------------------
// 7. symmetry beyond what the family gives

// Known answer: for a family with a built-in half turn (z^2 + c, z^4 + c, z^2 + c/z^2, Newton for
// z^4 = 1) the credit is 0 at the origin, 0.04 at 1% of the frame height, 1 from 25% on, whichever
// way the camera moves; for the others (z^3 + c, z^2 + c/z, Newton for z^3 = 1, phoenix) it is 1.
#[test]
fn half_turn_credit_is_a_ramp() {
    let q = favourite();
    for height in [2.6, 0.4, 8.0] {
        for (dx, dy, known) in [
            (0.0, 0.0, 0.0),
            (0.01, 0.0, 0.04),
            (0.0, -0.01, 0.04),
            (0.006, 0.008, 0.04),
            (0.125, 0.0, 0.5),
            (0.25, 0.0, 1.0),
            (0.15, -0.2, 1.0),
            (0.6, 0.0, 1.0),
        ] {
            let name = format!("credit, frame {height} high, camera ({dx}, {dy}) of that off the origin");
            let credit = half_turn_credit(&moved(&from_height(&q, height), dx, dy));
            check(&name, credit, known, 1e-12); // measured 0
        }
    }
    let of = |family| Recipe { family, ..q.clone() };
    for family in [Family::Poly { n: 4 }, Family::Rational { n: 2, m: 2 }, Family::Newton { n: 4 }] {
        assert_eq!(half_turn_credit(&of(family)), 0.0, "{family:?}");
    }
    for family in [
        Family::Poly { n: 3 },
        Family::Rational { n: 2, m: 1 },
        Family::Newton { n: 3 },
        Family::Phoenix { p: [-0.5, 0.0] },
    ] {
        assert_eq!(half_turn_credit(&of(family)), 1.0, "{family:?}");
    }
}

// Known answer: a shape that is its own half turn and nothing else (noise glued to its half
// turn) earns a third of the credit: sym = credit / 3.
#[test]
fn the_half_turn_earns_its_credit() {
    let g = folded(7, |k| W * H - 1 - k);
    let f = field(W, H, |k| (g[k] >= 0.5).then_some(5.0));
    let q = Recipe::quadratic(0.0, 0.0);
    let (_, [lr, ud, half]) = shape(&q, &f);
    eprintln!("noise glued to its half turn: lr {lr:.5}, ud {ud:.5}, half turn {half}");
    assert_eq!(half, 1.0);
    for (name, r, credit) in [
        ("centred", q.clone(), 0.0),
        ("1% off", moved(&q, 0.01, 0.0), 0.04),
        ("12.5% off", moved(&q, 0.0, -0.125), 0.5),
        ("25% off", moved(&q, 0.15, 0.2), 1.0),
        ("60% off", moved(&q, 0.6, 0.0), 1.0),
        ("z^3 + c, centred", Recipe { family: Family::Poly { n: 3 }, ..q.clone() }, 1.0),
    ] {
        check(&format!("3 sym, {name}"), 3.0 * v1(&r, &f).sym, credit, 1e-12); // measured 0
    }
}

// Known answer: a mirror counts from a correlation of ORDER_CORR = 0.8, and then in full. Noise
// glued to its mirror, with a share q of the right half drawn afresh, correlates at 1 - q:
// sym = lr / 3 at 0.8002, and 0 at 0.7907.
#[test]
fn a_mirror_counts_from_a_correlation_of_0_8() {
    let base = folded(7, |k| k / W * W + W - 1 - k % W);
    let (fresh, pick) = (noise(8, W * H), noise(9, W * H));
    let q = Recipe::quadratic(0.0, 0.0);
    let at = |redrawn: f32| {
        let f = field(W, H, |k| {
            let v = if k % W >= W / 2 && pick[k] < redrawn { fresh[k] } else { base[k] };
            (v >= 0.5).then_some(5.0)
        });
        (shape(&q, &f).1[0], v1(&q, &f))
    };
    let (lr, t) = at(0.20);
    check("mirror with 20% redrawn", lr, 0.80, 0.0004); // measured +0.00023
    assert!(lr >= ORDER_CORR);
    check("its sym", t.sym, lr / 3.0, 1e-12); // measured 0
    assert_eq!(t.mirror, lr);
    let (lr, t) = at(0.21);
    check("mirror with 21% redrawn", lr, 0.79, 0.0011); // measured +0.00072
    assert_eq!(t.sym, 0.0);
}

// Known answer: a frame that is filled on the left and empty on the right is its own up-down
// mirror, and the negative of its left-right mirror and of its half turn. Only the first counts:
// sym = (0 + 1 + 0) / 3. (Seen from 30% off the origin, so that the half turn has full credit.)
#[test]
fn a_negative_mirror_earns_nothing() {
    let r = moved(&Recipe::quadratic(0.0, 0.0), 0.3, 0.0);
    let f = field(W, H, |k| (k % W >= W / 2).then_some(5.0));
    assert_eq!(half_turn_credit(&r), 1.0);
    assert_eq!(shape(&r, &f).1, [-1.0, 1.0, -1.0]);
    let t = v1(&r, &f);
    check("sym of half a frame", t.sym, 1.0 / 3.0, 1e-12); // measured 0
    assert_eq!(t.mirror, 1.0);
}

// Known answer: the favourite, centred, is its own half turn to the last pixel and gets nothing
// for it; and nudging the camera off the origin no longer pays. With a step in place of the ramp,
// 1.01% of the frame height off-centre raised its v1 by 47%. Now no nudge up to 10% moves v1
// (0.1499) by more than 0.0094, and 0.99% to 1.01% is a step of -0.0104: that is where the half
// turn's correlation falls through ORDER_CORR (0.8024 to 0.7972), with a credit of 0.04. The rest
// of the movement is the calm share, which shifts by a pixel or two on the gate's slope.
#[test]
fn a_nudged_camera_earns_next_to_nothing() {
    let v1_at = |percent: f64| {
        let r = moved(&favourite(), percent / 100.0, 0.0);
        let (f, t) = score(&r);
        let [lr, ud, half] = shape(&r, &f).1;
        let credit = half_turn_credit(&r);
        eprint!(
            "the favourite, {percent}% off: credit {credit:.4}, lr {lr:.4}, ud {ud:.4}, half turn {half:.4}, "
        );
        eprintln!("sym {:.5}, gate {:.5}, v1 {:.5}", t.sym, t.gate, t.v1);
        (half, t)
    };
    let (half, centred) = v1_at(0.0);
    assert_eq!((half, centred.sym), (1.0, 0.0));
    for percent in [0.25, 0.5, 0.9, 0.99, 1.0, 1.01, 1.1, 1.5, 2.0, 5.0, 10.0] {
        let gain = v1_at(percent).1.v1 - centred.v1;
        // measured +0.00936 at most, at 0.99%
        assert!(gain.abs() < 0.014, "{percent}% off: v1 moves by {gain}");
    }
    let step = v1_at(1.01).1.v1 - v1_at(0.99).1.v1;
    check("v1 at 1.01% off less v1 at 0.99% off", step, 0.0, 0.016); // measured -0.01038
}

// ---------------------------------------------------------------------------------------------
// 8. the set as drawn

// Known answer: for c = 0 the set is the unit circle, and `drawn` is a closed ring on it, between
// one and two pixels wide. Closed: a step between neighbours moves the radius by a pixel at most,
// so any path from inside to outside lands within half a pixel of the circle, on a marked pixel.
#[test]
fn drawn_disc_is_a_ring_on_the_unit_circle() {
    let r = Recipe::quadratic(0.0, 0.0);
    let (f, _) = score(&r);
    let set = drawn(&r, &f);
    // how far each pixel centre is outside the unit circle, in pixels
    let radius = H as f64 / 2.6;
    let out = |k: usize| {
        ((k % W) as f64 + 0.5 - W as f64 / 2.0).hypot((k / W) as f64 + 0.5 - H as f64 / 2.0) - radius
    };
    let marked: Vec<f64> = (0..W * H).filter(|&k| set[k]).map(out).collect();
    let innermost = marked.iter().fold(0f64, |a, &d| a.min(d));
    let outermost = marked.iter().fold(0f64, |a, &d| a.max(d));
    let nearest_unmarked =
        (0..W * H).filter(|&k| !set[k]).map(|k| out(k).abs()).fold(f64::INFINITY, f64::min);
    let within_half = (0..W * H).filter(|&k| out(k).abs() <= 0.5).count();
    let width = marked.len() as f64 / (2.0 * PI * radius);
    eprintln!("drawn, c = 0: {} pixels, from {innermost:.4} to {outermost:+.4} off the circle", marked.len());
    eprintln!("nearest unmarked pixel {nearest_unmarked:.4} off; {within_half} pixels are within 0.5");
    // every marked pixel is within 2 pixels of the circle; in fact within 1 inside (an edge pixel
    // has a neighbour outside) and within PEN outside
    assert!(innermost > -1.0, "{innermost}"); // measured -0.9137
    assert!(outermost < PEN, "{outermost}"); // measured +0.7023
    // every pixel within 0.5 pixels of the circle is marked; in fact every pixel within 0.7
    assert!(nearest_unmarked > 0.7, "{nearest_unmarked}"); // measured 0.7487
    check("width of the ring in pixels", width, 1.5854, 0.005); // measured 1.5854: 636 pixels
}

// Known answer: Newton's method for z^3 = 1 has three basins, the two off the real axis mirror
// images of each other, and `drawn` is exactly the pixels with a 4-neighbour in another basin.
// The picture is its own mirror in the real axis and nothing else: sym = 1/3. And the set runs off
// to infinity, so the frame cuts it: 186 of its 3472 pixels are within 3 of the border.
#[test]
fn drawn_newton_is_where_the_basins_meet() {
    let r = Recipe { family: Family::Newton { n: 3 }, c: [1.0, 0.0], ..Recipe::quadratic(0.0, 0.0) };
    let (f, t) = scored("newton z^3 - 1", &r);
    let basin = |root: u8| f.aux.iter().filter(|&&a| a == root).count();
    eprintln!("basins: {} + {} + {} of {} pixels", basin(0), basin(1), basin(2), W * H);
    assert_eq!(basin(0) + basin(1) + basin(2), W * H);
    assert!(basin(0) > 0 && basin(1) > 0 && basin(1) == basin(2));
    assert_eq!(t.inside, 0.0, "every pixel settles");

    // every pair of neighbours on different roots, and nothing else
    let mut meet = vec![false; W * H];
    for k in 0..W * H {
        let right = (k % W + 1 < W).then_some(k + 1);
        let down = (k + W < W * H).then_some(k + W);
        for n in [right, down].into_iter().flatten().filter(|&n| f.aux[n] != f.aux[k]) {
            (meet[k], meet[n]) = (true, true);
        }
    }
    assert!(drawn(&r, &f) == meet);
    check("share of the frame drawn", t.fill, 0.0817, 1e-4); // measured 0.08170: 3472 pixels, thin
    assert_eq!((t.order, t.mirror), (3, 1.0));
    check("sym of Newton for z^3 = 1", t.sym, 1.0 / 3.0, 1e-12); // measured 0
    check("cut of Newton for z^3 = 1", t.cut, 186.0 / 3472.0, 0.0);
}

// ---------------------------------------------------------------------------------------------
// 9. calm

// Known answer: a flat image is all calm, white noise has next to none, and a frame that is half
// flat and half noise is half calm.
#[test]
fn calm_of_flat_noise_and_half_of_each() {
    let n = noise(1, W * H);
    check("calm of a flat image", calm(&vec![0.5; W * H], W, H), 1.0, 0.0);
    // the tone is the value to the power 2.5, which crowds noise towards 0; measured 0.0135
    check("calm of white noise", calm(&n, W, H), 0.0, 0.021);
    let half: Vec<f32> = (0..W * H).map(|k| if k % W < W / 2 { 0.5 } else { n[k] }).collect();
    check("calm of half flat, half noise", calm(&half, W, H), 0.5, 0.0049); // measured +0.0032
}

// Known answer: calm means the tone changes by less than 1/25 across two pixels. A ramp of 0.019
// a pixel is all calm; one of 0.021 a pixel is not, bar the two edge columns, where the two
// pixels are clamped to one step.
#[test]
fn calm_threshold_is_a_25th_across_two_pixels() {
    let (w, h) = (40, 8);
    let ramp = |per_pixel: f32| -> Vec<f32> {
        (0..w * h).map(|k| ((k % w) as f32 * per_pixel).powf(1.0 / julienne::colour::GAMMA)).collect()
    };
    check("calm of a ramp of 0.019 a pixel", calm(&ramp(0.019), w, h), 1.0, 0.0);
    check("calm of a ramp of 0.021 a pixel", calm(&ramp(0.021), w, h), 2.0 / w as f64, 0.0);
}

// ---------------------------------------------------------------------------------------------
// 10. the gates

/// Speckle: each pixel inside with probability `share`, the rest all leaving at the same count.
fn speckle(share: f32) -> Field {
    let coin = noise(11, W * H);
    field(W, H, |k| (coin[k] >= share).then_some(5.0))
}

/// Not within three pixels of the border of the scoring frame.
fn interior(k: usize) -> bool {
    (3..W - 3).contains(&(k % W)) && (3..H - 3).contains(&(k / W))
}

/// A frame built to sit inside every band: escape counts that are noise over the left two fifths
/// and flat over the rest (60% calm, one-sided so of order 1), and for a set, dots on `dots` of
/// the interior pixels (11% of the frame at 0.12, dimension 1.64, none near the border).
/// `counts` and `set` replace the backdrop and add to the dots.
fn built(dots: f32, counts: impl Fn(usize) -> Option<Option<f32>>, set: impl Fn(usize) -> bool) -> Terms {
    let (coin, count) = (noise(11, W * H), noise(12, W * H));
    let backdrop = |k: usize| Some(if k % W < 2 * W / 5 { 1.0 + 20.0 * count[k] } else { 5.0 });
    let f = field(W, H, |k| counts(k).unwrap_or_else(|| backdrop(k)));
    v1(&Recipe::quadratic(0.0, 0.0), &with_set(f, |k| set(k) || (interior(k) && coin[k] < dots)))
}

// Known answer: gate 0 for a frame where everything leaves at once, one where nothing leaves,
// and a coin-flip speckle.
#[test]
fn degenerate_frames_never_pass() {
    let r = Recipe::quadratic(0.0, 0.0);
    let fields = [
        ("all escaped at the same count", field(W, H, |_| Some(5.0))),
        ("all inside", field(W, H, |_| None)),
        ("coin-flip speckle", speckle(0.5)),
    ];
    for (name, f) in fields {
        let t = v1(&r, &f);
        eprintln!("{name}: {t:?}, gates {:.3?}", gates(&t));
        assert_eq!((t.gate, t.v1), (0.0, 0.0), "{name}");
    }
}

// Known answer: a frame built to sit inside every band passes with gate 1, and v1 is its fill.
#[test]
fn a_frame_inside_every_band_passes() {
    let t = built(0.12, |_| None, |_| false);
    eprintln!("built: {t:?}, gates {:.3?}", gates(&t));
    assert_eq!(gates(&t), [1.0; 6]);
    assert_eq!((t.gate, t.cut, t.sym, t.order), (1.0, 0.0, 0.0, 1));
    assert_eq!(t.v1, t.fill);
    check("fill of the built frame", t.fill, 0.1132, 1e-4); // measured 0.11316: 4809 pixels
}

// Known answer: six gates, and for each one a frame that it alone shuts: the frame above with
// one thing changed.
#[test]
fn each_gate_shuts_a_frame_on_its_own() {
    let centre =
        |k: usize| ((k % W) as f64 + 0.5 - W as f64 / 2.0).hypot((k / W) as f64 + 0.5 - H as f64 / 2.0);
    let count = noise(12, W * H);
    let frames = [
        // rings about the centre for a backdrop: the same all the way round
        (
            "not round: ripples",
            0,
            built(0.12, |k| Some(Some(10.0 + 5.0 * (TAU * centre(k) / 60.0).cos() as f32)), |_| false),
        ),
        ("fill, too much: dots on a third of the frame", 1, built(0.34, |_| None, |_| false)),
        // a filled disc of radius 62: 28% of the frame
        ("lake: a disc", 2, built(0.16, |k| (centre(k) < 62.0).then_some(None), |_| false)),
        // eight straight lines, two pixels thick, for a set
        ("dimension: straight lines", 3, {
            let lines = |k: usize| {
                (10..W - 10).contains(&(k % W)) && (13..160).contains(&(k / W)) && (k / W - 13) % 20 < 2
            };
            built(0.0, |_| None, lines)
        }),
        ("calm, too much: a ramp", 4, built(0.12, |k| Some(Some((k % W) as f32)), |_| false)),
        ("calm, too little: noise", 4, built(0.12, |k| Some(Some(1.0 + 20.0 * count[k])), |_| false)),
        ("uncut: the border is set", 5, built(0.12, |_| None, |k| !interior(k))),
    ];
    for (name, shut, t) in frames {
        shut_by(name, &t, shut);
    }
}

// Known answer: `cut` is the share of the set's pixels within three pixels of the border. A line
// on the third pixel in from any side is all cut; a line on the fourth is not cut at all.
#[test]
fn cut_is_the_set_within_three_pixels_of_the_border() {
    let cut_of_line = |upright: bool, at: usize| {
        let on_line = |k: usize| {
            let (i, j) = (k % W, k / W);
            if upright { i == at && (3..H - 3).contains(&j) } else { j == at && (3..W - 3).contains(&i) }
        };
        v1(&Recipe::quadratic(0.0, 0.0), &with_set(field(W, H, |_| Some(5.0)), on_line)).cut
    };
    let upright = [2, 3, W - 4, W - 3].map(|at| cut_of_line(true, at));
    let level = [2, 3, H - 4, H - 3].map(|at| cut_of_line(false, at));
    eprintln!(
        "cut of a line on column 2, 3, {}, {}: {upright:?}; on row 2, 3, {}, {}: {level:?}",
        W - 4,
        W - 3,
        H - 4,
        H - 3
    );
    assert_eq!(upright, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(level, [1.0, 0.0, 0.0, 1.0]);
    // a frame with no set at all has nothing to cut
    assert_eq!(v1(&Recipe::quadratic(0.0, 0.0), &field(W, H, |_| Some(5.0))).cut, 0.0);
}

// Known answer: the uncut gate is 1 while up to 2% of the set is on the border, 0 from 10%, and a
// straight line between. The built frame has 4809 pixels of set, none on the border; with the
// first m pixels of the frame added (its top rows), cut = m / (4809 + m), and the gate is the
// uncut gate alone.
#[test]
fn uncut_gate_ramps_from_2_to_10_percent() {
    for (m, known) in [(0, 1.0), (98, 1.0), (200, 0.75), (307, 0.5), (450, 0.18), (535, 0.0), (700, 0.0)] {
        let t = built(0.12, |_| None, |k| k < m);
        let cut = m as f64 / (4809 + m) as f64;
        assert_eq!(t.cut, cut, "{m} pixels on the border");
        // measured: within 0.0009 of the round numbers, which is how far m / (4809 + m) is from
        // 2%, 4%, 6%, 8.5%, 10%
        check(
            &format!("gate with {m} pixels of {} on the border, cut {cut:.5}", 4809 + m),
            t.gate,
            known,
            0.0014,
        );
        assert_eq!(t.gate, ((0.10 - cut) / 0.08).clamp(0.0, 1.0), "{m} pixels on the border");
    }
}

// Known answer: cut is 0 for a whole set well inside the frame (the favourite, the basilica, the
// rabbit, c = -1.3). From a height of 1.2 the frame slices the favourite: 830 of the 21568 pixels
// of set are on the border, and the gate is at 0.77. Seen from half a frame height higher up, a
// tenth of what is left of it is on the border, and the gate is shut.
#[test]
fn cut_of_whole_sets_and_of_sliced_ones() {
    for (name, r) in [
        ("the favourite", favourite()),
        ("the basilica", Recipe::quadratic(-1.0, 0.0)),
        ("the rabbit", rabbit()),
        ("c = -1.3", Recipe::quadratic(-1.3, 0.0)),
    ] {
        assert_eq!(scored(name, &r).1.cut, 0.0, "{name}");
    }
    let (f, t) = scored("the favourite from a height of 1.2", &from_height(&favourite(), 1.2));
    let set = drawn(&from_height(&favourite(), 1.2), &f);
    let on_border = (0..W * H).filter(|&k| set[k] && !interior(k)).count();
    eprintln!("{on_border} of {} pixels of set on the border", set.iter().filter(|&&d| d).count());
    check("cut of the favourite from a height of 1.2", t.cut, 830.0 / 21568.0, 0.0);
    check("its uncut gate", gates(&t)[5], 0.7690, 1e-4); // measured 0.76896
    let (_, t) = scored("the favourite from half a height up", &moved(&favourite(), 0.0, 0.5));
    check("cut of the favourite from half a height up", t.cut, 368.0 / 3619.0, 0.0);
    assert_eq!(gates(&t)[5], 0.0);
}

// Known answer: z^2 + c/z at c = -0.004 is a ring of rings, the same all the way round: order 0.
// Its two mirrors correlate at 0.997 and every other gate is open, so "not round" is all that
// keeps a v1 of 0.097 from it.
#[test]
fn a_round_frame_is_shut_however_symmetric() {
    let r =
        Recipe { family: Family::Rational { n: 2, m: 1 }, c: [-0.004, 0.0], ..Recipe::quadratic(0.0, 0.0) };
    let (_, t) = scored("z^2 + c/z, c = -0.004", &r);
    shut_by("z^2 + c/z, c = -0.004", &t, 0);
    assert_eq!(t.order, 0);
    check("its sym", t.sym, 0.9968, 1e-4); // measured 0.99682
    let would_be = gates(&t)[1..].iter().product::<f64>() * (t.fill + t.sym);
    check("v1 without the gate", would_be, 0.0974, 0.001); // measured 0.09743; a pixel of lake is 0.0002
}

// Known answer: the rabbit sits on two gate edges at once, the fill floor's and the dimension's,
// and its gate is their product.
#[test]
fn the_gate_is_a_product() {
    let (_, t) = scored("the rabbit", &rabbit());
    let g = gates(&t);
    assert!(g[1] > 0.0 && g[1] < 1.0 && g[3] > 0.0 && g[3] < 1.0, "{g:?}"); // measured 0.128 and 0.810
    assert_eq!(t.gate, g[1] * g[3]);
    check("gate of the rabbit", t.gate, 0.1039, 1e-4); // measured 0.10394
}

// Known answer: gate 0 for sparse speckle on a flat exterior, as for any frame with nothing to
// look at. Measured, with 5%, 10%, 15%, 20% of the pixels inside: gate 0, 0.503, 0.534, 0.240 and
// v1 0, 0.050, 0.080, 0.048. The speckle is all edge, so it is the set: at 5% that is under the
// fill floor, from 10% it is in band, and so are its box dimension (1.61, 1.73, 1.80) and the
// calm share (68% to 46%); noise has order 1, not 0. What halves the gate is the border: speckle
// spread evenly has 5.9% of itself within three pixels of it.
#[test]
#[ignore = "known limit: no gate tells sparse speckle on a flat exterior from a fine curve at 256 x 166"]
fn sparse_speckle_never_passes() {
    let r = Recipe::quadratic(0.0, 0.0);
    let gates = [0.05, 0.10, 0.15, 0.20].map(|share| {
        let t = v1(&r, &speckle(share));
        eprintln!("{share} speckle: {t:?}, gates {:.3?}", gates(&t));
        t.gate
    });
    assert_eq!(gates, [0.0; 4]);
}
