//! How good a frame is, according to a note from 2022 and according to what had to be added to it.
//!
//! The note: beauty = the number of positive pixels + the symmetries of the image. [`v0`] is that,
//! read literally. Its maximum is a disc, three frames in four of a grid over z^2 + c are blank
//! and tie at exactly 1, and a blank frame outranks the set the note's author likes best
//! (tests/score.rs pins all three), so [`v1`] keeps the two terms and puts them behind gates.
//!
//! Everything here reads the field, never the colours.

use crate::colour::Tone;
use crate::recipe::Recipe;
use crate::render::Field;
use serde::{Deserialize, Serialize};

/// Frames are scored at this size: the aspect of a 3456 x 2234 screen.
pub const W: usize = 256;
pub const H: usize = 166;

// ---------------------------------------------------------------------------------------------
// v0: the note, verbatim

#[derive(Clone, Copy, Debug)]
pub struct V0 {
    /// Share of pixels in the filled set.
    pub fill: f64,
    /// Mean, over the three symmetries a rectangle has (left-right, up-down, half turn), of the
    /// share of pixels that agree with their image.
    pub sym: f64,
    pub score: f64,
}

pub fn v0(f: &Field) -> V0 {
    let mask: Vec<bool> = (0..f.n.len()).map(|k| f.inside(k)).collect();
    let n = mask.len() as f64;
    let fill = mask.iter().filter(|&&m| m).count() as f64 / n;
    let agree = |t: fn(usize, usize, usize, usize) -> (usize, usize)| {
        let same = (0..mask.len())
            .filter(|&k| {
                let (i, j) = t(k % f.w, k / f.w, f.w, f.h);
                mask[k] == mask[j * f.w + i]
            })
            .count();
        same as f64 / n
    };
    let sym = (agree(flip_h) + agree(flip_v) + agree(turn)) / 3.0;
    V0 { fill, sym, score: fill + sym }
}

fn flip_h(i: usize, j: usize, w: usize, _h: usize) -> (usize, usize) {
    (w - 1 - i, j)
}
fn flip_v(i: usize, j: usize, _w: usize, h: usize) -> (usize, usize) {
    (i, h - 1 - j)
}
fn turn(i: usize, j: usize, w: usize, h: usize) -> (usize, usize) {
    (w - 1 - i, h - 1 - j)
}

/// A parameter the author of the note is on record as liking: his 2023 script draws it.
pub const FAVOURITE: [f64; 2] = [-0.8, 0.156];

/// v0 of the whole set of z^2 + c.
pub fn v0_of(c: [f64; 2]) -> V0 {
    v0(&crate::render::render(&Recipe::quadratic(c[0], c[1]), W, H, false))
}

/// v0 over a 41 x 41 grid of c (-2 to 0.5 by -1.25 to 1.25, steps of 1/16, so 0 is on it),
/// best first. This is the experiment that shows what the note's score wants.
pub fn v0_grid() -> Vec<([f64; 2], V0)> {
    use rayon::prelude::*;
    let mut picks: Vec<([f64; 2], V0)> = (0..41 * 41)
        .into_par_iter()
        .map(|k| {
            let c = [-2.0 + (k % 41) as f64 / 16.0, -1.25 + (k / 41) as f64 / 16.0];
            (c, v0_of(c))
        })
        .collect();
    // ties (every blank frame scores exactly 1) stay in grid order
    picks.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    picks
}

// ---------------------------------------------------------------------------------------------
// pieces of v1

/// The field as the eye gets it: each pixel's rank among the resolved pixels, 0 (fastest to
/// leave) to 1 (slowest), and 1 for pixels that never resolve.
pub fn ranked(f: &Field) -> Vec<f32> {
    let tone = Tone::new(f);
    (0..f.mu.len()).map(|k| if f.inside(k) { 1.0 } else { tone.rank(f.mu[k]) }).collect()
}

/// A pixel holds a piece of the Julia set when the set comes within this many pixels of its
/// centre by the distance estimate: just over half a diagonal.
pub const PEN: f64 = 0.75;

/// The Julia set as pixels: the edge of the filled set, every escaping pixel the set passes
/// through, and (Newton has neither interior nor distance estimate) every pixel whose neighbour
/// settles on a different root.
pub fn drawn(r: &Recipe, f: &Field) -> Vec<bool> {
    let (w, h) = (f.w, f.h);
    let pen = (PEN * r.view.height / h as f64) as f32;
    let inside: Vec<bool> = (0..w * h).map(|k| f.inside(k)).collect();
    let edge = boundary(&inside, w, h);
    (0..w * h)
        .map(|k| {
            let (i, j) = (k % w, k / w);
            edge[k]
                || (!inside[k] && f.de[k] < pen)
                || (i > 0 && f.aux[k - 1] != f.aux[k])
                || (i + 1 < w && f.aux[k + 1] != f.aux[k])
                || (j > 0 && f.aux[k - w] != f.aux[k])
                || (j + 1 < h && f.aux[k + w] != f.aux[k])
        })
        .collect()
}

/// Pixels of a mask that touch its complement (4-neighbours).
pub fn boundary(mask: &[bool], w: usize, h: usize) -> Vec<bool> {
    (0..w * h)
        .map(|k| {
            let (i, j) = (k % w, k / w);
            mask[k]
                && ((i > 0 && !mask[k - 1])
                    || (i + 1 < w && !mask[k + 1])
                    || (j > 0 && !mask[k - w])
                    || (j + 1 < h && !mask[k + w]))
        })
        .collect()
}

/// Box-counting dimension of the marked pixels: the slope of log(number of occupied boxes) against
/// log(1 / box size), by least squares over box sizes 2, 4, 8, ... up to a quarter of the short side.
/// Returns 0 for an empty mask and for a frame too small to have two box sizes. It is an estimator:
/// right to 0.05 on curves that span the frame, and low for a figure that takes a small part of it
/// (a 50-pixel line in a 1024-pixel frame reads 0.7), because the big boxes stop seeing it.
pub fn box_dimension(mask: &[bool], w: usize, h: usize) -> f64 {
    let mut pts = Vec::new();
    let mut s = 2;
    while s <= w.min(h) / 4 {
        let (bw, bh) = (w.div_ceil(s), h.div_ceil(s));
        let mut seen = vec![false; bw * bh];
        for k in (0..w * h).filter(|&k| mask[k]) {
            seen[(k / w / s) * bw + (k % w) / s] = true;
        }
        let n = seen.iter().filter(|&&b| b).count();
        if n == 0 {
            return 0.0;
        }
        pts.push((-(s as f64).ln(), (n as f64).ln()));
        s *= 2;
    }
    if pts.len() < 2 {
        // a frame under 16 pixels on its short side has fewer than two box sizes: no slope to speak of
        return 0.0;
    }
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (sxx, sxy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 * p.0, a.1 + p.0 * p.1));
    (n * sxy - sx * sy) / (n * sxx - sx * sx)
}

/// Pearson correlation of an image with itself under a pixel permutation; 0 for a flat image.
fn self_correlation(
    g: &[f32],
    w: usize,
    h: usize,
    t: fn(usize, usize, usize, usize) -> (usize, usize),
) -> f64 {
    let n = g.len() as f64;
    let mean = g.iter().map(|&v| v as f64).sum::<f64>() / n;
    let var = g.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>();
    if var < 1e-9 * n {
        return 0.0;
    }
    let cov: f64 = (0..g.len())
        .map(|k| {
            let (i, j) = t(k % w, k / w, w, h);
            (g[k] as f64 - mean) * (g[j * w + i] as f64 - mean)
        })
        .sum();
    cov / var
}

/// Correlations of an image with its left-right mirror, its up-down mirror and its half turn.
pub fn rect_symmetries(g: &[f32], w: usize, h: usize) -> [f64; 3] {
    [self_correlation(g, w, h, flip_h), self_correlation(g, w, h, flip_v), self_correlation(g, w, h, turn)]
}

/// Mean over five pixels along one axis, clamped at the edges.
fn blur(g: &[f32], w: usize, h: usize, along_x: bool) -> Vec<f32> {
    (0..w * h)
        .map(|k| {
            let (i, j) = ((k % w) as isize, (k / w) as isize);
            let at = |d: isize| {
                let (x, y) = if along_x { (i + d, j) } else { (i, j + d) };
                g[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize]
            };
            (-2..=2).map(at).sum::<f32>() / 5.0
        })
        .collect()
}

const ANGLES: usize = 360;
/// Angular harmonics looked at: five times the highest order asked about. Structure finer than
/// this (a 62-fold rosette, say) is not seen, and such a frame reads as order 1.
const HARMONICS: usize = 60;
/// A mirror or a half turn counts as a symmetry when the shape correlates with its image at
/// least this well.
pub const ORDER_CORR: f64 = 0.8;
/// A frame has rotational order k when at least this share of its angular power sits in the
/// harmonics that a k-fold pattern can have (k, 2k, 3k, ...).
pub const ORDER_SHARE: f64 = 0.8;

/// Order of the rotational symmetry about the centre of the frame: the largest k in 2..=12 for
/// which the frame, going round its centre, is made of harmonics k, 2k, 3k, ... and (nearly)
/// nothing else; 1 if there is no such k; and 0 if the image has no angular structure at all
/// (a disc, or rings), which is every order at once. A frame the set is not in is not such an
/// image: the far field of z^2 + c has two lobes and reads 2. The fill gate shuts that one.
///
/// Two simpler tests came first and were wrong. Asking whether the frame correlates with itself
/// turned by 1/k read a smooth 9-petal pattern as 10-fold, since any pattern correlates at
/// cos(2 pi m / k) for each harmonic m it has; and it read a frame that is merely brighter on one
/// side as 12-fold (cos 30 degrees is 0.87), which filed 29% of the crops that passed the gates
/// as symmetric.
pub fn rotation_order(g: &[f32], w: usize, h: usize) -> u32 {
    // a 5 x 5 box blur first: it is the shape that should count, not its last pixel
    let g = &blur(&blur(g, w, h, true), w, h, false);
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let rmax = cx.min(cy) - 1.0;
    let rings = (rmax * 0.15) as usize..rmax as usize;
    let wave: Vec<(f64, f64)> =
        (0..ANGLES).map(|a| (a as f64 / ANGLES as f64 * std::f64::consts::TAU).sin_cos()).collect();
    let mut ring = [0f64; ANGLES];
    let mut harmonic = [0f64; HARMONICS + 1];
    let mut power = 0.0;
    for r in rings.clone() {
        // one ring of the frame, resampled, its mean removed
        for (a, v) in ring.iter_mut().enumerate() {
            let (sin, cos) = wave[a];
            // pixel centres sit at half-integers
            let (x, y) = (cx + r as f64 * cos - 0.5, cy - r as f64 * sin - 0.5);
            let (x0, y0) = (x.floor().clamp(0.0, w as f64 - 2.0), y.floor().clamp(0.0, h as f64 - 2.0));
            let (fx, fy) = ((x - x0).clamp(0.0, 1.0), (y - y0).clamp(0.0, 1.0));
            let k = y0 as usize * w + x0 as usize;
            *v = (g[k] as f64 * (1.0 - fx) + g[k + 1] as f64 * fx) * (1.0 - fy)
                + (g[k + w] as f64 * (1.0 - fx) + g[k + w + 1] as f64 * fx) * fy;
        }
        let mean = ring.iter().sum::<f64>() / ANGLES as f64;
        for v in ring.iter_mut() {
            *v -= mean;
            power += *v * *v * r as f64;
        }
        // its power in each harmonic, weighted by the ring's length
        for (m, p) in harmonic.iter_mut().enumerate().skip(1) {
            let (mut re, mut im) = (0.0, 0.0);
            for (a, v) in ring.iter().enumerate() {
                let (sin, cos) = wave[a * m % ANGLES];
                re += v * cos;
                im += v * sin;
            }
            *p += (re * re + im * im) * r as f64;
        }
    }
    let area: f64 = rings.map(|r| r as f64).sum::<f64>() * ANGLES as f64;
    if power < 1e-4 * area {
        return 0;
    }
    // all the angular power there is, in the harmonics' units (Parseval), so that power in
    // harmonics too fine to be looked at counts against every order instead of being ignored
    let all = power * ANGLES as f64 / 2.0;
    let share = |k: usize| (k..=HARMONICS).step_by(k).map(|m| harmonic[m]).sum::<f64>() / all;
    (2..=12).rev().find(|&k| share(k) >= ORDER_SHARE).unwrap_or(1) as u32
}

/// Share of the frame that is quiet: pixels where the tone (the rank raised to the palette's
/// gamma, which is what the gradient is given) changes by less than 1/25 of its range across two
/// pixels. This is where the windows go.
pub fn calm(g: &[f32], w: usize, h: usize) -> f64 {
    let t = |i: usize, j: usize| g[j * w + i].powf(crate::colour::GAMMA);
    let quiet = (0..w * h)
        .filter(|&k| {
            let (i, j) = (k % w, k / w);
            let dx = t((i + 1).min(w - 1), j) - t(i.saturating_sub(1), j);
            let dy = t(i, (j + 1).min(h - 1)) - t(i, j.saturating_sub(1));
            dx.abs() + dy.abs() < 0.04
        })
        .count();
    quiet as f64 / (w * h) as f64
}

/// 0 below `a`, rising to 1 at `b`, 1 up to `c`, falling to 0 at `d`.
pub fn gate(x: f64, [a, b, c, d]: [f64; 4]) -> f64 {
    if x <= a || x >= d {
        0.0
    } else if x < b {
        (x - a) / (b - a)
    } else if x <= c {
        1.0
    } else {
        (d - x) / (d - c)
    }
}

// ---------------------------------------------------------------------------------------------
// v1: the same two terms, gated

/// Positive pixels: at least about 10% of the frame and at most about 20%. Under the floor a
/// frame is a silhouette with a rim (and symmetry was buying those back); past the cap the set
/// is not a curve any more but an area of unresolved speckle.
pub const FILL_GATE: [f64; 4] = [0.06, 0.10, 0.20, 0.30];
/// The filled set: at most about 15% of the frame. (60% at first, then 30%: black lakes both times.)
pub const LAKE_GATE: [f64; 4] = [-1.0, -0.5, 0.15, 0.25];
/// Share of the set's pixels within three pixels of the frame's border: a frame that slices its
/// subject is a bad crop. The ramp is long on purpose: every crop of a connected set cuts it
/// somewhere, and among crops that light the same share of the frame, the cleaner cut wins.
pub const UNCUT_GATE: [f64; 4] = [-1.0, -0.5, 0.02, 0.10];
/// Box dimension of the drawn set: well above a smooth curve (in the first full sheet nothing
/// below 1.43 was worth keeping: silhouettes with a rim), below noise.
pub const DIM_GATE: [f64; 4] = [1.35, 1.45, 1.80, 1.90];
/// Calm share of the frame: at least about a quarter, so there is somewhere for windows, and
/// at most about 70%, or there is nothing but somewhere for windows.
pub const CALM_GATE: [f64; 4] = [0.15, 0.25, 0.70, 0.80];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Terms {
    /// Share of positive pixels (the note's first term): the pixels the picture lights, which
    /// are the pixels the set passes through.
    pub fill: f64,
    /// Share of the frame in the filled set, which every palette paints dark.
    pub inside: f64,
    /// Symmetry the frame has beyond what its family hands out (the note's second term): thirds,
    /// one per mirror and one for the half turn, so at most 2/3 for a centred frame of a family
    /// that gives the half turn away.
    pub sym: f64,
    /// Box dimension of the drawn set.
    pub dim: f64,
    /// Calm share of the frame.
    pub calm: f64,
    /// Share of the set's pixels within three pixels of the frame's border.
    pub cut: f64,
    /// Rotational order about the frame centre (see [`rotation_order`]).
    pub order: u32,
    /// The better of the two mirror correlations of the shape (the set and its inside).
    pub mirror: f64,
    /// Product of the gates, 0 to 1.
    pub gate: f64,
    /// `gate * (fill + sym)`.
    pub v1: f64,
}

/// How much of a frame's half-turn symmetry is its own doing, 0 to 1. A family whose built-in
/// rotation has even order hands the half turn to every frame centred on the origin: such a frame
/// earns nothing for it. The credit grows with the distance of the frame centre from the origin and
/// is full from a quarter of the frame height on. (A step instead of a ramp was tried first, and
/// a camera nudged 1.7 pixels off the origin collected the whole symmetry.)
pub fn half_turn_credit(r: &Recipe) -> f64 {
    if !r.family.free_rotation().is_multiple_of(2) {
        return 1.0;
    }
    let off = r.view.center[0].hypot(r.view.center[1]);
    (off / (0.25 * r.view.height)).min(1.0)
}

pub fn v1(r: &Recipe, f: &Field) -> Terms {
    let (w, h) = (f.w, f.h);
    let n = (w * h) as f64;
    let g = ranked(f);
    let set = drawn(r, f);
    // the note's "positive pixels": what the picture lights. The inside is painted dark.
    let lit = set.iter().filter(|&&d| d).count() as f64;
    let fill = lit / n;
    let on_border = |k: usize| k % w < 3 || k % w >= w - 3 || k / w < 3 || k / w >= h - 3;
    let cut = (0..w * h).filter(|&k| set[k] && on_border(k)).count() as f64 / lit.max(1.0);
    let inside = (0..w * h).filter(|&k| f.inside(k)).count() as f64 / n;
    let dim = box_dimension(&set, w, h);
    let calm_share = calm(&g, w, h);
    // the shape whose symmetry counts: the set and its inside
    let shape: Vec<f32> = (0..w * h).map(|k| (set[k] || f.inside(k)) as u8 as f32).collect();
    let [lr, ud, half] = rect_symmetries(&shape, w, h);
    // a correlation below the bar is an accident, not a symmetry
    let real = |c: f64| if c >= ORDER_CORR { c } else { 0.0 };
    let sym = (real(lr) + real(ud) + half_turn_credit(r) * real(half)) / 3.0;
    let order = rotation_order(&g, w, h);
    let mut t = Terms {
        fill,
        inside,
        sym,
        dim,
        calm: calm_share,
        cut,
        order,
        mirror: lr.max(ud),
        gate: 0.0,
        v1: 0.0,
    };
    t.gate = gates(&t).iter().map(|g| g.1).product();
    t.v1 = t.gate * (fill + sym);
    t
}

/// The six gates of a frame, by name, each 0 (shut) to 1 (open). Their product is `gate`.
pub fn gates(t: &Terms) -> [(&'static str, f64); 6] {
    [
        // order 0 is a frame the same all the way round: the disc v0 liked best, however speckled
        ("not round", (t.order != 0) as u8 as f64),
        ("fill", gate(t.fill, FILL_GATE)),
        ("lake", gate(t.inside, LAKE_GATE)),
        ("dimension", gate(t.dim, DIM_GATE)),
        ("calm", gate(t.calm, CALM_GATE)),
        ("uncut", gate(t.cut, UNCUT_GATE)),
    ]
}

/// Render a recipe at the scoring size and score it.
pub fn score(r: &Recipe) -> (Field, Terms) {
    let f = crate::render::render(r, W, H, true);
    let t = v1(r, &f);
    (f, t)
}
