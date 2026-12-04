//! Field to colour. The palette is a gradient through OKLab, the position along it is the
//! histogram-equalised smooth count, and the distance estimate draws the set itself as a thin
//! bright line that survives where it is narrower than a pixel.

use crate::recipe::Recipe;
use crate::render::{C, Field, Grid, Plane, Sample, render, row};
use rayon::prelude::*;

/// A gradient from the far field (position 0) to the edge of the set (position 1), the colour of
/// points that never escape, and the colour of the line drawn along the set.
pub struct Palette {
    pub name: &'static str,
    pub stops: &'static [(f32, u32)],
    pub ink: u32,
    pub spark: u32,
}

/// Dark first: these are meant to sit behind windows. Lightness rises along every gradient and
/// stops short of white (the first set glared); each top has its own hue and its spark is that top
/// a little lighter (the second set all ended in one cream, and lace looked the same in every
/// palette); the ink is a shade off the far field, so the inside of a set reads as a body and not
/// as a hole. The first four are quiet, the last four hot.
pub static PALETTES: [Palette; 8] = [
    Palette {
        name: "squid-ink",
        stops: &[(0.0, 0x05080c), (0.40, 0x0b1f33), (0.70, 0x1d5c74), (0.90, 0x62aeb0), (1.0, 0xc4e0da)],
        ink: 0x07111c,
        spark: 0xd2e9e3,
    },
    Palette {
        name: "miso-teal",
        stops: &[
            (0.0, 0x050c0d),
            (0.40, 0x0c2a2e),
            (0.66, 0x25686a),
            (0.82, 0x568c80),
            (0.91, 0xc0965c),
            (1.0, 0xe6dcc4),
        ],
        ink: 0x08181a,
        spark: 0xf0e8d4,
    },
    Palette {
        name: "black-sesame",
        stops: &[(0.0, 0x08090a), (0.40, 0x1b1d20), (0.70, 0x4a4e53), (0.90, 0x9a9b98), (1.0, 0xd8d6ce)],
        ink: 0x101113,
        spark: 0xe2e0d8,
    },
    Palette {
        name: "fig-honey",
        stops: &[
            (0.0, 0x09070d),
            (0.40, 0x261b37),
            (0.68, 0x5a4472),
            (0.84, 0x98646a),
            (0.93, 0xcc9a52),
            (1.0, 0xead29a),
        ],
        ink: 0x130e1b,
        spark: 0xf2dfb0,
    },
    Palette {
        name: "saffron-smoke",
        stops: &[
            (0.0, 0x0a0b0e),
            (0.40, 0x1f1e24),
            (0.55, 0x45291b),
            (0.70, 0x804818),
            (0.88, 0xd0922a),
            (1.0, 0xe6c66c),
        ],
        ink: 0x1a120d,
        spark: 0xf0d890,
    },
    Palette {
        name: "beet-brine",
        stops: &[(0.0, 0x0c070d), (0.40, 0x2a0e2b), (0.68, 0x72204a), (0.88, 0xbd607a), (1.0, 0xecd2c6)],
        ink: 0x180a19,
        spark: 0xf5e0d6,
    },
    Palette {
        name: "matcha-dusk",
        stops: &[(0.0, 0x060b09), (0.40, 0x10251d), (0.70, 0x35643f), (0.90, 0x8eb068), (1.0, 0xd9e0aa)],
        ink: 0x0a1511,
        spark: 0xe3e9be,
    },
    Palette {
        name: "plum-ember",
        stops: &[
            (0.0, 0x08060f),
            (0.32, 0x26103a),
            (0.58, 0x64204f),
            (0.77, 0xa8483e),
            (0.91, 0xd98c46),
            (1.0, 0xf0c48c),
        ],
        ink: 0x140a20,
        spark: 0xf6d8ae,
    },
];

pub fn palette(name: &str) -> Option<&'static Palette> {
    PALETTES.iter().find(|p| p.name == name)
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}
fn hex(c: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| srgb_to_linear(((c >> s) & 255) as f32 / 255.0))
}

// OKLab, Björn Ottosson's published matrices.
fn to_oklab(c: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * c[0] + 0.536_332_55 * c[1] + 0.051_445_995 * c[2]).cbrt();
    let m = (0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_396_96 * c[2]).cbrt();
    let s = (0.088_302_46 * c[0] + 0.281_718_85 * c[1] + 0.629_978_7 * c[2]).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}
fn from_oklab(c: [f32; 3]) -> [f32; 3] {
    let l = (c[0] + 0.396_337_78 * c[1] + 0.215_803_76 * c[2]).powi(3);
    let m = (c[0] - 0.105_561_346 * c[1] - 0.063_854_17 * c[2]).powi(3);
    let s = (c[0] - 0.089_484_18 * c[1] - 1.291_485_5 * c[2]).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

const LUT: usize = 1024;

/// The gradient is entered at rank^GAMMA: equal shares of the picture per rank would give the far
/// field half the palette, and a desktop wants the far field dark and the halo narrow. (1.7 at
/// first; every reviewer of the first sheet said the halos were as big as the sets.)
pub const GAMMA: f32 = 2.5;

impl Palette {
    /// The gradient as linear RGB: a smooth curve through the stops in OKLab, so that the middle
    /// of a ramp is not mud and a stop is not a visible ridge in a slow glow. The curve is a cubic
    /// through each pair of stops whose slope at a stop is the harmonic mean of the slopes either
    /// side (zero where they disagree in sign), which keeps every channel between its stops.
    fn lut(&self) -> Vec<[f32; 3]> {
        let x: Vec<f32> = self.stops.iter().map(|s| s.0).collect();
        let y: Vec<[f32; 3]> = self.stops.iter().map(|s| to_oklab(hex(s.1))).collect();
        let n = x.len();
        let secant = |k: usize, ch: usize| (y[k + 1][ch] - y[k][ch]) / (x[k + 1] - x[k]);
        let slope = |k: usize, ch: usize| {
            if k == 0 {
                secant(0, ch)
            } else if k == n - 1 {
                secant(n - 2, ch)
            } else {
                let (a, b) = (secant(k - 1, ch), secant(k, ch));
                if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
            }
        };
        (0..LUT)
            .map(|i| {
                let t = i as f32 / (LUT - 1) as f32;
                let k = x.iter().position(|&v| v >= t).unwrap_or(n - 1).clamp(1, n - 1) - 1;
                let h = x[k + 1] - x[k];
                let u = ((t - x[k]) / h).clamp(0.0, 1.0);
                let (u2, u3) = (u * u, u * u * u);
                from_oklab([0, 1, 2].map(|ch| {
                    (2.0 * u3 - 3.0 * u2 + 1.0) * y[k][ch]
                        + (u3 - 2.0 * u2 + u) * h * slope(k, ch)
                        + (3.0 * u2 - 2.0 * u3) * y[k + 1][ch]
                        + (u3 - u2) * h * slope(k + 1, ch)
                }))
            })
            .collect()
    }
}

/// Histogram equalisation: the rank of a smooth count among the resolved pixels of a pilot frame,
/// so every part of the gradient gets the same share of the picture.
pub struct Tone {
    q: Vec<f32>,
}

impl Tone {
    pub fn new(pilot: &Field) -> Tone {
        let mut v: Vec<f32> =
            (0..pilot.mu.len()).filter(|&k| !pilot.inside(k)).map(|k| pilot.mu[k]).collect();
        v.sort_by(f32::total_cmp);
        let q = match v.len() {
            0 => vec![0.0, 1.0],
            n => (0..=255).map(|k| v[k * (n - 1) / 255]).collect(),
        };
        Tone { q }
    }

    /// 0 for the fastest pixel of the pilot, 1 for the slowest.
    pub fn rank(&self, mu: f32) -> f32 {
        let hi = self.q.partition_point(|&v| v < mu);
        if hi == 0 {
            return 0.0;
        }
        if hi == self.q.len() {
            return 1.0;
        }
        let (a, b) = (self.q[hi - 1], self.q[hi]);
        let f = if b > a { (mu - a) / (b - a) } else { 0.0 };
        (hi as f32 - 1.0 + f) / (self.q.len() - 1) as f32
    }
}

/// Everything needed to turn one sample into linear RGB.
pub struct Painter {
    lut: Vec<[f32; 3]>,
    ink: [f32; 3],
    spark: [f32; 3],
    tone: Tone,
    glow: f32,
    /// half-width of the line along the set, in plane units
    reach: f32,
    max_iter: u32,
}

impl Painter {
    pub fn new(r: &Recipe, pilot: &Field) -> Painter {
        let p = palette(&r.look.palette).unwrap_or(&PALETTES[0]);
        Painter {
            lut: p.lut(),
            ink: hex(p.ink),
            spark: hex(p.spark),
            tone: Tone::new(pilot),
            glow: r.look.glow as f32,
            // a fixed share of the frame, so a picture looks the same at every pixel size
            reach: (r.view.height * 0.0012) as f32,
            max_iter: r.max_iter,
        }
    }

    #[inline]
    pub fn paint(&self, s: Sample) -> [f32; 3] {
        if s.n >= self.max_iter {
            return self.ink;
        }
        let t = self.tone.rank(s.mu).powf(GAMMA);
        let base = self.lut[(t * (LUT - 1) as f32) as usize];
        if self.glow == 0.0 || !s.de.is_finite() {
            return base;
        }
        let d = s.de / self.reach;
        mix(base, self.spark, self.glow / (1.0 + d * d))
    }
}

/// ±half a level of noise, fixed per pixel and channel: dark gradients band in 8 bits without it.
#[inline]
fn dither(i: usize, j: usize, ch: usize) -> f32 {
    let mut h =
        (i as u32).wrapping_mul(0x9e37_79b1) ^ (j as u32).wrapping_mul(0x85eb_ca6b) ^ (ch as u32) << 30;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32 - 0.5
}

#[inline]
fn quantise(lin: [f32; 3], i: usize, j: usize) -> [u8; 3] {
    [0, 1, 2].map(|ch| {
        (linear_to_srgb(lin[ch].clamp(0.0, 1.0)) * 255.0 + 0.5 + dither(i, j, ch)).clamp(0.0, 255.0) as u8
    })
}

/// The pilot frame that sets the tone curve: same view, about 400 pixels wide.
fn pilot(r: &Recipe, w: usize, h: usize) -> Field {
    let k = (w.max(h) as f64 / 400.0).max(1.0);
    render(r, (w as f64 / k).round().max(1.0) as usize, (h as f64 / k).round().max(1.0) as usize, false)
}

/// The picture: RGB8, `ss` x `ss` samples per pixel averaged in linear light.
pub fn image(r: &Recipe, w: usize, h: usize, ss: usize) -> Vec<u8> {
    let painter = Painter::new(r, &pilot(r, w, h));
    let g = Grid::new(&r.view, w, h);
    let plane = Plane::Julia(C(r.c[0], r.c[1]));
    let de = r.look.glow > 0.0;
    let per = ss * ss;
    let mut out = vec![0u8; w * h * 3];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(j, line)| {
        let mut samples = Vec::with_capacity(w * per);
        row(r.family, plane, &g, (j, w, ss), r.max_iter, de, false, &mut samples);
        for (i, px) in samples.chunks(per).enumerate() {
            let mut acc = [0f32; 3];
            for &s in px {
                let p = painter.paint(s);
                acc = [0, 1, 2].map(|k| acc[k] + p[k]);
            }
            line[i * 3..i * 3 + 3].copy_from_slice(&quantise(acc.map(|v| v / per as f32), i, j));
        }
    });
    out
}

/// Colour a field that already exists (the explorer and the contact sheet do this), toned by itself.
pub fn paint_field(r: &Recipe, f: &Field) -> Vec<u8> {
    let painter = Painter::new(r, f);
    let mut out = vec![0u8; f.w * f.h * 3];
    out.par_chunks_mut(3).enumerate().for_each(|(k, px)| {
        let s = Sample { n: f.n[k], mu: f.mu[k], de: f.de[k], aux: f.aux[k] };
        px.copy_from_slice(&quantise(painter.paint(s), k % f.w, k / f.w));
    });
    out
}

/// Halve a picture: `rgb` is 2w x 2h pixels, the result w x h, each pixel the mean of four in
/// linear light. The explorer's half-blocks are big pixels; this takes the grit out of them.
pub fn halve(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let lin = |v: u8| srgb_to_linear(v as f32 / 255.0);
    (0..w * h * 3)
        .map(|k| {
            let (i, j, ch) = (k / 3 % w, k / 3 / w, k % 3);
            let at = |di: usize, dj: usize| lin(rgb[((2 * j + dj) * 2 * w + 2 * i + di) * 3 + ch]);
            let mean = (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4.0;
            (linear_to_srgb(mean) * 255.0 + 0.5) as u8
        })
        .collect()
}
