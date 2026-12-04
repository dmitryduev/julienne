//! The binary from the outside: its own errors are one line and exit status 1, never a panic.
//! (A malformed command line is clap's to report, with its usage text and exit status 2.)

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The folder that holds the stand-in for `osascript`, and the file it leaves a mark in.
fn stand_in() -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/stand-in");
    let mode = std::fs::metadata(dir.join("osascript")).unwrap().permissions().mode();
    assert!(mode & 0o111 != 0, "tools/stand-in/osascript is not executable, so it stands in for nothing");
    (dir, Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-osascript-was-started"))
}

/// The binary, with the desktop locked: whatever these tests ask of it, and whatever bug loses a
/// `--dry-run` on the way, it can only say what it would do to a desktop. And the only
/// `osascript` it can find is the stand-in, should a bug get it as far as starting one. Every run
/// of the binary in this file starts here, and `a_locked_desktop_is_not_set` fails if the lock is
/// not passed on.
fn locked(args: &[&str]) -> Command {
    let (dir, mark) = stand_in();
    let mut julienne = Command::new(env!("CARGO_BIN_EXE_julienne"));
    julienne
        .args(args)
        .env("JULIENNE_LOCK_DESKTOP", "1")
        .env("PATH", dir)
        .env("JULIENNE_STAND_IN_MARK", mark);
    julienne
}

/// Nothing these tests ran started `osascript`, the stand-in included.
fn nothing_was_started() {
    let mark = stand_in().1;
    assert!(!mark.exists(), "osascript was started: {}", std::fs::read_to_string(&mark).unwrap_or_default());
}

fn julienne(args: &[&str]) -> Output {
    locked(args).output().unwrap()
}

/// A folder under the target directory that is not there yet. `cargo clean` finds whatever a
/// failed test leaves in it.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn fails_politely(args: &[&str], needle: &str) {
    let out = julienne(args);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
    assert!(err.starts_with("julienne: ") && err.lines().count() == 1, "{args:?}: {err}");
    assert!(err.contains(needle), "{args:?}: expected {needle:?} in {err}");
}

const DUST: &str =
    r#"{"family":{"kind":"poly","n":2},"c":[-0.8,0.156],"center":[0,0],"height":2.6,"max_iter":300}"#;

#[test]
fn bad_input_is_an_error_not_a_panic() {
    fails_politely(&["render", "{not json"], "key must be a string");
    fails_politely(&["render", "no-such-file.json"], "no-such-file.json");
    fails_politely(&["render", DUST, "--size", "0x10"], "size");
    fails_politely(&["render", DUST, "--size", "wide"], "size");
    fails_politely(&["render", DUST, "--size", "99999x99999"], "16384");
    fails_politely(&["render", DUST, "--ss", "0"], "ss");
    fails_politely(&["render", DUST, "--palette", "mauve"], "unknown palette");
    fails_politely(&["render", &DUST.replace("\"n\":2", "\"n\":1")], "n must be");
    fails_politely(&["render", &DUST.replace("2.6", "-1")], "height");
    fails_politely(&["render", &DUST.replace("300", "0")], "max_iter");
    fails_politely(&["wallpapers", "--archive", "no-such-archive.json"], "no-such-archive.json");
    fails_politely(
        &["set-wallpaper", "3", "--archive", "no-such-archive.json", "--dry-run"],
        "no-such-archive.json",
    );
    fails_politely(&["cull", "65", "--archive", "no-such-archive.json"], "no-such-archive.json");
    fails_politely(&["explore", "--archive", "no-such-archive.json", "--svg", "x.svg"], "no such archive");
    fails_politely(&["explore", "--svg", "x.svg", "--cells", "abc"], "cells must look like 120x40");
    fails_politely(&["explore", "--svg", "x.svg", "--cells", "900x40"], "at most 500x200");
}

#[test]
fn score_says_why() {
    let out = julienne(&["score", DUST]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let terms: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    // The dust lights 17.0% of the frame and has no symmetry beyond the half turn its family
    // gives it. Seen whole it leaves 71.2% of the frame calm, just over the 70% where that gate
    // starts to close: gate 0.880, v1 0.150.
    let num = |key: &str| terms[key].as_f64().unwrap();
    assert!((num("fill") - 0.1703).abs() < 1e-4 && num("sym") == 0.0 && num("cut") == 0.0, "{text}");
    assert!((num("gate") - 0.8803).abs() < 1e-4, "{text}");
    assert!((num("v1") - 0.1499).abs() < 1e-4, "{text}");
    assert_eq!(
        text.lines().nth(1).unwrap(),
        "gates: not round 1.00, fill 1.00, lake 1.00, dimension 1.00, calm 0.88, uncut 1.00",
        "{text}"
    );
    assert!(text.lines().nth(2).unwrap().starts_with("v0: fill 0.0222 + symmetry 0.9737 = 0.9959"), "{text}");
}

#[test]
fn render_writes_the_size_asked_for() {
    let dir = scratch("render");
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("dust.png");
    let out = julienne(&[
        "render",
        DUST,
        "-o",
        png.to_str().unwrap(),
        "--size",
        "200x120",
        "--palette",
        "squid-ink",
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let img = image::open(&png).unwrap();
    assert_eq!((img.width(), img.height()), (200, 120));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A hunt does not write over an archive that is already there (it may have been culled by hand),
/// and the other commands find the archive in the directory they are pointed at.
#[test]
fn hunt_does_not_overwrite_and_out_carries_the_archive() {
    let dir = scratch("no-overwrite");
    let d = dir.to_str().unwrap();
    let first = julienne(&["hunt", "--candidates", "600", "-o", d]);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let before = std::fs::read(dir.join("archive.json")).unwrap();
    fails_politely(&["hunt", "--candidates", "10", "-o", d], "already there");
    assert_eq!(
        std::fs::read(dir.join("archive.json")).unwrap(),
        before,
        "the refused hunt touched the archive"
    );
    // cull and set-wallpaper look in -o for the archive, not in ./out
    let cull = julienne(&["cull", "1", "-o", d]);
    assert!(cull.status.success(), "{}", String::from_utf8_lossy(&cull.stderr));
    assert!(String::from_utf8_lossy(&cull.stdout).starts_with("1 frame culled"));
    assert_ne!(std::fs::read(dir.join("archive.json")).unwrap(), before);
    let dry = julienne(&["set-wallpaper", "1", "-o", d, "--dry-run"]);
    assert!(dry.status.success() && String::from_utf8_lossy(&dry.stdout).starts_with("osascript -e "));
    assert!(!dir.join("wallpapers").exists(), "a dry run rendered something");
    nothing_was_started();
    let forced = julienne(&["hunt", "--candidates", "10", "-o", d, "--force"]);
    assert!(forced.status.success());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A picture that could not be written is refused before it is rendered, and a reader that has
/// gone away is not a panic.
#[test]
fn output_is_checked_first_and_a_closed_pipe_is_quiet() {
    fails_politely(&["render", DUST, "-o", "picture.webp"], "must be a .png or a .jpg");
    fails_politely(&["render", DUST, "-o", "no-such-dir/picture.png"], "no such directory");
    use std::process::Stdio;
    let mut child = locked(&["score", DUST]).stdout(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take()); // nobody is listening
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "a closed pipe should end the program quietly");
}

/// 42 frames of the README's hunt (the explorer's fixture).
const ARCHIVE: &str = "tests/snapshots/archive.json";

/// `set-wallpaper N --dry-run` says how and does nothing: one line, the osascript command for
/// tile N's file under --out, and no picture rendered, no directory made. (Only ever run here
/// with --dry-run: without it this would change the desktop of whoever runs the tests.)
#[test]
fn set_wallpaper_dry_run_prints_the_command_and_writes_nothing() {
    let dir = scratch("dry-run");
    let out =
        julienne(&["set-wallpaper", "1", "--archive", ARCHIVE, "--out", dir.to_str().unwrap(), "--dry-run"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // tile 1 of the fixture is a frame of z^2 + c, and its file is numbered as the sheet numbers it
    let png = std::path::absolute(dir.join("wallpapers").join("01-z2.png")).unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "osascript -e 'tell application \"System Events\" to tell every desktop to set picture to \"{}\"'\n",
            png.display()
        )
    );
    assert!(!dir.exists(), "a dry run wrote something under {}", dir.display());
    // a tile that is not there is an error, also in a dry run
    fails_politely(&["set-wallpaper", "0", "--archive", ARCHIVE, "--dry-run"], "no tile 0");
    fails_politely(&["set-wallpaper", "65", "--archive", ARCHIVE, "--dry-run"], "no tile 65");
    nothing_was_started();
}

/// Tiles are numbered 1 to 64: a number off the sheet is refused, and the archive is left as it was.
#[test]
fn cull_refuses_a_number_off_the_sheet() {
    let dir = scratch("cull");
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("archive.json");
    std::fs::copy(ARCHIVE, &archive).unwrap();
    let before = std::fs::read(&archive).unwrap();
    for bad in ["0", "65"] {
        fails_politely(
            &["cull", "3", bad, "--archive", archive.to_str().unwrap()],
            "tiles are numbered 1 to 64",
        );
    }
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    assert!(!dir.join("sheet.png").exists());
    // A cull that fails leaves the archive as it was. Here the sheet cannot be written (there is
    // a folder where it should go), and the sheet is written first.
    std::fs::create_dir(dir.join("sheet.png")).unwrap();
    fails_politely(&["cull", "1", "--archive", archive.to_str().unwrap()], "sheet.png");
    assert_eq!(std::fs::read(&archive).unwrap(), before, "a failed cull changed the archive");
    // and one that works says so, changes the archive and draws the sheet
    std::fs::remove_dir(dir.join("sheet.png")).unwrap();
    let culled = julienne(&["cull", "1", "--archive", archive.to_str().unwrap()]);
    assert!(String::from_utf8_lossy(&culled.stdout).starts_with("1 frame culled; "), "{culled:?}");
    assert_ne!(std::fs::read(&archive).unwrap(), before);
    assert!(dir.join("sheet.png").is_file());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `hunt` end to end, small: the archive it writes reads back with the seed and the budget in it
/// and every frame in the palette of its seat, the log ends on a summary that adds up, and the
/// sheet is 8 x 8 tiles of 432 x 279.
#[test]
fn hunt_writes_a_dressed_archive_a_log_and_a_sheet() {
    use julienne::search::{Archive, seat};
    let dir = scratch("hunt");
    let out = julienne(&["hunt", "--candidates", "600", "--seed", "3", "--out", dir.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let a = Archive::load(&dir.join("archive.json")).unwrap();
    assert_eq!((a.seed, a.candidates), (3, 600));
    assert!(a.elites.len() >= 20, "{} frames", a.elites.len());
    for e in &a.elites {
        assert_eq!(e.recipe.look.palette, seat(e.cell), "cell {}", e.cell);
    }
    let palettes: std::collections::BTreeSet<&str> =
        a.elites.iter().map(|e| e.recipe.look.palette.as_str()).collect();
    assert!(palettes.len() >= 6, "{palettes:?}");

    let log = std::fs::read_to_string(dir.join("hunt.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let (summary, filed) = (&lines.last().unwrap()["summary"], lines.len() as u64 - 1);
    assert_eq!((summary["seed"].as_u64(), summary["candidates"].as_u64()), (Some(3), Some(600)));
    assert_eq!(summary["cells_filled"].as_u64(), Some(a.filled() as u64));
    assert_eq!(summary["elites"].as_u64(), Some(a.elites.len() as u64));
    let gated = summary["gated_out"].as_u64().unwrap();
    // every candidate is gated out, filed, or refused by the archive; and frames filed may leave again
    assert!(gated >= 100 && gated + filed <= 600, "{gated} gated out, {filed} filed");
    assert!(filed >= a.elites.len() as u64);
    assert!(
        lines[..filed as usize]
            .iter()
            .all(|l| l["candidate"].as_u64().unwrap() < 600 && l["score"].as_f64().unwrap() > 0.0)
    );

    assert_eq!(image::image_dimensions(dir.join("sheet.png")).unwrap(), (8 * 432 + 9 * 6, 8 * 279 + 9 * 6));
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.contains(&format!("{} of 64 cells filled", a.filled())), "{said}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Sizes and sample counts have an upper limit on both sides.
#[test]
fn sizes_and_samples_have_limits() {
    let png = scratch("limits.png");
    let to = png.to_str().unwrap();
    fails_politely(&["render", DUST, "-o", to, "--size", "10x16385"], "16384");
    fails_politely(&["render", DUST, "-o", to, "--size", "16385x10"], "16384");
    fails_politely(&["render", DUST, "-o", to, "--size", "8x8", "--ss", "9"], "ss must be 1..=8");
    assert!(!png.exists());
}

/// `julienne strip` prints the table the README copies: the rank, c, the share of positive pixels,
/// the symmetry and their sum, in that order, for the six discs, a blank frame and the favourite.
#[test]
fn strip_prints_the_table_in_the_readme() {
    let dir = scratch("strip");
    let out = julienne(&["strip", "-o", dir.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8(out.stdout).unwrap();
    let table = [
        "rank of 1681   c                    fill    symmetry  v0",
        "           1   +0.0000+0.0000i   0.3019  1.0000    1.3019",
        "           2   -0.0625+0.0000i   0.3007  1.0000    1.3007",
        "           3   +0.0625+0.0000i   0.3005  1.0000    1.3005",
        "           4   -0.1250+0.0000i   0.2983  1.0000    1.2983",
        "           5   +0.1250+0.0000i   0.2977  1.0000    1.2977",
        "           6   -0.1875+0.0000i   0.2955  1.0000    1.2955",
        "         388   -2.0000-1.2500i   0.0000  1.0000    1.0000",
        "        1672   -0.8000+0.1560i   0.0222  0.9737    0.9959",
    ];
    assert_eq!(said.lines().take(9).collect::<Vec<_>>(), table);
    assert_eq!(said.lines().nth(9), Some(dir.join("v0-strip.png").to_str().unwrap()));
    assert_eq!(image::image_dimensions(dir.join("v0-strip.png")).unwrap(), (8 * 432 + 9 * 6, 279 + 2 * 6));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The desktop is locked for every run of the binary here, and this is what the lock does:
/// `set-wallpaper` without --dry-run renders the tile, comes to the desktop, and is refused,
/// whatever the variable is set to, `1` or nothing at all. This is the test that would set a
/// wallpaper if the lock broke, so it leans on the stand-in: the only `osascript` the binary can
/// find leaves a mark, and there is no mark.
#[test]
fn a_locked_desktop_is_not_set() {
    for value in ["1", ""] {
        let dir = scratch("locked");
        let mark = dir.join("osascript-was-started");
        let size = ["--size", "96x60", "--out", dir.to_str().unwrap()];
        let out = locked(&["set-wallpaper", "1", "--archive", ARCHIVE])
            .args(size)
            .env("JULIENNE_LOCK_DESKTOP", value)
            .env("JULIENNE_STAND_IN_MARK", &mark)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "locked with {value:?}: {err}");
        assert!(err.starts_with("julienne: the desktop is locked"), "locked with {value:?}: {err}");
        assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));
        let tile = dir.join("wallpapers").join("01-z2.png");
        assert!(tile.exists(), "the tile is rendered before the desktop is asked for");
        assert!(
            !mark.exists(),
            "osascript was started: {}",
            std::fs::read_to_string(&mark).unwrap_or_default()
        );
        // and the stand-in does leave its mark when it is started: without that, "no mark" says nothing
        let ran = Command::new(stand_in().0.join("osascript")).env("JULIENNE_STAND_IN_MARK", &mark).status();
        let left = std::fs::read_to_string(&mark).unwrap_or_default();
        assert!(ran.unwrap().success() && left.starts_with("osascript"), "the stand-in left no mark");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
