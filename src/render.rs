// `!(r2 <= BAILOUT2)` is deliberate: a NaN must count as escaped.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
//! The iteration itself. Output is a field (iteration counts, smooth counts, a distance estimate),
//! never colour: scores and palettes both read the field.
//!
//! The arithmetic is specified, operation by operation, in docs/SPEC.md, and a numpy implementation
//! written from that page alone must give the same integer counts (tests/numpy_referee.rs).

use crate::recipe::{Family, Recipe, View};
use rayon::prelude::*;

/// A complex number as two doubles. Hand-rolled so that the order of operations is ours to state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C(pub f64, pub f64);

#[inline(always)]
fn mul(a: C, b: C) -> C {
    C(a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
#[inline(always)]
fn div(a: C, b: C) -> C {
    let d = b.0 * b.0 + b.1 * b.1;
    C((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}
#[inline(always)]
fn add(a: C, b: C) -> C {
    C(a.0 + b.0, a.1 + b.1)
}
#[inline(always)]
fn sub(a: C, b: C) -> C {
    C(a.0 - b.0, a.1 - b.1)
}
#[inline(always)]
fn scale(a: C, s: f64) -> C {
    C(a.0 * s, a.1 * s)
}
#[inline(always)]
fn norm2(a: C) -> f64 {
    a.0 * a.0 + a.1 * a.1
}
/// z^n for n >= 1 by n - 1 multiplications, left to right.
#[inline(always)]
fn powu(z: C, n: u32) -> C {
    let mut w = z;
    for _ in 1..n {
        w = mul(w, z);
    }
    w
}

/// Escape radius 256: far enough out that the smooth count and the distance estimate are clean.
pub const BAILOUT2: f64 = 65536.0;
/// Newton stops when the squared step is below this.
pub const NEWTON_TOL2: f64 = 1e-12;

/// What one starting point yields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// How many times the map was applied before the orbit was seen to escape (or, for Newton, to
    /// settle). `max_iter` means it never did.
    pub n: u32,
    /// `n` made continuous. Equal to `max_iter` exactly for points that never resolved.
    pub mu: f32,
    /// Estimated distance to the Julia set in plane units: 0 inside, infinite where there is no
    /// estimate. Meaningful only when the derivative was asked for (`de` in [`iterate`]).
    pub de: f32,
    /// Newton: which root the orbit settled on. Otherwise 0.
    pub aux: u8,
}

#[inline(always)]
fn escaped(n: u32, r2: f64, dz: C, deg: f64) -> Sample {
    if !r2.is_finite() {
        return Sample { n, mu: n as f32, de: f32::INFINITY, aux: 0 };
    }
    let ln_r = 0.5 * r2.ln();
    let mu = n as f64 + 1.0 - (ln_r / (0.5 * BAILOUT2.ln())).ln() / deg.ln();
    let d2 = norm2(dz);
    let de = if d2 > 0.0 && d2.is_finite() { (r2 / d2).sqrt() * ln_r } else { f64::INFINITY };
    Sample { n, mu: mu as f32, de: de as f32, aux: 0 }
}

#[inline(always)]
fn inside(max_iter: u32) -> Sample {
    Sample { n: max_iter, mu: max_iter as f32, de: 0.0, aux: 0 }
}

/// z -> z^n + c. `DE` switches the derivative on; without it the loop is three multiplications.
#[inline(always)]
fn poly<const DE: bool>(n: u32, c: C, z0: C, max_iter: u32) -> Sample {
    let (mut z, mut dz) = (z0, C(1.0, 0.0));
    for k in 0..max_iter {
        let r2 = norm2(z);
        // written so that NaN counts as escaped
        if !(r2 <= BAILOUT2) {
            return escaped(k, r2, dz, n as f64);
        }
        let w = powu(z, n - 1);
        if DE {
            dz = scale(mul(w, dz), n as f64);
        }
        z = add(mul(w, z), c);
    }
    inside(max_iter)
}

/// z -> z^n + c / z^m.
#[inline(always)]
fn rational<const DE: bool>(n: u32, m: u32, c: C, z0: C, max_iter: u32) -> Sample {
    let (mut z, mut dz) = (z0, C(1.0, 0.0));
    for k in 0..max_iter {
        let r2 = norm2(z);
        if !(r2 <= BAILOUT2) {
            return escaped(k, r2, dz, n as f64);
        }
        let zn1 = powu(z, n - 1);
        let q = div(c, powu(z, m));
        if DE {
            // f' = n z^(n-1) - m c / z^(m+1)
            let fp = sub(scale(zn1, n as f64), scale(div(q, z), m as f64));
            dz = mul(fp, dz);
        }
        z = add(mul(zn1, z), q);
    }
    inside(max_iter)
}

/// z_{k+1} = z_k^2 + c + p z_{k-1}.
#[inline(always)]
fn phoenix<const DE: bool>(p: C, c: C, z0: C, max_iter: u32) -> Sample {
    let (mut z, mut zp) = (z0, C(0.0, 0.0));
    let (mut dz, mut dzp) = (C(1.0, 0.0), C(0.0, 0.0));
    for k in 0..max_iter {
        let r2 = norm2(z);
        if !(r2 <= BAILOUT2) {
            return escaped(k, r2, dz, 2.0);
        }
        if DE {
            let d = add(scale(mul(z, dz), 2.0), mul(p, dzp));
            dzp = dz;
            dz = d;
        }
        let zn = add(add(mul(z, z), c), mul(p, zp));
        zp = z;
        z = zn;
    }
    inside(max_iter)
}

/// z -> z - c (z^n - 1) / (n z^(n-1)).
#[inline(always)]
fn newton(n: u32, c: C, z0: C, max_iter: u32) -> Sample {
    let mut z = z0;
    let mut prev = f64::INFINITY;
    for k in 0..max_iter {
        let zn1 = powu(z, n - 1);
        let num = sub(mul(zn1, z), C(1.0, 0.0));
        let step = mul(c, div(num, scale(zn1, n as f64)));
        z = sub(z, step);
        let d = norm2(step);
        // a step that settles on the very last one allowed is not told from one that never does:
        // a count of `max_iter` always means unresolved
        if d < NEWTON_TOL2 && k + 1 < max_iter {
            // where between step k-1 and step k the tolerance was crossed, on a log scale
            let frac = if prev.is_finite() && d > 0.0 {
                (NEWTON_TOL2.ln() - prev.ln()) / (d.ln() - prev.ln())
            } else {
                0.0
            };
            let turn = z.1.atan2(z.0) / std::f64::consts::TAU;
            let root = (turn * n as f64).round().rem_euclid(n as f64) as u8;
            return Sample { n: k + 1, mu: (k as f64 + frac) as f32, de: f32::INFINITY, aux: root };
        }
        prev = d;
    }
    Sample { de: f32::INFINITY, ..inside(max_iter) }
}

/// Iterate one starting point.
#[inline]
pub fn iterate(family: Family, c: C, z0: C, max_iter: u32, de: bool) -> Sample {
    match (family, de) {
        (Family::Poly { n }, false) => poly::<false>(n, c, z0, max_iter),
        (Family::Poly { n }, true) => poly::<true>(n, c, z0, max_iter),
        (Family::Rational { n, m }, false) => rational::<false>(n, m, c, z0, max_iter),
        (Family::Rational { n, m }, true) => rational::<true>(n, m, c, z0, max_iter),
        (Family::Phoenix { p }, false) => phoenix::<false>(C(p[0], p[1]), c, z0, max_iter),
        (Family::Phoenix { p }, true) => phoenix::<true>(C(p[0], p[1]), c, z0, max_iter),
        (Family::Newton { n }, _) => newton(n, c, z0, max_iter),
    }
}

/// The principal `k`-th root. Used only to find critical points; not part of any recipe's pixels.
fn root(z: C, k: u32) -> C {
    let r = norm2(z).sqrt().powf(1.0 / k as f64);
    let a = z.1.atan2(z.0) / k as f64;
    C(r * a.cos(), r * a.sin())
}

/// A critical point of the map whose orbit decides what the Julia set looks like.
/// z^n + c: 0. z^n + c/z^m: the roots of z^(n+m) = mc/n, whose orbits are rotations of one another.
/// Relaxed Newton: the roots of z^n = c(n-1)/(n-c), likewise. Phoenix is not a one-variable
/// holomorphic map, so 0 is a convention, not a theorem.
pub fn critical_point(family: Family, c: C) -> C {
    match family {
        Family::Poly { .. } | Family::Phoenix { .. } => C(0.0, 0.0),
        Family::Rational { n, m } => root(scale(c, m as f64 / n as f64), n + m),
        Family::Newton { n } => root(div(scale(c, (n - 1) as f64), C(n as f64 - c.0, -c.1)), n),
    }
}

/// The critical orbit for parameter `c`: the parameter-plane picture (the Mandelbrot set for z^2 + c)
/// is this, pixel by pixel.
#[inline]
pub fn critical_orbit(family: Family, c: C, max_iter: u32) -> Sample {
    iterate(family, c, critical_point(family, c), max_iter, false)
}

/// Pixel coordinates to the plane.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    w: f64,
    h: f64,
    /// plane units per pixel
    pub step: f64,
    cx: f64,
    cy: f64,
    ca: f64,
    sa: f64,
}

impl Grid {
    pub fn new(view: &View, w: usize, h: usize) -> Grid {
        // quarter turns are exact, so a recipe without rotation never touches cos or sin
        let q = view.angle.rem_euclid(360.0);
        let (sa, ca) = match q {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            _ => q.to_radians().sin_cos(),
        };
        Grid {
            w: w as f64,
            h: h as f64,
            step: view.height / h as f64,
            cx: view.center[0],
            cy: view.center[1],
            ca,
            sa,
        }
    }

    /// The point under pixel coordinate (px, py); the centre of pixel (i, j) is (i + 0.5, j + 0.5),
    /// and py grows downwards.
    #[inline(always)]
    pub fn at(&self, px: f64, py: f64) -> C {
        let u = (px - self.w * 0.5) * self.step;
        let v = (self.h * 0.5 - py) * self.step;
        C(self.cx + (u * self.ca - v * self.sa), self.cy + (u * self.sa + v * self.ca))
    }

    /// The inverse of [`Grid::at`].
    pub fn pixel(&self, z: C) -> (f64, f64) {
        let (dx, dy) = (z.0 - self.cx, z.1 - self.cy);
        let u = dx * self.ca + dy * self.sa;
        let v = -dx * self.sa + dy * self.ca;
        (u / self.step + self.w * 0.5, self.h * 0.5 - v / self.step)
    }
}

/// One sample per pixel centre.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub w: usize,
    pub h: usize,
    pub max_iter: u32,
    pub n: Vec<u32>,
    pub mu: Vec<f32>,
    pub de: Vec<f32>,
    pub aux: Vec<u8>,
}

impl Field {
    /// True where the orbit never resolved: the filled set, at this iteration budget.
    pub fn inside(&self, k: usize) -> bool {
        self.n[k] >= self.max_iter
    }
}

/// How many orbits the batched kernel advances together.
const LANES: usize = 8;

/// z -> z^n + c for a stream of starting points, eight orbits in lockstep. Each lane does exactly
/// the operations of [`poly`] in the same order, so the results are bit-identical to it (tested);
/// what changes is that the eight are independent, and the compiler turns each line into vector
/// instructions. A lane that finishes takes the next point at once, so no lane idles while
/// another grinds through the inside of the set.
fn poly_batch<const DE: bool>(
    n: u32,
    max_iter: u32,
    count: usize,
    start: impl Fn(usize) -> (C, C),
    out: &mut Vec<Sample>,
) {
    const IDLE: usize = usize::MAX;
    let base = out.len();
    out.resize(base + count, inside(max_iter));
    let (mut zr, mut zi, mut dr, mut di) = ([0f64; LANES], [0f64; LANES], [0f64; LANES], [0f64; LANES]);
    let (mut cr, mut ci) = ([0f64; LANES], [0f64; LANES]);
    let mut it = [0u32; LANES];
    let mut idx = [IDLE; LANES];
    let (mut next, mut live) = (0, 0);
    let deg = n as f64;
    loop {
        // who is done? (also true for every lane on the first pass, when all are idle)
        let mut any = live == 0;
        let mut r2 = [0f64; LANES];
        for l in 0..LANES {
            r2[l] = zr[l] * zr[l] + zi[l] * zi[l];
            any |= !(r2[l] <= BAILOUT2) | (it[l] >= max_iter);
        }
        if any {
            for l in 0..LANES {
                loop {
                    if idx[l] != IDLE {
                        if it[l] >= max_iter {
                            // already filled in as inside
                        } else if !(r2[l] <= BAILOUT2) {
                            out[base + idx[l]] = escaped(it[l], r2[l], C(dr[l], di[l]), deg);
                        } else {
                            break;
                        }
                        live -= 1;
                    }
                    if next == count {
                        // park the lane on a fixed point that never trips the check
                        (idx[l], zr[l], zi[l], cr[l], ci[l], it[l], r2[l]) =
                            (IDLE, 0.0, 0.0, 0.0, 0.0, 0, 0.0);
                        break;
                    }
                    let (z, c) = start(next);
                    (idx[l], zr[l], zi[l], cr[l], ci[l], it[l]) = (next, z.0, z.1, c.0, c.1, 0);
                    (dr[l], di[l]) = (1.0, 0.0);
                    r2[l] = z.0 * z.0 + z.1 * z.1;
                    next += 1;
                    live += 1;
                }
            }
            if live == 0 {
                return;
            }
        }
        // one application of the map to every lane
        let (mut wr, mut wi) = (zr, zi);
        for _ in 2..n {
            for l in 0..LANES {
                (wr[l], wi[l]) = (wr[l] * zr[l] - wi[l] * zi[l], wr[l] * zi[l] + wi[l] * zr[l]);
            }
        }
        for l in 0..LANES {
            if DE {
                (dr[l], di[l]) =
                    ((wr[l] * dr[l] - wi[l] * di[l]) * deg, (wr[l] * di[l] + wi[l] * dr[l]) * deg);
            }
            (zr[l], zi[l]) =
                ((wr[l] * zr[l] - wi[l] * zi[l]) + cr[l], (wr[l] * zi[l] + wi[l] * zr[l]) + ci[l]);
            it[l] += 1;
        }
    }
}

/// Which plane a picture is of.
#[derive(Clone, Copy, Debug)]
pub enum Plane {
    /// The dynamical plane: pixels are starting points, the parameter is fixed.
    Julia(C),
    /// The parameter plane: pixels are parameters, the starting point is the critical point.
    Map,
}

/// The samples of pixel row `j`, appended to `out`: `ss * ss` per pixel, pixels left to right,
/// within a pixel row by row. The polynomial families go through the batched kernel unless
/// `scalar` insists; everything else is one orbit at a time.
#[allow(clippy::too_many_arguments)]
pub fn row(
    family: Family,
    plane: Plane,
    g: &Grid,
    (j, w, ss): (usize, usize, usize),
    max_iter: u32,
    de: bool,
    scalar: bool,
    out: &mut Vec<Sample>,
) {
    let at = |k: usize| {
        let (i, b, a) = (k / (ss * ss), k / ss % ss, k % ss);
        let p = g.at(i as f64 + (a as f64 + 0.5) / ss as f64, j as f64 + (b as f64 + 0.5) / ss as f64);
        match plane {
            Plane::Julia(c) => (p, c),
            Plane::Map => (critical_point(family, p), p),
        }
    };
    let count = w * ss * ss;
    match family {
        Family::Poly { n } if !scalar && de => poly_batch::<true>(n, max_iter, count, at, out),
        Family::Poly { n } if !scalar => poly_batch::<false>(n, max_iter, count, at, out),
        _ => out.extend((0..count).map(|k| {
            let (z, c) = at(k);
            iterate(family, c, z, max_iter, de)
        })),
    }
}

fn field(
    family: Family,
    plane: Plane,
    view: &View,
    max_iter: u32,
    (w, h): (usize, usize),
    de: bool,
    scalar: bool,
) -> Field {
    let g = Grid::new(view, w, h);
    let rows: Vec<Vec<Sample>> = (0..h)
        .into_par_iter()
        .map(|j| {
            let mut v = Vec::with_capacity(w);
            row(family, plane, &g, (j, w, 1), max_iter, de, scalar, &mut v);
            v
        })
        .collect();
    let s = || rows.iter().flatten();
    Field {
        w,
        h,
        max_iter,
        n: s().map(|s| s.n).collect(),
        mu: s().map(|s| s.mu).collect(),
        de: s().map(|s| s.de).collect(),
        aux: s().map(|s| s.aux).collect(),
    }
}

/// The Julia set of a recipe.
pub fn render(r: &Recipe, w: usize, h: usize, de: bool) -> Field {
    field(r.family, Plane::Julia(C(r.c[0], r.c[1])), &r.view, r.max_iter, (w, h), de, false)
}

/// The same, one orbit at a time: the reference the batched kernel is held to, and the baseline
/// it is timed against.
pub fn render_scalar(r: &Recipe, w: usize, h: usize, de: bool) -> Field {
    field(r.family, Plane::Julia(C(r.c[0], r.c[1])), &r.view, r.max_iter, (w, h), de, true)
}

/// The parameter plane of a family: each pixel is a `c`, and what is drawn is its critical orbit.
pub fn render_map(family: Family, view: &View, max_iter: u32, w: usize, h: usize) -> Field {
    field(family, Plane::Map, view, max_iter, (w, h), false, false)
}
