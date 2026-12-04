//! The hunt: propose frames, score them, keep the best few of each kind.
//!
//! "Each kind" is a cell of the archive: family x dimension bin x whether the frame has a symmetry.
//! Proposals are parameters next to the edge of each family's connectedness locus (where the
//! critical orbit escapes late, or stays while a neighbour's escapes), whole views fitted to the
//! set, crops anchored on it, and small changes to frames already in the archive.
//!
//! A run is a function of its seed and its number of candidates, not of the clock or the number
//! of threads: candidate `i` draws from its own generator, batches are scored in parallel and
//! filed in order.

use crate::recipe::{Family, Look, Recipe, View};
use crate::render::{C, critical_orbit, render};
use crate::score::{self, Terms};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

/// splitmix64: ten lines, and a seed means the same thing on every machine and in every year.
#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
    /// Standard normal, by Box and Muller.
    pub fn normal(&mut self) -> f64 {
        let (u, v) = (1.0 - self.unit(), self.unit());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

// ---------------------------------------------------------------------------------------------
// the archive

pub const ROWS: [&str; 8] = ["z^2+c", "z^3+c", "z^4+c", "z^5+c", "z^6+c", "rational", "newton", "phoenix"];
/// Upper edges of the first three dimension bins; the fourth is everything above. They sit near
/// the quartiles of what a hunt files, so that the bins are about equally hard to fill.
pub const DIM_EDGES: [f64; 3] = [1.52, 1.60, 1.68];
pub const CELLS: usize = 64;
/// Elites kept per cell: the best, and understudies for when a tile is culled.
pub const PER_CELL: usize = 3;
/// Two frames are the same picture when their hashes differ by less than this (see [`hash`]).
pub const DUPLICATE: f64 = 0.38;

pub fn row(f: Family) -> usize {
    match f {
        Family::Poly { n } => (n as usize).clamp(2, 6) - 2,
        Family::Rational { .. } => 5,
        Family::Newton { .. } => 6,
        Family::Phoenix { .. } => 7,
    }
}

/// A frame has a symmetry when it turns into itself (order 2 or more) or mirrors into itself.
pub fn symmetric(t: &Terms) -> bool {
    t.order >= 2 || t.mirror >= score::ORDER_CORR
}

pub fn cell(f: Family, t: &Terms) -> usize {
    let bin = DIM_EDGES.iter().filter(|&&e| t.dim >= e).count();
    row(f) * 8 + bin * 2 + symmetric(t) as usize
}

pub fn cell_name(cell: usize) -> String {
    let lo = ["<1.52", "1.52-1.60", "1.60-1.68", ">1.68"][cell % 8 / 2];
    format!("{}, dimension {lo}, {}", ROWS[cell / 8], if cell % 2 == 1 { "symmetric" } else { "free-form" })
}

const HW: usize = 16;
const HH: usize = 10;
/// Bytes in a hash: two 16 x 10 grids.
pub const HASH: usize = 2 * HW * HH;

/// What the eye would compare, whatever the palette: where the light is (the tone of each pixel,
/// with the filled set dark as every palette paints it) and where the filled set is, each averaged
/// over a 16 x 10 grid laid over the bounding box of the figure, so that the same shape framed
/// looser or tighter, or pushed to one side, hashes nearly the same.
pub fn hash(f: &crate::render::Field) -> Vec<u8> {
    let g = score::ranked(f);
    let tone: Vec<f32> = g.iter().map(|v| v.powf(crate::colour::GAMMA)).collect();
    // the figure: the filled set and everything brighter than mid-tone
    let (mut i0, mut i1, mut j0, mut j1) = (f.w, 0, f.h, 0);
    for k in (0..tone.len()).filter(|&k| f.inside(k) || tone[k] > 0.5) {
        (i0, i1, j0, j1) = (i0.min(k % f.w), i1.max(k % f.w), j0.min(k / f.w), j1.max(k / f.w));
    }
    if i0 > i1 {
        (i0, i1, j0, j1) = (0, f.w - 1, 0, f.h - 1);
    }
    let (bw, bh) = (i1 - i0 + 1, j1 - j0 + 1);
    let mut sum = [0f32; HASH];
    let mut cnt = [0f32; HW * HH];
    for j in j0..=j1 {
        for i in i0..=i1 {
            let (k, b) = (j * f.w + i, ((j - j0) * HH / bh) * HW + (i - i0) * HW / bw);
            sum[if f.inside(k) { HW * HH + b } else { b }] += if f.inside(k) { 1.0 } else { tone[k] };
            cnt[b] += 1.0;
        }
    }
    (0..HASH).map(|b| (sum[b] / cnt[b % (HW * HH)].max(1.0) * 255.0) as u8).collect()
}

/// How different two hashes are, 0 (the same picture) to 1 (nothing in common): one minus what
/// they share over what either has, light and filled set pooled. The smallest over the four ways
/// a rectangle can be laid on itself, because a mirror image of a picture is the same picture.
pub fn distance(a: &[u8], b: &[u8]) -> f64 {
    let d = |t: fn(usize, usize) -> usize| {
        let (mut both, mut either) = (0u32, 0u32);
        for (k, &x) in a.iter().enumerate().take(HASH) {
            let (cell, grid) = (k % (HW * HH), k / (HW * HH) * HW * HH);
            let (x, y) = (x as u32, b[grid + t(cell % HW, cell / HW)] as u32);
            both += x.min(y);
            either += x.max(y);
        }
        1.0 - both as f64 / either.max(1) as f64
    };
    d(|i, j| j * HW + i)
        .min(d(|i, j| j * HW + (HW - 1 - i)))
        .min(d(|i, j| (HH - 1 - j) * HW + i))
        .min(d(|i, j| (HH - 1 - j) * HW + (HW - 1 - i)))
}

/// Two parameters closer than this (in the same family) are the same set.
pub const SAME_SET: f64 = 0.05;

/// The same set seen twice is the same picture too, however the camera moved: a second review
/// round kept finding one set in three cells, whole, cropped and recoloured, and no hash of
/// brightness can know that a crop belongs to a whole.
pub fn same_set(a: &Recipe, b: &Recipe) -> bool {
    let near = |u: [f64; 2], v: [f64; 2]| (u[0] - v[0]).hypot(u[1] - v[1]) < SAME_SET;
    let family = match (a.family, b.family) {
        (Family::Phoenix { p }, Family::Phoenix { p: q }) => near(p, q),
        (x, y) => x == y,
    };
    family && near(a.c, b.c)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Elite {
    pub recipe: Recipe,
    pub score: f64,
    pub cell: usize,
    pub terms: Terms,
    pub hash: Vec<u8>,
}

impl Elite {
    pub fn label(&self) -> String {
        format!(
            "{} c = {:+.4}{:+.4}i  v1 {:.3}",
            self.recipe.family.name(),
            self.recipe.c[0],
            self.recipe.c[1],
            self.score
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Archive {
    pub seed: u64,
    pub candidates: u64,
    pub elites: Vec<Elite>,
}

impl Archive {
    /// File a frame. No two frames in the archive are ever the same picture (by hash) or of the
    /// same set (by parameter): a newcomer that duplicates an elite gets in only by beating it,
    /// and then the elite goes. And filing never lowers [`Archive::quality`]: a newcomer whose
    /// duplicate is the best of another cell, and which would add less to its own cell than that
    /// cell loses, is refused. (Without this rule one hunt in fifteen filings made the archive
    /// worse, and emptied a cell every thirty.)
    pub fn insert(&mut self, e: Elite) -> bool {
        let dup = |x: &Elite| distance(&x.hash, &e.hash) < DUPLICATE || same_set(&x.recipe, &e.recipe);
        if self.elites.iter().any(|x| dup(x) && x.score >= e.score) {
            return false;
        }
        // only an eviction from another cell can cost anything
        let before = self
            .elites
            .iter()
            .any(|x| dup(x) && x.cell != e.cell)
            .then(|| (self.quality(), self.elites.clone()));
        let rivals: Vec<usize> = (0..self.elites.len())
            .filter(|&k| !dup(&self.elites[k]) && self.elites[k].cell == e.cell)
            .collect();
        let mut out = None;
        if rivals.len() >= PER_CELL {
            let worst = *rivals
                .iter()
                .min_by(|&&a, &&b| self.elites[a].score.total_cmp(&self.elites[b].score))
                .unwrap();
            if self.elites[worst].score >= e.score {
                return false;
            }
            out = Some(worst);
        }
        let mut k = 0;
        self.elites.retain(|x| {
            k += 1;
            !dup(x) && Some(k - 1) != out
        });
        self.elites.push(e);
        if let Some((quality, elites)) = before
            && self.quality() < quality
        {
            self.elites = elites;
            return false;
        }
        true
    }

    /// Number of cells with at least one frame.
    pub fn filled(&self) -> usize {
        (0..CELLS).filter(|&c| self.elites.iter().any(|e| e.cell == c)).count()
    }

    /// Sum over cells of the best score in each: the number a quality-diversity search is after.
    pub fn quality(&self) -> f64 {
        (0..CELLS)
            .map(|c| self.elites.iter().filter(|e| e.cell == c).map(|e| e.score).fold(0.0, f64::max))
            .sum()
    }

    /// The 64 tiles of the contact sheet, row by row: the best of each cell, and where a cell is
    /// empty, the understudy of the same family that looks least like anything already on the
    /// sheet, in the palette of the seat. `None` where a family ran dry.
    pub fn tiles(&self) -> Vec<Option<Elite>> {
        let best =
            |c: usize| self.elites.iter().filter(|e| e.cell == c).max_by(|a, b| a.score.total_cmp(&b.score));
        let mut tiles: Vec<Option<&Elite>> = (0..CELLS).map(best).collect();
        for c in 0..CELLS {
            if tiles[c].is_some() {
                continue;
            }
            let apart =
                |e: &Elite| tiles.iter().flatten().map(|t| distance(&t.hash, &e.hash)).fold(1.0, f64::min);
            tiles[c] = self
                .elites
                .iter()
                .filter(|e| e.cell / 8 == c / 8 && !tiles.iter().flatten().any(|t| std::ptr::eq(*t, *e)))
                .max_by(|a, b| apart(a).total_cmp(&apart(b)));
        }
        // a stand-in wears the palette of the seat it fills, not the one of the cell it came from:
        // otherwise it sits next to its own twin in its twin's colours
        let dressed = |(c, t): (usize, Option<&Elite>)| {
            t.cloned().map(|mut e| {
                if e.cell != c {
                    e.recipe.look.palette = seat(c).into();
                }
                e
            })
        };
        tiles.into_iter().enumerate().map(dressed).collect()
    }

    /// Throw out the frames shown at these tile numbers (1 to 64, as on the sheet). Understudies
    /// move up the next time anyone asks for the tiles. Returns how many went.
    pub fn cull(&mut self, numbers: &[usize]) -> usize {
        let tiles = self.tiles();
        let gone: Vec<&Elite> =
            numbers.iter().filter_map(|&n| tiles.get(n.wrapping_sub(1))?.as_ref()).collect();
        let before = self.elites.len();
        // by the mathematics, not the look: a stand-in on the sheet wears a borrowed palette
        let same = |a: &Recipe, b: &Recipe| a.family == b.family && a.c == b.c && a.view == b.view;
        self.elites.retain(|e| !gone.iter().any(|g| same(&g.recipe, &e.recipe)));
        before - self.elites.len()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut sorted = self.clone();
        sorted.elites.sort_by(|a, b| a.cell.cmp(&b.cell).then(b.score.total_cmp(&a.score)));
        let text = serde_json::to_string_pretty(&sorted).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn load(path: &Path) -> Result<Archive, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let a: Archive = serde_json::from_str(&text)
            .map_err(|e| format!("{}: not an archive this version wrote ({e})", path.display()))?;
        for e in &a.elites {
            e.recipe.validate().map_err(|m| format!("{}: {m}", path.display()))?;
            if e.cell >= CELLS || e.hash.len() != HASH {
                return Err(format!("{}: not an archive this version wrote", path.display()));
            }
        }
        Ok(a)
    }
}

/// Give every frame a palette. The score never saw colour, so this is a seating plan and not a
/// judgement: the two smoother dimension bins get the four quiet palettes (a smooth shape carries
/// a fat even halo, and a hot one glares), the two rougher bins the four hot ones (filaments keep
/// hot colours thin), each stepping one along per column and per row.
pub fn dress(a: &mut Archive) {
    for e in &mut a.elites {
        e.recipe.look.palette = seat(e.cell).into();
    }
}

/// The palette that sits at a cell of the sheet.
pub fn seat(cell: usize) -> &'static str {
    let (row, col) = (cell / 8, cell % 8);
    crate::colour::PALETTES[col / 4 * 4 + (row + col) % 4].name
}

// ---------------------------------------------------------------------------------------------
// proposals

/// Iterations for every frame of the hunt, and for the critical orbits that steer it.
pub const HUNT_ITER: u32 = 600;
/// A critical orbit that escapes is "late" from this many iterations on.
pub const LATE: u32 = 12;
/// How far from a parameter whose critical orbit stays a neighbour is looked for whose orbit leaves.
pub const NEIGHBOUR: f64 = 0.02;
/// Newton's parameter is drawn from the disc of this radius about 1.
pub const NEWTON_DISC: f64 = 0.8;
/// A crop is the whole view halved this many times: 2x to 32x.
pub const CROP_STOPS: (f64, f64) = (1.0, 5.0);
/// A whole view is this many times as large as the set it holds.
pub const MARGIN: (f64, f64) = (1.08, 1.3);

/// The eight rows of the archive as things to draw from.
fn family(row: usize, rng: &mut Rng) -> Family {
    match row {
        0..=4 => Family::Poly { n: row as u32 + 2 },
        5 => {
            // z^2 + c/z is left out: at the edge of its locus it gave discs of unresolved speckle
            let (n, m) = [(2, 2), (3, 3), (2, 3), (3, 2), (4, 4)][rng.below(5)];
            Family::Rational { n, m }
        }
        6 => Family::Newton { n: 3 + rng.below(4) as u32 },
        _ => Family::Phoenix {
            p: [rng.range(-0.9, 0.3), if rng.unit() < 0.5 { 0.0 } else { 0.15 * rng.normal() }],
        },
    }
}

/// A parameter anywhere the family has something to show.
fn any_c(f: Family, rng: &mut Rng) -> C {
    let disc = |rng: &mut Rng, r: f64| {
        let (rho, th) = (r * rng.unit().sqrt(), rng.range(0.0, std::f64::consts::TAU));
        C(rho * th.cos(), rho * th.sin())
    };
    match f {
        Family::Poly { n } => disc(rng, 2f64.powf(1.0 / (n - 1) as f64) * 1.05),
        Family::Rational { .. } => {
            // the action is at small |c|, so sample its logarithm
            let (rho, th) = (10f64.powf(rng.range(-2.5, 0.0)), rng.range(0.0, std::f64::consts::TAU));
            C(rho * th.cos(), rho * th.sin())
        }
        Family::Newton { .. } => {
            // the roots attract for |c - 1| < 1; close to that circle the method crawls and nothing resolves
            let d = disc(rng, NEWTON_DISC);
            C(1.0 + d.0, d.1)
        }
        Family::Phoenix { .. } => C(rng.range(-1.2, 1.2), rng.range(-1.0, 1.0)),
    }
}

/// A parameter next to the edge of the connectedness locus: its critical orbit escapes late, or
/// stays put while a close neighbour's escapes. Newton's method has no such edge to speak of
/// (relaxed, it converges slowly nearly everywhere, so "late" would mean "any"): its parameter is
/// drawn from where the roots attract and left at that.
pub fn edge_c(f: Family, rng: &mut Rng) -> C {
    if matches!(f, Family::Newton { .. }) {
        return any_c(f, rng);
    }
    let resolved = |c: C| critical_orbit(f, c, HUNT_ITER).n;
    let mut c = any_c(f, rng);
    for _ in 0..400 {
        let n = resolved(c);
        if n >= HUNT_ITER {
            let near = (0..2).any(|_| {
                resolved(C(c.0 + NEIGHBOUR * rng.normal(), c.1 + NEIGHBOUR * rng.normal())) < HUNT_ITER
            });
            if near {
                break;
            }
        } else if n >= LATE {
            break;
        }
        c = any_c(f, rng);
    }
    c
}

/// Height of a view that holds the whole set of any member of the family.
pub fn whole_height(f: Family) -> f64 {
    match f {
        Family::Poly { n: 2 } => 4.2,
        _ => 3.2,
    }
}

pub const ASPECT: f64 = score::W as f64 / score::H as f64;

/// Look at the whole set small, then frame it: either all of it, turned so its long axis lies
/// along the screen, or a crop hung on a point of the set.
pub fn frame(f: Family, c: C, crop: bool, rng: &mut Rng) -> View {
    let h0 = whole_height(f);
    let mut r = Recipe {
        family: f,
        c: [c.0, c.1],
        view: View { center: [0.0, 0.0], height: h0, angle: 0.0 },
        max_iter: HUNT_ITER,
        look: Look::default(),
    };
    let (pw, ph) = (score::W / 2, score::H / 2);
    let pilot = render(&r, pw, ph, true);
    let step = h0 / ph as f64;
    let pts: Vec<(f64, f64)> = score::drawn(&r, &pilot)
        .iter()
        .enumerate()
        .filter(|&(_, &d)| d)
        .map(|(k, _)| {
            (
                ((k % pw) as f64 + 0.5 - pw as f64 / 2.0) * step,
                (ph as f64 / 2.0 - (k / pw) as f64 - 0.5) * step,
            )
        })
        .collect();
    if pts.is_empty() {
        return r.view;
    }
    if crop {
        let (ax, ay) = pts[rng.below(pts.len())];
        let height = h0 * 0.5f64.powf(rng.range(CROP_STOPS.0, CROP_STOPS.1));
        let angle = rng.range(0.0, 360.0);
        // the anchor goes somewhere off-centre in the frame
        let (ox, oy) = (rng.range(-0.35, 0.35) * height * ASPECT, rng.range(-0.35, 0.35) * height);
        let (s, co) = angle.to_radians().sin_cos();
        return View { center: [ax - (ox * co - oy * s), ay - (ox * s + oy * co)], height, angle };
    }
    if matches!(f, Family::Newton { .. }) {
        // the Julia set of a Newton map runs off to infinity; there is no whole to fit
        r.view.height = rng.range(2.2, 3.6);
        return r.view;
    }
    // principal axis of the drawn set
    let n = pts.len() as f64;
    let (mx, my) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for p in &pts {
        sxx += (p.0 - mx) * (p.0 - mx);
        syy += (p.1 - my) * (p.1 - my);
        sxy += (p.0 - mx) * (p.1 - my);
    }
    let lop = ((sxx - syy).hypot(2.0 * sxy)) / (sxx + syy).max(1e-12);
    // nearly round sets, and sets already lying along an axis, stay as they are: that keeps mirror symmetries exact
    let mut angle = if lop < 0.1 { 0.0 } else { 0.5 * (2.0 * sxy).atan2(sxx - syy).to_degrees() };
    let quarter = (angle / 90.0).round() * 90.0;
    if (angle - quarter).abs() < 1.0 {
        angle = quarter.rem_euclid(360.0);
    }
    let (s, co) = angle.to_radians().sin_cos();
    let turned = |p: &(f64, f64)| (p.0 * co + p.1 * s, -p.0 * s + p.1 * co);
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for p in &pts {
        let (u, v) = turned(p);
        (x0, x1, y0, y1) = (x0.min(u), x1.max(u), y0.min(v), y1.max(v));
    }
    // a family with a built-in rotation has its centre at the origin; phoenix does not
    let centred = f.free_rotation() >= 2;
    // with the camera on the origin the frame must reach as far as the set does on either side:
    // a three-fold set is not as wide to the left as to the right
    let (wide, tall) = if centred {
        (2.0 * x0.abs().max(x1.abs()), 2.0 * y0.abs().max(y1.abs()))
    } else {
        (x1 - x0, y1 - y0)
    };
    let height = (tall.max(wide / ASPECT) + 2.0 * step) * rng.range(MARGIN.0, MARGIN.1);
    let center = if centred {
        [0.0, 0.0]
    } else {
        let (u, v) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        [u * co - v * s, u * s + v * co]
    };
    View { center, height, angle }
}

/// A small change to a frame already in the archive: nudge the parameter, or the camera.
fn mutate(parent: &Recipe, rng: &mut Rng) -> Recipe {
    let mut r = parent.clone();
    let zoom = r.view.height / whole_height(r.family);
    if rng.unit() < 0.5 {
        let s = 0.02 * zoom.min(1.0);
        r.c = [r.c[0] + s * rng.normal(), r.c[1] + s * rng.normal()];
    } else {
        let h = r.view.height;
        r.view.center =
            [r.view.center[0] + 0.1 * h * rng.normal(), r.view.center[1] + 0.1 * h * rng.normal()];
        r.view.height = h * (0.2 * rng.normal()).exp();
        r.view.angle = (r.view.angle + 10.0 * rng.normal()).rem_euclid(360.0);
    }
    r
}

/// How candidates are proposed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Strategy {
    /// Parameters at the edge of the locus, fitted views and anchored crops, mutation of elites.
    Hunt,
    /// The control: parameters and cameras drawn blind from the same ranges.
    Random,
}

fn blind(row: usize, rng: &mut Rng) -> Recipe {
    let f = family(row, rng);
    let c = any_c(f, rng);
    let h0 = whole_height(f);
    let height = h0 * 0.5f64.powf(rng.range(0.0, 5.0));
    let center = [rng.range(-0.5, 0.5) * h0, rng.range(-0.5, 0.5) * h0];
    Recipe {
        family: f,
        c: [c.0, c.1],
        view: View { center, height, angle: rng.range(0.0, 360.0) },
        max_iter: HUNT_ITER,
        look: Look::default(),
    }
}

fn fresh(row: usize, rng: &mut Rng) -> Recipe {
    let f = family(row, rng);
    let c = edge_c(f, rng);
    let crop = rng.unit() < 0.5;
    Recipe {
        family: f,
        c: [c.0, c.1],
        view: frame(f, c, crop, rng),
        max_iter: HUNT_ITER,
        look: Look::default(),
    }
}

// ---------------------------------------------------------------------------------------------
// the loop

/// What scoring a recipe yields. `None` means "not worth filing".
pub struct Eval {
    pub score: f64,
    pub cell: usize,
    pub terms: Terms,
    pub hash: Vec<u8>,
}

/// The real judge: render at the scoring size, apply v1, drop anything a gate closed on.
pub fn judge(r: &Recipe) -> Option<Eval> {
    let (f, t) = score::score(r);
    (t.v1 > 0.0).then(|| Eval { score: t.v1, cell: cell(r.family, &t), terms: t, hash: hash(&f) })
}

pub struct Config {
    pub seed: u64,
    pub candidates: u64,
    pub strategy: Strategy,
    /// Share of proposals that are mutations of elites, once there are elites.
    pub mutate: f64,
}

impl Config {
    pub fn new(seed: u64, candidates: u64) -> Config {
        Config { seed, candidates, strategy: Strategy::Hunt, mutate: 0.4 }
    }
}

/// Candidates scored in parallel before they are filed, in order.
pub const BATCH: u64 = 512;

/// Run the search. `log` gets one JSON line per frame filed and a summary line at the end;
/// `progress` is called after every batch with (candidates so far, the archive).
pub fn hunt(
    cfg: &Config,
    eval: impl Fn(&Recipe) -> Option<Eval> + Sync,
    mut log: Option<&mut dyn Write>,
    mut progress: impl FnMut(u64, &Archive),
) -> Archive {
    let mut archive = Archive { seed: cfg.seed, candidates: 0, elites: Vec::new() };
    let mut done = 0;
    let mut gated = 0u64;
    while done < cfg.candidates {
        let batch = BATCH.min(cfg.candidates - done);
        // parents are chosen here, in order, from the archive as it stands before the batch
        let jobs: Vec<(u64, Option<Recipe>)> = (done..done + batch)
            .map(|i| {
                let mut rng = Rng(cfg.seed ^ i.wrapping_mul(0xd134_2543_de82_ef95));
                let parent =
                    (cfg.strategy == Strategy::Hunt && !archive.elites.is_empty() && rng.unit() < cfg.mutate)
                        .then(|| archive.elites[rng.below(archive.elites.len())].recipe.clone());
                (i, parent)
            })
            .collect();
        let scored: Vec<(u64, Recipe, Option<Eval>)> = jobs
            .into_par_iter()
            .map(|(i, parent)| {
                let mut rng = Rng(!cfg.seed ^ i.wrapping_mul(0xd134_2543_de82_ef95));
                let r = match (&parent, cfg.strategy) {
                    (Some(p), _) => mutate(p, &mut rng),
                    (None, Strategy::Hunt) => fresh((i % 8) as usize, &mut rng),
                    (None, Strategy::Random) => blind((i % 8) as usize, &mut rng),
                };
                let e = eval(&r);
                (i, r, e)
            })
            .collect();
        for (i, recipe, e) in scored {
            let Some(e) = e else {
                gated += 1;
                continue;
            };
            let elite = Elite { recipe, score: e.score, cell: e.cell, terms: e.terms, hash: e.hash };
            let line = log.is_some().then(|| serde_json::json!({"candidate": i, "cell": elite.cell, "score": elite.score, "terms": elite.terms, "recipe": elite.recipe}));
            if archive.insert(elite)
                && let (Some(log), Some(line)) = (log.as_mut(), line)
            {
                let _ = writeln!(log, "{line}");
            }
        }
        done += batch;
        archive.candidates = done;
        progress(done, &archive);
    }
    if let Some(log) = log.as_mut() {
        let _ = writeln!(
            log,
            "{}",
            serde_json::json!({"summary": {"seed": cfg.seed, "candidates": done, "gated_out": gated,
                "cells_filled": archive.filled(), "elites": archive.elites.len(), "quality": archive.quality()}})
        );
    }
    archive
}
