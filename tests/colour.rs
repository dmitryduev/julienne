//! Field to colour, held to what docs/DETAILS.md says about it. Nothing here compares a picture
//! with itself: the expected bytes are worked out from the palette table and from the samples.

use julienne::colour::{self, PALETTES, Painter};
use julienne::recipe::{Family, Look, Recipe, View};
use julienne::render::{Field, Sample, render};

/// sRGB, as IEC 61966-2-1 has it, written here a second time on purpose.
fn encode(lin: f64) -> f64 {
    let v = lin.clamp(0.0, 1.0);
    255.0 * if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}
fn decode(v: u32) -> f64 {
    let v = v as f64 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
/// 0xRRGGBB as linear light.
fn linear(hex: u32) -> [f64; 3] {
    [decode(hex >> 16 & 255), decode(hex >> 8 & 255), decode(hex & 255)]
}

/// A pilot frame of 256 escaping pixels with smooth counts 0, 1, ..., 255, so that the rank of a
/// smooth count `mu` is `mu / 255`.
fn ramp() -> Field {
    let n = 256;
    Field {
        w: n,
        h: 1,
        max_iter: 1000,
        n: (0..n as u32).collect(),
        mu: (0..n).map(|k| k as f32).collect(),
        de: vec![f32::INFINITY; n],
        aux: vec![0; n],
    }
}

/// The painter against the palette table: ink inside, the gradient entered at rank^2.5 and passing
/// through every stop, and the line along the set: 35% of the way to the spark on the set itself,
/// falling as 1 / (1 + (d / reach)^2) with reach = 0.12% of the frame height.
#[test]
fn the_painter_follows_the_palette() {
    for p in &PALETTES {
        let r = Recipe {
            family: Family::Poly { n: 2 },
            c: [0.0, 0.0],
            view: View { center: [0.0, 0.0], height: 2.0, angle: 0.0 },
            max_iter: 1000,
            look: Look { palette: p.name.into(), ..Look::default() },
        };
        assert_eq!(r.look.glow, 0.35, "the default glow");
        let painter = Painter::new(&r, &ramp());
        let paint = |n: u32, mu: f64, de: f32| painter.paint(Sample { n, mu: mu as f32, de, aux: 0 });
        let levels = |c: [f32; 3]| c.map(|v| encode(v as f64));
        let off = |c: [f32; 3], hex: u32| {
            let want = linear(hex).map(encode);
            (0..3).map(|k| (levels(c)[k] - want[k]).abs()).fold(0.0, f64::max)
        };

        // a point that never escapes is ink, whatever else is known about it
        let ink = off(paint(1000, 1000.0, 0.0), p.ink);
        assert!(ink < 0.01, "{}: ink is {ink} levels off", p.name);

        // the gradient goes through its stops: stop x is where rank^2.5 = x
        let mut worst = 0f64;
        for &(x, hex) in p.stops {
            let mu = 255.0 * (x as f64).powf(1.0 / 2.5);
            worst = worst.max(off(paint(5, mu, f32::INFINITY), hex));
        }
        // the lookup table has 1024 entries and is read without interpolation
        eprintln!("{}: ink {ink:.1e} levels off, the worst stop {worst:.3} levels off", p.name);
        // measured: 0.16 to 0.50 of a level
        assert!(worst < 0.8, "{}: {worst} levels off a stop", p.name);

        // the line along the set
        let (mu, reach) = (200.0, 0.0012 * 2.0f32);
        let base = paint(5, mu, f32::INFINITY);
        for (d, share) in [(0.0, 0.35), (1.0, 0.35 / 2.0), (2.0, 0.35 / 5.0), (3.0, 0.035)] {
            let got = paint(5, mu, d * reach);
            for k in 0..3 {
                let want = base[k] as f64 + (linear(p.spark)[k] - base[k] as f64) * share;
                assert!((got[k] as f64 - want).abs() < 2e-6, "{}: glow at {d} reaches", p.name);
            }
        }
    }
}

/// The picture is its samples: every byte is the 2 x 2 samples of its pixel, painted, averaged in
/// linear light and encoded, to within the half level of dither and the half level of rounding;
/// and the dither has no bias.
#[test]
fn a_picture_is_the_linear_light_mean_of_its_samples() {
    let text = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/recipes.json"));
    let all: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    // one recipe of each family: z^2 + c, z^2 + c/z^2, Newton for z^3 - 1, phoenix
    for at in [1, 4, 6, 9] {
        let r = Recipe::from_json(&all[at].to_string()).unwrap();
        let (w, h, ss) = (320, 208, 2);
        let got = colour::image(&r, w, h, ss);
        // up to 400 pixels wide the pilot frame is the frame itself, one sample a pixel
        let painter = Painter::new(&r, &render(&r, w, h, false));
        // the samples of pixel (i, j) are the pixel centres (2i + a, 2j + b) of the frame at twice the size
        let fine = render(&r, ss * w, ss * h, true);
        let (mut worst, mut bias) = (0f64, 0f64);
        for (k, px) in got.chunks(3).enumerate() {
            let mut sum = [0f32; 3];
            for q in 0..ss * ss {
                let s = (ss * (k / w) + q / ss) * ss * w + ss * (k % w) + q % ss;
                let c =
                    painter.paint(Sample { n: fine.n[s], mu: fine.mu[s], de: fine.de[s], aux: fine.aux[s] });
                sum = [0, 1, 2].map(|ch| sum[ch] + c[ch]);
            }
            for ch in 0..3 {
                let d = px[ch] as f64 - encode((sum[ch] / (ss * ss) as f32) as f64);
                (worst, bias) = (worst.max(d.abs()), bias + d);
            }
        }
        bias /= got.len() as f64;
        eprintln!(
            "{}: worst {worst:.4} levels from the mean of the samples, bias {bias:+.5}",
            r.family.name()
        );
        assert!(worst < 1.001, "{}: {worst} levels", r.family.name());
        // measured: 0.9988, 0.9991, 0.9990, 0.9974 levels; bias -0.0004, -0.0006, -0.0003, -0.0013
        assert!(bias.abs() < 0.002, "{}: bias {bias}", r.family.name());
    }
}

/// Halving a picture averages four pixels in linear light: black and white make sRGB 188, not 128.
#[test]
fn halve_averages_in_linear_light() {
    let grey = |v: u8| [v; 3];
    let four = |a: u8, b: u8, c: u8, d: u8| [grey(a), grey(b), grey(c), grey(d)].concat();
    assert_eq!(colour::halve(&four(0, 255, 255, 0), 1, 1), grey(188));
    assert_eq!(colour::halve(&four(77, 77, 77, 77), 1, 1), grey(77));
    // each of the four counts once: one white pixel in any corner is sRGB 137
    for corner in 0..4 {
        let mut px = [0u8; 4];
        px[corner] = 255;
        assert_eq!(colour::halve(&four(px[0], px[1], px[2], px[3]), 1, 1), grey(137), "corner {corner}");
    }
    // and pixel (i, j) of the result is pixels (2i.., 2j..) of the picture
    let wide: Vec<u8> = [four(255, 255, 0, 0), four(255, 255, 0, 0)].concat(); // 4 x 2: white left, black right
    assert_eq!(colour::halve(&wide, 2, 1), [grey(255), grey(0)].concat());
}

/// OKLab from linear light, from Björn Ottosson's page and not from src/colour.rs.
fn oklab(c: [f32; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|v| v as f64);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// Between two stops no gradient leaves them: lightness and both colour axes of OKLab stay between
/// their values at the stops (a curve that overshoots puts a ridge, or a tint that is in neither
/// stop, into a slow glow). And so lightness never falls from the far field to the set.
#[test]
fn no_gradient_overshoots_its_stops() {
    for p in &PALETTES {
        let r = Recipe { look: Look { palette: p.name.into(), glow: 0.0 }, ..Recipe::quadratic(0.0, 0.0) };
        let painter = Painter::new(&r, &ramp());
        // the colour at position t of the gradient: rank t^(1/2.5)
        let at = |t: f64| {
            let mu = (255.0 * t.powf(1.0 / 2.5)) as f32;
            oklab(painter.paint(Sample { n: 5, mu, de: f32::INFINITY, aux: 0 }))
        };
        let (mut over, mut fall) = (0f64, 0f64);
        for s in p.stops.windows(2) {
            let (x0, x1) = (s[0].0 as f64, s[1].0 as f64);
            let (y0, y1) = (oklab(linear(s[0].1).map(|v| v as f32)), oklab(linear(s[1].1).map(|v| v as f32)));
            let mut before = y0[0].min(y1[0]);
            // the table is read at the entry below t, so stay three entries inside the pair of stops
            for k in 0..=200 {
                let y = at(x0 + 0.003 + (x1 - x0 - 0.006) * k as f64 / 200.0);
                for ch in 0..3 {
                    over = over.max(y0[ch].min(y1[ch]) - y[ch]).max(y[ch] - y0[ch].max(y1[ch]));
                }
                fall = fall.max(before - y[0]);
                before = y[0];
            }
        }
        eprintln!(
            "{}: furthest outside a pair of stops {over:.2e}, largest fall in lightness {fall:.2e}",
            p.name
        );
        // exactly 0 as the curve stands. With the slope at a stop taken as the plain mean of the slopes
        // either side, the curve leaves its stops, and nothing else in the tests would say so.
        assert!(
            over < 1e-4 && fall < 1e-4,
            "{}: {over:e} outside its stops, lightness falls {fall:e}",
            p.name
        );
    }
}

/// The palette table is the one the reviewers saw: eight, the README's names in the README's
/// order, every gradient from position 0 to 1, and not a digit of it changed since (a typo in a
/// hex stop is a ridge of the wrong colour that no property of colour can call wrong).
#[test]
fn the_palette_table_is_the_reviewed_one() {
    let names: Vec<&str> = PALETTES.iter().map(|p| p.name).collect();
    let reviewed = [
        "squid-ink",
        "miso-teal",
        "black-sesame",
        "fig-honey",
        "saffron-smoke",
        "beet-brine",
        "matcha-dusk",
        "plum-ember",
    ];
    assert_eq!(names, reviewed);
    let mut sum = 0xcbf2_9ce4_8422_2325u64; // FNV-1a over every number of the table
    let mut eat = |v: u32| {
        for b in v.to_le_bytes() {
            sum = (sum ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for p in &PALETTES {
        assert!(std::ptr::eq(colour::palette(p.name).unwrap(), p));
        assert_eq!((p.stops[0].0, p.stops[p.stops.len() - 1].0), (0.0, 1.0), "{}", p.name);
        assert!(p.stops.windows(2).all(|s| s[0].0 < s[1].0), "{}: stops out of order", p.name);
        for &(at, hex) in p.stops {
            eat(at.to_bits());
            eat(hex);
        }
        eat(p.ink);
        eat(p.spark);
    }
    assert!(colour::palette("mauve").is_none());
    assert_eq!(
        sum, 14_957_515_654_257_451_758,
        "the palette table changed: if on purpose, the new sum goes here"
    );
}
