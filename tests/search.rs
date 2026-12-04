//! The hunt: it finds what is planted, it beats blind proposals at the same budget, it is a
//! function of its seed, and what it files is neither degenerate nor twice the same picture.

use julienne::recipe::{Family, Recipe};
use julienne::score::{self, Terms};
use julienne::search::{self, Archive, Config, DUPLICATE, Elite, Eval, Rng, Strategy};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn real_hunt(seed: u64, candidates: u64, strategy: Strategy) -> Archive {
    let mut cfg = Config::new(seed, candidates);
    cfg.strategy = strategy;
    search::hunt(&cfg, search::judge, None, |_, _| {})
}

/// splitmix64 as published (Steele, Lea and Flood; Vigna's reference code): from state 0 the
/// first three outputs are these.
#[test]
fn rng_is_splitmix64() {
    let mut r = Rng(0);
    assert_eq!(
        [r.next_u64(), r.next_u64(), r.next_u64()],
        [0xe220_a839_7b1d_cdaf, 0x6e78_9e6a_a1b9_65f4, 0x06c4_5d18_8009_454f]
    );
    let mut r = Rng(42);
    assert!((0..10_000).all(|_| (0.0..1.0).contains(&r.unit())));
    let mean = (0..100_000).map(|_| r.normal()).sum::<f64>() / 1e5;
    assert!(mean.abs() < 0.01, "normal mean {mean}"); // 3 sigma is 0.0095
}

const NO_TERMS: Terms = Terms {
    fill: 0.0,
    inside: 0.0,
    sym: 0.0,
    dim: 0.0,
    calm: 0.0,
    cut: 0.0,
    order: 1,
    mirror: 0.0,
    gate: 1.0,
    v1: 0.0,
};

/// A hash unlike any other, so the duplicate rule stays out of a synthetic test.
fn noise_hash(seed: u64) -> Vec<u8> {
    let mut r = Rng(seed);
    (0..search::HASH).map(|_| r.next_u64() as u8).collect()
}

/// A planted optimum: the score is a bump at one parameter of z^2 + c and nothing else counts.
/// The hunt must climb it; blind proposals at the same budget must not get nearly as close.
/// Measured (8192 candidates, median of five seeds): hunt 0.0015 from the target, blind 0.105.
/// (One frame per set is kept, so the hunt climbs with a single rope.)
#[test]
fn recovers_a_planted_optimum() {
    const TARGET: [f64; 2] = [-0.7435, 0.1314];
    let bump = |r: &Recipe| {
        let Family::Poly { n: 2 } = r.family else { return None };
        let d2 = (r.c[0] - TARGET[0]).powi(2) + (r.c[1] - TARGET[1]).powi(2);
        let hash = noise_hash(r.c[0].to_bits() ^ r.c[1].to_bits().rotate_left(17));
        Some(Eval { score: (-d2 / 0.02).exp(), cell: 0, terms: NO_TERMS, hash })
    };
    let miss = |strategy: Strategy| {
        median(
            (1..=5)
                .map(|seed| {
                    let mut cfg = Config::new(seed, 8192);
                    cfg.strategy = strategy;
                    let a = search::hunt(&cfg, bump, None, |_, _| {});
                    let best = a.elites.iter().max_by(|x, y| x.score.total_cmp(&y.score)).unwrap();
                    (best.recipe.c[0] - TARGET[0]).hypot(best.recipe.c[1] - TARGET[1])
                })
                .collect(),
        )
    };
    let (hunt, blind) = (miss(Strategy::Hunt), miss(Strategy::Random));
    eprintln!("planted optimum: hunt misses by {hunt:.5}, blind by {blind:.5}");
    assert!(hunt < 0.003, "hunt misses the planted optimum by {hunt}");
    assert!(blind > 35.0 * hunt, "blind search ({blind}) should be far behind the hunt ({hunt})");
}

/// The real objective, 2048 candidates each, medians of five seeds. Measured: quality (the sum
/// over cells of the best v1) 8.71 against 1.79, cells filled 50 against 20.
#[test]
fn beats_blind_search_at_equal_budget() {
    let run = |strategy| -> (Vec<f64>, Vec<f64>) {
        (1..=5)
            .map(|seed| {
                let a = real_hunt(seed, 2048, strategy);
                (a.quality(), a.filled() as f64)
            })
            .unzip()
    };
    let (hq, hc) = run(Strategy::Hunt);
    let (bq, bc) = run(Strategy::Random);
    eprintln!("hunt  quality {hq:.2?} cells {hc:?}\nblind quality {bq:.2?} cells {bc:?}");
    let (hq, hc, bq, bc) = (median(hq), median(hc), median(bq), median(bc));
    eprintln!("medians: quality {hq:.2} vs {bq:.2}, cells {hc} vs {bc}");
    assert!(hq > 3.6 * bq, "quality {hq} vs blind {bq}");
    assert!(hc >= bc + 22.0, "cells {hc} vs blind {bc}");
}

/// A run is a function of (seed, candidates): not of the clock, not of the number of threads.
#[test]
fn same_seed_same_archive() {
    let json = |a: &Archive| serde_json::to_string(a).unwrap();
    let a = real_hunt(3, 1536, Strategy::Hunt);
    let b = real_hunt(3, 1536, Strategy::Hunt);
    let two = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let c = two.install(|| real_hunt(3, 1536, Strategy::Hunt));
    assert_eq!(json(&a), json(&b), "two runs differ");
    assert_eq!(json(&a), json(&c), "two threads differ from all threads");
    assert_ne!(json(&a), json(&real_hunt(4, 1536, Strategy::Hunt)), "the seed does nothing");
}

/// What a 4096-candidate hunt files. Every frame re-scores to exactly what the archive says, sits
/// in the cell its terms name, is inside every gate, is no closer than DUPLICATE to any other
/// frame (mirror images included) and shares its set with none. Measured: 55 cells, 121 frames,
/// closest pair 0.381.
#[test]
fn files_no_duplicates_and_no_degenerates() {
    let a = real_hunt(1, 4096, Strategy::Hunt);
    eprintln!("{} cells, {} frames", a.filled(), a.elites.len());
    assert!(a.filled() >= 50, "only {} cells after 4096 candidates", a.filled());
    for e in &a.elites {
        let (_, t) = score::score(&e.recipe);
        assert_eq!(t, e.terms, "the archive's terms are not what the recipe scores");
        assert_eq!(e.score, t.v1);
        assert_eq!(e.cell, search::cell(e.recipe.family, &t));
        assert!(t.gate > 0.0 && t.v1 > 0.0);
        assert!(t.fill > score::FILL_GATE[0] && t.fill < score::FILL_GATE[3], "fill {}", t.fill);
        assert!(t.inside < score::LAKE_GATE[3], "filled set {}", t.inside);
        assert!(t.dim > score::DIM_GATE[0] && t.dim < score::DIM_GATE[3], "dimension {}", t.dim);
        assert!(t.calm > score::CALM_GATE[0] && t.calm < score::CALM_GATE[3], "calm {}", t.calm);
        assert!(t.cut < score::UNCUT_GATE[3], "cut by the frame {}", t.cut);
        assert_ne!(t.order, 0, "a frame with no angular structure is a disc or a blank");
    }
    let mut closest = f64::MAX;
    for (i, x) in a.elites.iter().enumerate() {
        for y in &a.elites[i + 1..] {
            closest = closest.min(search::distance(&x.hash, &y.hash));
            assert!(!search::same_set(&x.recipe, &y.recipe), "one set, two frames: {:?}", x.recipe.c);
        }
    }
    eprintln!("closest pair {closest:.3}");
    assert!(closest >= DUPLICATE, "two frames {closest} apart are the same picture");
    // the sheet: 64 distinct frames, each row one family
    let tiles = a.tiles();
    assert_eq!(tiles.len(), 64);
    let shown: Vec<&Elite> = tiles.iter().flatten().collect();
    assert_eq!(shown.len(), 64, "a family ran dry");
    for (i, x) in shown.iter().enumerate() {
        assert_eq!(search::row(x.recipe.family), i / 8, "tile {} is in the wrong row", i + 1);
        assert!(shown[i + 1..].iter().all(|y| y.recipe != x.recipe), "tile {} appears twice", i + 1);
    }
}

fn elite(cell: usize, score: f64, seed: u64) -> Elite {
    // parameters 0.1 apart: different sets
    let mut recipe = Recipe::quadratic(seed as f64 * 0.1, 0.0);
    recipe.family = [Family::Poly { n: 2 }, Family::Poly { n: 3 }][cell / 8];
    Elite { recipe, score, cell, terms: NO_TERMS, hash: noise_hash(seed) }
}

/// The filing rules, on frames made up for the purpose.
#[test]
fn archive_rules() {
    let mut a = Archive::default();
    // a cell keeps its best PER_CELL
    for (k, s) in [0.5, 0.2, 0.9, 0.1, 0.7].into_iter().enumerate() {
        a.insert(elite(0, s, k as u64));
    }
    let mut kept: Vec<f64> = a.elites.iter().map(|e| e.score).collect();
    kept.sort_by(f64::total_cmp);
    assert_eq!(search::PER_CELL, 3);
    assert_eq!(kept, [0.5, 0.7, 0.9]);
    // the same picture again (same hash) with a lower score is refused, wherever it wants to go
    let mut twin = elite(9, 0.8, 2);
    assert!(!a.insert(twin.clone()));
    // its mirror image is the same picture
    let mirrored: Vec<u8> = (0..search::HASH).map(|k| twin.hash[k / 16 * 16 + 15 - k % 16]).collect();
    assert_eq!(search::distance(&twin.hash, &mirrored), 0.0);
    // with a higher score it gets in, and the frame it duplicates leaves
    twin.score = 0.95;
    assert!(a.insert(twin));
    assert_eq!(a.elites.iter().filter(|e| e.hash == noise_hash(2)).count(), 1);
    assert_eq!(a.elites.len(), 3);
    assert_eq!((a.filled(), a.quality()), (2, 0.7 + 0.95));
    // tiles: cell 0 and cell 9 show their best; the other cells of row 0 get the understudy
    let tiles = a.tiles();
    assert_eq!(tiles[0].as_ref().unwrap().score, 0.7);
    assert_eq!(tiles[9].as_ref().unwrap().score, 0.95);
    assert_eq!(tiles.iter().flatten().count(), 3);
    assert_eq!(tiles[1].as_ref().unwrap().score, 0.5);
    // a stand-in can be culled too: tile 2 shows the understudy in the palette of another seat,
    // and it is the frame that goes, whatever it wears (on a copy: the next lines need it)
    assert_eq!(a.clone().cull(&[2]), 1, "culling a stand-in");
    // culling tile 1 promotes the understudy
    assert_eq!(a.cull(&[1]), 1);
    assert_eq!(a.tiles()[0].as_ref().unwrap().score, 0.5);
    assert_eq!(a.cull(&[0, 65, 64]), 0, "numbers off the sheet are ignored");
    // the same set again (a parameter 0.01 away) with another look: refused while it scores less
    // than the frame of its set, let in when it scores more, and then that frame leaves
    let mut cousin = elite(8, 0.4, 77);
    cousin.recipe = Recipe::quadratic(0.01, 0.0); // the frame made with seed 0 has c = 0 and scores 0.5
    assert!(search::same_set(&cousin.recipe, &elite(0, 0.0, 0).recipe));
    assert!(!search::same_set(&cousin.recipe, &elite(0, 0.0, 1).recipe), "0.09 apart is another set");
    assert!(!search::same_set(&cousin.recipe, &elite(8, 0.0, 0).recipe), "another family is another set");
    assert!(!a.insert(cousin.clone()), "0.4 does not beat the 0.5 of its own set");
    cousin.score = 0.6;
    assert!(a.insert(cousin));
    let mut kept: Vec<f64> = a.elites.iter().map(|e| e.score).collect();
    kept.sort_by(f64::total_cmp);
    assert_eq!(kept, [0.6, 0.95], "the beaten frame of the set is gone");
}

/// Filing never makes the archive worse. A thousand made-up frames, many of them duplicates of one
/// another across cells: after every filing the sum of the cells' best scores is no lower than
/// before, and no two frames in the archive are the same picture. (The rule this replaced let a
/// newcomer evict the best frame of another cell while sitting third in its own: an independent
/// review counted 120 such steps in a 30,000-candidate hunt, 56 of them emptying a cell.)
#[test]
fn filing_never_lowers_quality() {
    let mut rng = Rng(11);
    let mut a = Archive::default();
    let (mut refused_for_quality, mut evictions) = (0, 0);
    for k in 0..1000 {
        // 60 looks shared among a thousand frames, so most newcomers have twins somewhere
        let mut e = elite(rng.below(16), rng.unit(), 1000 + rng.below(60) as u64);
        e.recipe = Recipe::quadratic(k as f64 * 0.1, 0.0); // every frame its own set
        let (before, had) = (a.quality(), a.elites.len());
        let twin_elsewhere =
            a.elites.iter().any(|x| x.hash == e.hash && x.cell != e.cell && x.score < e.score);
        let filed = a.insert(e);
        assert!(a.quality() >= before, "filing {k} took quality from {before} to {}", a.quality());
        refused_for_quality += (twin_elsewhere && !filed) as usize;
        evictions += (filed && a.elites.len() <= had) as usize;
        for (i, x) in a.elites.iter().enumerate() {
            assert!(
                a.elites[i + 1..].iter().all(|y| y.hash != x.hash),
                "the same picture twice after filing {k}"
            );
        }
    }
    eprintln!(
        "{} frames, {evictions} filings that evicted, {refused_for_quality} refused with a weaker twin elsewhere",
        a.elites.len()
    );
    assert!(evictions > 20 && refused_for_quality > 0, "the test must exercise both branches");
}

/// A whole view holds the whole set. With the camera on the origin, a three-fold set reaches
/// further to one side than to the other, and a frame as wide as the set, centred on the origin,
/// cut it (18 of 150 views of z^3 + c, before the frame learned to reach as far as the set does).
#[test]
fn whole_views_hold_the_whole_set() {
    use julienne::recipe::{Look, View};
    let mut rng = Rng(5);
    for n in [2, 3, 5] {
        let f = Family::Poly { n };
        let mut cut = 0;
        for _ in 0..60 {
            let c = search::edge_c(f, &mut rng);
            let view: View = search::frame(f, c, false, &mut rng);
            assert_eq!(view.center, [0.0, 0.0]);
            let r =
                Recipe { family: f, c: [c.0, c.1], view, max_iter: search::HUNT_ITER, look: Look::default() };
            let field = julienne::render::render(&r, score::W, score::H, true);
            let set = score::drawn(&r, &field);
            let on_edge = |k: usize| {
                k.is_multiple_of(score::W)
                    || k % score::W == score::W - 1
                    || k / score::W == 0
                    || k / score::W == score::H - 1
            };
            cut += (0..set.len()).any(|k| set[k] && on_edge(k)) as usize;
        }
        assert_eq!(cut, 0, "z^{n} + c: {cut} of 60 whole views touch their own border");
    }
}

/// Phoenix has no rotation of its own, so its frame is centred on the set and not on the origin,
/// and the camera is turned: the centre has to be turned with it, the right way round.
#[test]
fn whole_views_of_phoenix_are_centred_on_the_set() {
    use julienne::recipe::Look;
    let mut rng = Rng(5);
    let (mut cut, mut turned, mut off_origin, mut worst) = (0, 0, 0, 0f64);
    for k in 0..60 {
        let f = Family::Phoenix { p: [[-0.5, 0.0], [-0.3, 0.12], [0.2, 0.0]][k % 3] };
        let c = search::edge_c(f, &mut rng);
        let view = search::frame(f, c, false, &mut rng);
        turned += (view.angle.rem_euclid(180.0) > 5.0 && view.angle.rem_euclid(180.0) < 175.0) as usize;
        off_origin += (view.center[0].hypot(view.center[1]) > 0.02 * view.height) as usize;
        let r = Recipe { family: f, c: [c.0, c.1], view, max_iter: search::HUNT_ITER, look: Look::default() };
        let set = score::drawn(&r, &julienne::render::render(&r, score::W, score::H, true));
        // the box around the set, in pixels: (left, right) and (top, bottom)
        let (mut x, mut y) = ((score::W, 0), (score::H, 0));
        for k in (0..set.len()).filter(|&k| set[k]) {
            x = (x.0.min(k % score::W), x.1.max(k % score::W));
            y = (y.0.min(k / score::W), y.1.max(k / score::W));
        }
        cut += (x.0 == 0 || y.0 == 0 || x.1 == score::W - 1 || y.1 == score::H - 1) as usize;
        // its middle against the middle of the frame, in frame heights
        let off = |lo: usize, hi: usize, size: usize| ((lo + hi + 1) as f64 - size as f64).abs() / 2.0;
        worst = worst.max(off(x.0, x.1, score::W).max(off(y.0, y.1, score::H)) / score::H as f64);
    }
    eprintln!(
        "phoenix: {cut} of 60 whole views cut, {turned} turned, {off_origin} centred off the origin; \
         the worst sits {worst:.4} of a frame height off the middle of its frame"
    );
    assert!(
        turned >= 20 && off_origin >= 20,
        "{turned} turned, {off_origin} off the origin: nothing is tested"
    );
    assert_eq!(cut, 0, "phoenix: {cut} of 60 whole views touch their own border");
    // measured: 0.0060, one pixel of 166. With the centre turned the other way a set still fits
    // in its margin (no view is cut), so only this line can tell.
    assert!(worst < 0.015, "a set sits {worst} of a frame height off the middle of its frame");
}

/// The same numbers where they are used, read off what `edge_c` and `frame` hand back: a
/// parameter at the edge has a critical orbit that lasts 12 iterations or more, a crop is the
/// whole view halved one to five times, and a whole view is 1.08 to 1.3 times its set.
#[test]
fn proposals_come_out_as_the_details_say() {
    use julienne::recipe::Look;
    use julienne::render::critical_orbit;
    let f = Family::Poly { n: 2 };
    let mut rng = Rng(11);
    // the edge: every critical orbit lasts LATE iterations at least, and some last no longer
    let lasts: Vec<u32> =
        (0..600).map(|_| critical_orbit(f, search::edge_c(f, &mut rng), search::HUNT_ITER).n).collect();
    let (soonest, at_the_limit) =
        (*lasts.iter().min().unwrap(), lasts.iter().filter(|&&n| n == search::LATE).count());
    // a crop: how many times the whole view was halved (a frame with nothing in it stays whole)
    let whole = search::whole_height(f);
    let halved: Vec<f64> = (0..400)
        .map(|_| (whole / search::frame(f, search::edge_c(f, &mut rng), true, &mut rng).height).log2())
        .filter(|&stops| stops != 0.0)
        .collect();
    let (least, most) = halved.iter().fold((f64::MAX, f64::MIN), |a, &s| (a.0.min(s), a.1.max(s)));
    // a whole view: the share of the frame that the box around the set takes, along the tighter side
    let mut shares = Vec::new();
    for _ in 0..120 {
        let c = search::edge_c(f, &mut rng);
        let view = search::frame(f, c, false, &mut rng);
        let r = Recipe { family: f, c: [c.0, c.1], view, max_iter: search::HUNT_ITER, look: Look::default() };
        let set = score::drawn(&r, &julienne::render::render(&r, score::W, score::H, true));
        let (mut x, mut y) = ((score::W, 0), (score::H, 0));
        for k in (0..set.len()).filter(|&k| set[k]) {
            x = (x.0.min(k % score::W), x.1.max(k % score::W));
            y = (y.0.min(k / score::W), y.1.max(k / score::W));
        }
        if x.0 <= x.1 {
            let (wide, tall) =
                ((x.1 - x.0 + 1) as f64 / score::W as f64, (y.1 - y.0 + 1) as f64 / score::H as f64);
            shares.push(wide.max(tall));
        }
    }
    let (tightest, loosest) = shares.iter().fold((f64::MIN, f64::MAX), |a, &s| (a.0.max(s), a.1.min(s)));
    eprintln!(
        "edge: soonest escape {soonest}, {at_the_limit} of 600 at the limit; crops: {} of 400, halved {least:.3} to \
         {most:.3} times; whole views: {} of 120, the set takes {loosest:.3} to {tightest:.3} of the frame",
        halved.len(),
        shares.len()
    );
    // measured: 70 of 600 leave after exactly 12; crops halved 1.000 to 4.996 times; the set takes
    // 0.711 to 0.898 of its frame, where 1/1.3 and 1/1.08 are 0.769 and 0.926 (the frame is fitted
    // to a look at the set at half the size, and allows a pixel of that on either side)
    assert_eq!(soonest, search::LATE, "the soonest critical orbit to leave");
    assert!(at_the_limit >= 30, "{at_the_limit} of 600 last exactly {} iterations", search::LATE);
    assert!(halved.len() >= 390, "{} crops of 400", halved.len());
    assert!(
        (1.0..1.05).contains(&least) && (4.95..=5.0).contains(&most),
        "crops halved {least} to {most} times"
    );
    assert!(shares.len() >= 115, "{} whole views of 120", shares.len());
    assert!(
        (0.87..0.925).contains(&tightest),
        "the tightest whole view: its set takes {tightest} of the frame"
    );
    assert!((0.68..0.74).contains(&loosest), "the loosest whole view: its set takes {loosest} of the frame");
}

/// The numbers docs/DETAILS.md gives for the hunt are the ones the hunt uses.
#[test]
fn the_hunt_runs_on_the_numbers_in_the_details() {
    // proposals: the edge, the camera, the share of mutations
    assert_eq!(
        (search::LATE, search::HUNT_ITER, search::NEIGHBOUR, search::NEWTON_DISC),
        (12, 600, 0.02, 0.8)
    );
    assert_eq!((search::CROP_STOPS, search::MARGIN), ((1.0, 5.0), (1.08, 1.3)));
    assert_eq!(Config::new(1, 1).mutate, 0.4);
    // the archive: cells, how many each keeps, what counts as the same set and the same picture
    assert_eq!((search::CELLS, search::PER_CELL, search::DIM_EDGES), (64, 3, [1.52, 1.60, 1.68]));
    assert_eq!((search::SAME_SET, search::DUPLICATE, search::HASH), (0.05, 0.38, 2 * 16 * 10));
    assert_eq!(search::BATCH, 512);
}

/// The duplicate hash: a picture, its mirror image, a looser framing, a shifted framing and a
/// slightly turned framing of it are one picture; different sets are different pictures.
/// Measured: mirror 0.038, 1.3x looser 0.279, shifted 0.033, turned 8 degrees 0.267; and against
/// the rabbit: the dust at -0.8 + 0.156i 0.533, the basilica 0.546, the dendrite at i 0.605.
/// The threshold, 0.38, sits between the two groups.
#[test]
fn hash_knows_the_same_picture() {
    let h = |r: &Recipe| search::hash(&julienne::render::render(r, score::W, score::H, true));
    let rabbit = Recipe::quadratic(-0.123, 0.745);
    let d = |b: &Recipe| search::distance(&h(&rabbit), &h(b));
    let reframed = |f: fn(&mut Recipe)| {
        let mut r = Recipe::quadratic(-0.123, 0.745);
        f(&mut r);
        d(&r)
    };
    let same = [
        ("itself", d(&rabbit)),
        ("mirror image", reframed(|r| r.c[1] = -r.c[1])), // the conjugate parameter
        ("1.3x looser", reframed(|r| r.view.height *= 1.3)),
        ("shifted", reframed(|r| r.view.center = [0.3, -0.15])),
        ("turned 8 degrees", reframed(|r| r.view.angle = 8.0)),
    ];
    let other = [
        ("dust", d(&Recipe::quadratic(-0.8, 0.156))),
        ("basilica", d(&Recipe::quadratic(-1.0, 0.0))),
        ("dendrite", d(&Recipe::quadratic(0.0, 1.0))),
    ];
    eprintln!("same picture: {same:.3?}\nother sets: {other:.3?}");
    assert_eq!(same[0].1, 0.0);
    for (what, v) in same {
        assert!(v < 0.8 * DUPLICATE, "{what}: {v} should count as the same picture");
    }
    for (what, v) in other {
        assert!(v > 1.3 * DUPLICATE, "{what}: {v} should count as a different picture");
    }
}

/// The archive survives its file, and a file that is not an archive is refused politely.
#[test]
fn archive_file_round_trip() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("search-archive");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("archive.json");
    let mut a = real_hunt(2, 512, Strategy::Hunt);
    search::dress(&mut a);
    a.save(&path).unwrap();
    let b = Archive::load(&path).unwrap();
    assert_eq!(serde_json::to_string(&a.tiles()).unwrap(), serde_json::to_string(&b.tiles()).unwrap());
    assert!(b.elites.iter().all(|e| julienne::colour::palette(&e.recipe.look.palette).is_some()));
    std::fs::write(&path, "{\"seed\":1}").unwrap();
    assert!(Archive::load(&path).is_err());
    std::fs::write(&path, "not json").unwrap();
    assert!(Archive::load(&path).unwrap_err().contains("archive.json"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The full run of the README: 100,000 candidates. Minutes, so not part of `cargo test`;
/// `cargo test --release -- --ignored full_hunt` runs it.
#[test]
#[ignore = "the full 100,000-candidate hunt takes minutes"]
fn full_hunt_fills_the_archive() {
    let t = std::time::Instant::now();
    let a = real_hunt(1, 100_000, Strategy::Hunt);
    let dt = t.elapsed().as_secs_f64();
    eprintln!(
        "100000 candidates in {dt:.0} s: {} cells, {} frames, quality {:.2}",
        a.filled(),
        a.elites.len(),
        a.quality()
    );
    assert!(a.filled() >= 48, "{} of 64 cells", a.filled());
    assert!(a.tiles().iter().all(|t| t.is_some()), "the sheet has a hole");
    assert!(dt < 600.0, "{dt} s is over ten minutes");
}

/// The generator's distributions, not only its first three numbers: `unit` fills [0, 1) evenly,
/// `normal` has variance 1, `below` reaches every value and `range` both ends.
#[test]
fn rng_distributions() {
    let n = 200_000;
    let mut r = Rng(42);
    let u: Vec<f64> = (0..n).map(|_| r.unit()).collect();
    let mean = u.iter().sum::<f64>() / n as f64;
    let var = u.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
    let top = u.iter().cloned().fold(0.0, f64::max);
    let z: Vec<f64> = (0..n).map(|_| r.normal()).collect();
    let zvar = z.iter().map(|v| v * v).sum::<f64>() / n as f64;
    eprintln!("unit: mean {mean:.5}, variance {var:.5}, largest {top:.6}; normal: variance {zvar:.5}");
    assert!((mean - 0.5).abs() < 0.002, "{mean}"); // 3 sigma is 0.0019
    assert!((var - 1.0 / 12.0).abs() < 0.001, "{var}"); // 3 sigma is 0.0005
    assert!(top > 0.9999, "{top}");
    assert!((zvar - 1.0).abs() < 0.01, "{zvar}"); // 3 sigma is 0.0095
    let mut seen = [0; 7];
    (0..7000).for_each(|_| seen[r.below(7)] += 1);
    assert!(seen.iter().all(|&k| (800..1200).contains(&k)), "{seen:?}");
    let v: Vec<f64> = (0..10_000).map(|_| r.range(-3.0, 5.0)).collect();
    let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
    assert!((-3.0..-2.99).contains(&lo) && (4.99..5.0).contains(&hi), "[{lo}, {hi}]");
}

/// Which cell a frame is filed in, and what the cell is called: the bins are the ones in the
/// names, and symmetric means a rotation of order 2 or more or a mirror at 0.8 or better.
#[test]
fn cells_are_what_their_names_say() {
    let t = |dim: f64, order: u32, mirror: f64| Terms { dim, order, mirror, ..NO_TERMS };
    assert!(!search::symmetric(&t(1.5, 1, 0.79)));
    assert!(!search::symmetric(&t(1.5, 0, 0.0)), "order 0 is no structure, not a symmetry");
    assert!(search::symmetric(&t(1.5, 2, 0.0)), "a half turn is a symmetry");
    assert!(search::symmetric(&t(1.5, 1, 0.8)), "a mirror alone is a symmetry");
    let bins = [
        (1.40, "<1.52"),
        (1.5199, "<1.52"),
        (1.52, "1.52-1.60"),
        (1.5999, "1.52-1.60"),
        (1.60, "1.60-1.68"),
        (1.6799, "1.60-1.68"),
        (1.68, ">1.68"),
        (1.85, ">1.68"),
    ];
    let families = [
        (Family::Poly { n: 2 }, "z^2+c"),
        (Family::Poly { n: 6 }, "z^6+c"),
        (Family::Rational { n: 3, m: 2 }, "rational"),
        (Family::Newton { n: 4 }, "newton"),
        (Family::Phoenix { p: [-0.5, 0.0] }, "phoenix"),
    ];
    let mut cells = Vec::new();
    for (family, row) in families {
        for (dim, bin) in bins {
            for (order, kind) in [(1, "free-form"), (3, "symmetric")] {
                let cell = search::cell(family, &t(dim, order, 0.0));
                assert_eq!(search::cell_name(cell), format!("{row}, dimension {bin}, {kind}"));
                cells.push(cell);
            }
        }
    }
    cells.sort_unstable();
    cells.dedup();
    assert_eq!(cells.len(), 5 * 4 * 2);
    assert!(cells.iter().all(|&c| c < search::CELLS));
}

/// The four ways a rectangle fits on itself: a hash, its two mirror images and its half turn are
/// one picture. (The grids are 16 x 10, two of them.)
#[test]
fn distance_tries_both_mirrors_and_the_half_turn() {
    let h = noise_hash(5);
    let moved = |t: fn(usize, usize) -> (usize, usize)| -> Vec<u8> {
        (0..search::HASH)
            .map(|k| {
                let (i, j) = t(k % 160 % 16, k % 160 / 16);
                h[k / 160 * 160 + j * 16 + i]
            })
            .collect()
    };
    assert_eq!(search::distance(&h, &moved(|i, j| (15 - i, j))), 0.0, "left-right");
    assert_eq!(search::distance(&h, &moved(|i, j| (i, 9 - j))), 0.0, "up-down");
    assert_eq!(search::distance(&h, &moved(|i, j| (15 - i, 9 - j))), 0.0, "half turn");
    // and nothing else: the transpose of noise is other noise
    let other = search::distance(&h, &noise_hash(6));
    assert!(other > 0.45, "{other}"); // measured 0.497
}

/// Phoenix has two parameters, and both must be close for two frames to be of one set.
#[test]
fn phoenix_sets_are_told_apart_by_p_as_well() {
    let phoenix =
        |p: [f64; 2], c: [f64; 2]| Recipe { family: Family::Phoenix { p }, ..Recipe::quadratic(c[0], c[1]) };
    let a = phoenix([-0.5, 0.0], [0.56, 0.0]);
    assert!(search::same_set(&a, &phoenix([-0.52, 0.03], [0.57, -0.02])), "p and c both within 0.05");
    assert!(!search::same_set(&a, &phoenix([-0.44, 0.0], [0.56, 0.0])), "p 0.06 apart");
    assert!(!search::same_set(&a, &phoenix([-0.5, 0.0], [0.62, 0.0])), "c 0.06 apart");
}

/// A newcomer that beats its duplicate takes the duplicate's place and nobody else's, in a full
/// cell too; a stand-in on the sheet wears the palette of the seat it fills; and the seats give
/// the two smoother bins the four quiet palettes and the two rougher bins the four hot ones.
#[test]
fn duplicates_stand_ins_and_seats() {
    let mut a = Archive::default();
    for (k, s) in [0.5, 0.6, 0.7].into_iter().enumerate() {
        assert!(a.insert(elite(0, s, k as u64)));
    }
    // the same picture as the 0.6 (its hash), of another set, in the same cell, a little better
    let twin = Elite { hash: noise_hash(1), ..elite(0, 0.65, 9) };
    assert!(a.insert(twin));
    let mut kept: Vec<f64> = a.elites.iter().map(|e| e.score).collect();
    kept.sort_by(f64::total_cmp);
    assert_eq!(kept, [0.5, 0.65, 0.7], "the duplicate goes and nobody else");

    search::dress(&mut a);
    let tiles = a.tiles();
    assert_eq!(tiles.iter().flatten().count(), 3);
    assert_eq!(tiles[0].as_ref().unwrap().score, 0.7);
    for stand_in in [1, 2] {
        let e = tiles[stand_in].as_ref().unwrap();
        assert_eq!(e.cell, 0);
        assert_eq!(e.recipe.look.palette, search::seat(stand_in), "tile {}", stand_in + 1);
    }
    assert!(a.elites.iter().all(|e| e.recipe.look.palette == search::seat(0)), "the archive keeps its own");

    let names: Vec<&str> = julienne::colour::PALETTES.iter().map(|p| p.name).collect();
    let at = |cell: usize| names.iter().position(|n| *n == search::seat(cell)).unwrap();
    for cell in 0..search::CELLS {
        assert_eq!(
            at(cell) / 4,
            cell % 8 / 4,
            "cell {cell}: quiet palettes for bins 1 and 2, hot for 3 and 4"
        );
        if cell % 4 != 3 {
            assert_ne!(at(cell), at(cell + 1), "cell {cell} and its neighbour");
        }
        if cell + 8 < search::CELLS {
            assert_ne!(at(cell), at(cell + 8), "cell {cell} and the one below");
        }
    }
}

/// A file with a frame in a cell that does not exist is not an archive.
#[test]
fn load_refuses_a_cell_off_the_sheet() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("search-cell");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("archive.json");
    let mut a = Archive::default();
    a.insert(elite(0, 0.5, 0));
    for (cell, fine) in [(63, true), (64, false), (65, false)] {
        a.elites[0].cell = cell;
        a.save(&path).unwrap();
        assert_eq!(Archive::load(&path).is_ok(), fine, "cell {cell}");
    }
    a.elites[0].cell = 0;
    a.elites[0].hash.pop();
    a.save(&path).unwrap();
    assert!(Archive::load(&path).is_err(), "a hash one byte short");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Where a cell is empty the sheet shows the understudy of the family that looks least like what
/// is already on it, not the best-scoring one.
#[test]
fn a_stand_in_is_the_understudy_least_like_the_sheet() {
    let flat =
        |score: f64, seed: u64, level: u8| Elite { hash: vec![level; search::HASH], ..elite(0, score, seed) };
    let mut a = Archive::default();
    // three pictures of one cell: 0.45 from the best to the second, 0.90 from the best to the third
    for e in [flat(0.9, 0, 200), flat(0.5, 1, 110), flat(0.4, 2, 20)] {
        assert!(a.insert(e));
    }
    let scores: Vec<f64> = a.tiles().iter().flatten().map(|e| e.score).collect();
    assert_eq!(scores, [0.9, 0.4, 0.5]);
}
