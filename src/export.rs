//! Files out: PNG wallpapers, the contact sheet, the gallery page, and the desktop itself.

use crate::colour;
use crate::recipe::Recipe;
use crate::search::Elite;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub fn save_png(path: &Path, rgb: &[u8], w: usize, h: usize) -> Result<(), String> {
    image::save_buffer(path, rgb, w as u32, h as u32, image::ColorType::Rgb8)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Render a recipe and write it. Returns the seconds the rendering took (not the PNG encoding).
pub fn wallpaper(r: &Recipe, w: usize, h: usize, ss: usize, path: &Path) -> Result<f64, String> {
    let t = std::time::Instant::now();
    let rgb = colour::image(r, w, h, ss);
    let dt = t.elapsed().as_secs_f64();
    save_png(path, &rgb, w, h)?;
    Ok(dt)
}

/// The command that would put `path` on every desktop. macOS only; the first run makes macOS ask
/// whether this program may control System Events, and only the owner of the machine can say yes.
pub fn wallpaper_command(path: &Path) -> Result<Vec<String>, String> {
    let abs: PathBuf = std::path::absolute(path).map_err(|e| e.to_string())?;
    let p = abs.to_str().ok_or("the path is not UTF-8")?;
    if p.contains(['"', '\\']) {
        return Err(format!("refusing a path with quotes or backslashes in it: {p}"));
    }
    Ok(vec![
        "osascript".into(),
        "-e".into(),
        format!("tell application \"System Events\" to tell every desktop to set picture to \"{p}\""),
    ])
}

/// While this is on, [`set_wallpaper`] refuses everything but a dry run. It is on from the start.
/// One place switches it off: the `main` of the `julienne` program, and not even that when its
/// environment has `JULIENNE_LOCK_DESKTOP`, which is how the tests run it. So the tests have no
/// line to forget: a bug that loses the dry-run flag on its way here fails a test, and does not
/// set the wallpaper of whoever ran the tests.
///
/// The lock is a check in `set_wallpaper` and covers nothing else: code that started `osascript`
/// by another route would not meet it. Three lines of this crate start a process: the one in
/// `set_wallpaper`, and two in `update`, which start `curl` and `sh` by name and no other program.
/// What `sh` is handed there is the installer script of a release, which is a program of its own
/// and which the lock does not cover. A test below reads the source to keep the three lines three,
/// and the tests that come near a desktop run with a stand-in `osascript` first on their `PATH`
/// (tools/stand-in).
pub static DESKTOP_LOCKED: AtomicBool = AtomicBool::new(true);

/// Set the desktop picture, or with `dry_run` only say how. Returns the command line either way,
/// quoted so that it can be pasted into a shell.
pub fn set_wallpaper(path: &Path, dry_run: bool) -> Result<String, String> {
    let cmd = wallpaper_command(path)?;
    let shown = format!("{} {} '{}'", cmd[0], cmd[1], cmd[2].replace('\'', r"'\''"));
    if dry_run {
        return Ok(shown);
    }
    if DESKTOP_LOCKED.load(Ordering::Relaxed) {
        return Err("the desktop is locked: this process may only say what it would do (--dry-run)".into());
    }
    if !cfg!(target_os = "macos") {
        return Err("setting the wallpaper is only implemented for macOS".into());
    }
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let out = std::process::Command::new(&cmd[0]).args(&cmd[1..]).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("osascript: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(shown)
}

/// Gap between tiles of the contact sheet, in pixels.
const GAP: usize = 6;

/// The archive on one page: 8 x 8 tiles, a family per row. Empty cells stay dark.
pub fn contact_sheet(tiles: &[Option<Elite>], tw: usize, th: usize) -> (Vec<u8>, usize, usize) {
    let (w, h) = (8 * tw + 9 * GAP, 8 * th + 9 * GAP);
    let mut sheet = vec![12u8; w * h * 3];
    for (k, tile) in tiles.iter().enumerate().take(64) {
        let Some(e) = tile else { continue };
        // small tiles alias first: three samples a side
        let rgb = colour::image(&e.recipe, tw, th, 3);
        let (x0, y0) = (GAP + (k % 8) * (tw + GAP), GAP + (k / 8) * (th + GAP));
        for j in 0..th {
            let at = ((y0 + j) * w + x0) * 3;
            sheet[at..at + tw * 3].copy_from_slice(&rgb[j * tw * 3..(j + 1) * tw * 3]);
        }
    }
    (sheet, w, h)
}

/// Standard base64 with padding: the gallery embeds its thumbnails and the kitty protocol wants it.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= chunk.len() { ABC[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn jpeg(rgb: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode(rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// File stem of tile `k` (0-based): its number on the sheet and its family.
pub fn tile_stem(k: usize, e: &Elite) -> String {
    format!("{:02}-{}", k + 1, e.recipe.family.slug())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One page, no other files needed to look at it: thumbnails are inside, each linking to the
/// full-size PNG in `wallpapers/` next to the page.
pub fn gallery(tiles: &[Option<Elite>]) -> Result<String, String> {
    let (tw, th) = (480, 310);
    let mut html = String::from(
        r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>julienne</title>
<style>
body{background:#0b0b0e;color:#c8c8d0;font:13px/1.45 ui-monospace,Menlo,Consolas,monospace;margin:24px}
h1{font-weight:normal;margin:0 0 4px}p{color:#8a8a96;margin:0 0 20px;max-width:80ch}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:14px}
figure{margin:0}img{width:100%;height:auto;display:block;border-radius:3px}a{color:inherit}
figcaption{padding:6px 2px 0;color:#9a9aa6}summary{cursor:pointer;color:#6d6d78}
pre{white-space:pre-wrap;word-break:break-all;color:#8a8a96;margin:4px 0 0}
</style>
<h1>julienne</h1>
<p>The archive of one hunt: the best frame of each cell (family, dimension of the set, symmetric or
free-form), and where a cell is empty a stand-in from the same family. The score never saw colour;
whether any of these is beautiful is for you to say. Click a picture for the full-size file.</p>
<div class="grid">
"#,
    );
    for (k, tile) in tiles.iter().enumerate() {
        let Some(e) = tile else { continue };
        let thumb = base64(&jpeg(&colour::image(&e.recipe, tw, th, 2), tw, th)?);
        let (stem, t) = (tile_stem(k, e), &e.terms);
        html += &format!(
            "<figure><a href=\"wallpapers/{stem}.png\"><img loading=\"lazy\" width=\"{tw}\" height=\"{th}\" \
             alt=\"tile {n}: {name}\" src=\"data:image/jpeg;base64,{thumb}\"></a>\n\
             <figcaption>{n:02} &middot; {name} &middot; c = {re:+.5}{im:+.5}i &middot; {palette}{stand_in}<br>\
             v1 {v1:.3} = gate {gate:.2} &times; (fill {fill:.3} + symmetry {sym:.3}) &middot; dimension {dim:.2}\
             <details><summary>recipe</summary><pre>{recipe}</pre></details></figcaption></figure>\n",
            n = k + 1,
            name = escape(&e.recipe.family.name()),
            re = e.recipe.c[0],
            im = e.recipe.c[1],
            palette = escape(&e.recipe.look.palette),
            stand_in = if e.cell == k { "" } else { " &middot; stand-in for an empty cell" },
            v1 = t.v1,
            gate = t.gate,
            fill = t.fill,
            sym = t.sym,
            dim = t.dim,
            recipe = escape(&e.recipe.to_json()),
        );
    }
    html += "</div>\n</html>\n";
    Ok(html)
}

/// Every tile at full size into `<out>/wallpapers` with its recipe beside it, and `<out>/gallery.html`.
/// `each` hears about every file: (tile number, path, seconds of rendering).
pub fn wallpapers(
    tiles: &[Option<Elite>],
    out: &Path,
    (w, h): (usize, usize),
    ss: usize,
    mut each: impl FnMut(usize, &Path, f64),
) -> Result<PathBuf, String> {
    let dir = out.join("wallpapers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (k, tile) in tiles.iter().enumerate() {
        let Some(e) = tile else { continue };
        let png = dir.join(format!("{}.png", tile_stem(k, e)));
        let dt = wallpaper(&e.recipe, w, h, ss, &png)?;
        let json = png.with_extension("json");
        std::fs::write(&json, e.recipe.to_json() + "\n").map_err(|e| format!("{}: {e}", json.display()))?;
        each(k + 1, &png, dt);
    }
    let page = out.join("gallery.html");
    std::fs::write(&page, gallery(tiles)?).map_err(|e| format!("{}: {e}", page.display()))?;
    Ok(page)
}

/// A caption row of the v0 strip: rank among the grid, c, the v0 terms.
pub type StripRow = (usize, [f64; 2], crate::score::V0);

/// The note's score at work: its favourite frames among whole views of z^2 + c, then a blank
/// frame, then a set its author is known to like. Returns the picture and the caption rows
/// (rank among the grid, c, the v0 terms).
pub fn v0_strip(tw: usize, th: usize) -> (Vec<u8>, usize, usize, Vec<StripRow>) {
    let grid = crate::score::v0_grid();
    let rank = |v: f64| 1 + grid.iter().filter(|p| p.1.score > v).count();
    let blank = *grid.iter().find(|p| p.1.fill == 0.0).expect("most of the grid is blank");
    let fav = crate::score::v0_of(crate::score::FAVOURITE);
    let mut rows: Vec<StripRow> = grid.iter().take(6).enumerate().map(|(k, p)| (k + 1, p.0, p.1)).collect();
    rows.push((rank(blank.1.score), blank.0, blank.1));
    rows.push((rank(fav.score), crate::score::FAVOURITE, fav));
    let (w, h) = (rows.len() * tw + (rows.len() + 1) * GAP, th + 2 * GAP);
    let mut strip = vec![12u8; w * h * 3];
    for (k, row) in rows.iter().enumerate() {
        let rgb = colour::image(&Recipe::quadratic(row.1[0], row.1[1]), tw, th, 2);
        let x0 = GAP + k * (tw + GAP);
        for j in 0..th {
            let at = ((GAP + j) * w + x0) * 3;
            strip[at..at + tw * 3].copy_from_slice(&rgb[j * tw * 3..(j + 1) * tw * 3]);
        }
    }
    (strip, w, h, rows)
}

#[cfg(test)]
mod tests {
    /// Three lines of this crate start a process. One is in `set_wallpaper`, behind the lock. The
    /// other two are in `update` (a file that is the same in every tool released this way), and
    /// each names its program in so many letters: `curl`, `sh`. Anything else that started a
    /// process would be a second way to the desktop that the lock does not cover. This is a unit
    /// test so that `cargo test` runs it before any test that presses `y`.
    #[test]
    fn three_lines_start_a_process() {
        fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    found.push(path);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        assert!(files.len() >= 10, "{} source files under {}", files.len(), src.display());
        // spelt in two halves, so that this test is not one of the lines it finds
        let starters = [["Comm", "and"].concat(), ["posix_", "spawn"].concat(), ["lib", "c::"].concat()];
        let mut lines = Vec::new();
        for file in &files {
            for line in std::fs::read_to_string(file).unwrap().lines() {
                if starters.iter().any(|s| line.contains(s.as_str())) {
                    lines.push(format!("{}: {}", file.strip_prefix(&src).unwrap().display(), line.trim()));
                }
            }
        }
        lines.sort();
        assert_eq!(lines.len(), 3, "lines that could start a process: {lines:#?}");
        assert!(lines[0].starts_with("export.rs: let out = std::process::"), "{lines:?}");
        // the named exception: `update`, whose two such lines name what they start, a literal each
        for program in ["curl", "sh"] {
            let named = ["std::process::", "Comm", "and::new(\"", program, "\")"].concat();
            let by_name = |line: &&String| line.starts_with("update.rs: ") && line.contains(&named);
            assert_eq!(lines[1..].iter().filter(by_name).count(), 1, "{program}: {lines:#?}");
        }
        // (and the program that sets the desktop is not so much as named in that file)
        let update = std::fs::read_to_string(src.join("update.rs")).unwrap();
        assert!(!update.contains(&["osa", "script"].concat()), "update.rs names the desktop's program");
    }
}
