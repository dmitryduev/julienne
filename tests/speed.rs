//! The speeds the README quotes, held to on the machine the README names. A CI runner is not an
//! M4 Max and a loaded laptop is not a quiet one, so these do not run with `cargo test`:
//!
//!     cargo test --release --test speed -- --ignored --nocapture
//!
//! What runs everywhere is the check of what is counted and what is timed. The comparison of the
//! two kernels is a speed test like the others: under a load of a hundred jobs it measured 1.2x
//! where a quiet machine measures 2.5x, so it waits behind --ignored with them.

use julienne::bench::{fastest, kernel, rabbit, single_thread};
use julienne::search::{Config, hunt, judge};

/// On any quiet machine: eight orbits in lockstep beat one at a time on one thread. Measured 2.5x
/// on an M4 Max; the floor here is 1.3x.
#[test]
#[ignore = "a timing comparison: it fails on a heavily loaded machine; see the top of the file"]
fn lockstep_is_faster_than_one_at_a_time() {
    if cfg!(debug_assertions) {
        // at opt-level 1 the compiler does not vectorise the lanes; there is nothing to measure
        println!("SKIP: a speed comparison means something only with --release");
        return;
    }
    let (plain, batched) = single_thread(|| (kernel(true, true, 5), kernel(false, true, 5)));
    eprintln!(
        "one at a time {:.0} M/s, lockstep {:.0} M/s, ratio {:.2}",
        plain / 1e6,
        batched / 1e6,
        batched / plain
    );
    assert!(batched > 1.3 * plain, "lockstep {batched:.3e} against {plain:.3e}");
}

/// The two things every number in the README's speed table is made of: what is counted and what
/// is timed. A frame that lies wholly inside the unit disc costs exactly `max_iter` a pixel; and
/// of three runs, the one that took least is the one reported, with its own result.
#[test]
fn the_count_and_the_stopwatch() {
    let mut r = julienne::recipe::Recipe::quadratic(0.0, 0.0);
    (r.view.height, r.max_iter) = (0.5, 37);
    let f = julienne::render::render(&r, 20, 10, false);
    assert_eq!(julienne::bench::iterations(&f), 20 * 10 * 37);
    // the second run does nothing and the others sleep: no load makes a sleep shorter
    let mut run = 0;
    let (dt, which) = fastest(3, || {
        run += 1;
        if run != 2 {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        run
    });
    assert!(which == 2 && dt < 0.3, "run {which} in {dt} s");
}

#[test]
#[ignore = "speed floors for an Apple M4 Max; see the top of the file"]
fn speed_on_an_m4_max() {
    let one = single_thread(|| kernel(false, true, 7));
    let all = kernel(false, true, 7);
    let (wall, _) = fastest(5, || julienne::colour::image(&rabbit(), 5120, 2880, 2));
    // the slowest frame of the README's archive: Newton's method (no batched kernel, a division
    // per step) relaxed to 0.39, where it crawls
    let slow = julienne::recipe::Recipe::from_json(
        r#"{"family":{"kind":"newton","n":5},"c":[0.38082326035081054,0.06843391258238678],
            "center":[1.995836750707777,-1.0424523870091364],"height":0.10508575037119816,
            "angle":84.49816449168995,"max_iter":600,"palette":"black-sesame","glow":0.35}"#,
    )
    .unwrap();
    let (wall_slow, _) = fastest(3, || julienne::colour::image(&slow, 5120, 2880, 2));
    let (dt, _) = fastest(3, || hunt(&Config::new(1, 4096), judge, None, |_, _| {}));
    let half = (0..5).map(|_| julienne::tui::bench(200, 60, 60, None)).fold(0.0, f64::max);
    let kitty = (0..5).map(|_| julienne::tui::bench(200, 60, 60, Some((3456, 2234)))).fold(0.0, f64::max);
    eprintln!(
        "lockstep with DE: {:.0} M/s on one thread, {:.0} M/s on all; 5K wallpaper {wall:.2} s; hunt {:.0} per second; \
         explorer {half:.0} fps in half-blocks, {kitty:.0} fps in kitty pixels",
        one / 1e6,
        all / 1e6,
        4096.0 / dt
    );
    // each floor is the README's number less a quarter
    assert!(one > 0.75 * ONE_THREAD, "one thread: {one:.3e}");
    assert!(all > 0.75 * ALL_THREADS, "all threads: {all:.3e}");
    assert!(wall < WALLPAPER / 0.75, "5K wallpaper: {wall} s");
    eprintln!("slowest frame at 5K: {wall_slow:.2} s");
    assert!(wall_slow < WALLPAPER_SLOW / 0.75, "slowest 5K wallpaper: {wall_slow} s");
    assert!(4096.0 / dt > 0.75 * HUNT, "hunt: {} per second", 4096.0 / dt);
    assert!(half > 0.75 * HALF_BLOCKS, "half-blocks: {half} fps");
    assert!(kitty > 0.75 * KITTY, "kitty: {kitty} fps");
}

// The README's numbers (pixel-iterations per second, seconds, candidates per second, frames per second).
const ONE_THREAD: f64 = 974e6;
const ALL_THREADS: f64 = 8690e6;
const WALLPAPER: f64 = 0.60;
const WALLPAPER_SLOW: f64 = 4.1;
const HUNT: f64 = 687.0;
const HALF_BLOCKS: f64 = 212.0;
const KITTY: f64 = 47.0;
