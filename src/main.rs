use clap::{Parser, Subcommand};
use julienne::recipe::Recipe;
use std::path::PathBuf;

/// Print a line to stdout. A reader that has gone away (`julienne score ... | head -1`) is not
/// worth a panic.
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write;
        if writeln!(std::io::stdout(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

#[derive(Parser)]
#[command(version, about = "Julia sets, cut fine")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Render one recipe (a JSON file, or JSON on the command line) to a PNG
    Render {
        recipe: String,
        #[arg(short, long, default_value = "julienne.png")]
        out: PathBuf,
        /// WIDTHxHEIGHT
        #[arg(long, default_value = "3456x2234")]
        size: String,
        /// samples per pixel along each axis
        #[arg(long, default_value_t = 2)]
        ss: usize,
        #[arg(long)]
        palette: Option<String>,
    },
    /// Score one recipe and say why
    Score { recipe: String },
    /// Search for good frames and file them in the archive
    Hunt {
        #[arg(long, default_value_t = 100_000)]
        candidates: u64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Directory for archive.json, hunt.jsonl and sheet.png
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Propose blind instead of hunting (the control for the search test)
        #[arg(long)]
        random: bool,
        /// Replace an archive that is already in the output directory
        #[arg(long)]
        force: bool,
    },
    /// Render every tile of the archive as a wallpaper, and write the gallery page
    Wallpapers {
        /// [default: archive.json in the output directory]
        #[arg(long)]
        archive: Option<PathBuf>,
        /// Directory for wallpapers/ and gallery.html
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// WIDTHxHEIGHT
        #[arg(long, default_value = "3456x2234")]
        size: String,
        #[arg(long, default_value_t = 2)]
        ss: usize,
    },
    /// Throw tiles out of the archive by their number on the sheet; understudies move up
    Cull {
        tiles: Vec<usize>,
        /// [default: archive.json in the output directory]
        #[arg(long)]
        archive: Option<PathBuf>,
        /// Directory of the hunt
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
    },
    /// Render tile N of the archive and put it on the desktop (macOS)
    SetWallpaper {
        tile: usize,
        /// [default: archive.json in the output directory]
        #[arg(long)]
        archive: Option<PathBuf>,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        #[arg(long, default_value = "3456x2234")]
        size: String,
        /// Only print the command that would change the desktop
        #[arg(long)]
        dry_run: bool,
    },
    /// What the note's score picks: write out/v0-strip.png and print the table
    Strip {
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
    },
    /// Measure speed on this machine: kernels, a 5K wallpaper, the hunt
    Bench {
        /// Runs of each measurement; the fastest counts
        #[arg(long, default_value_t = 5)]
        repeats: usize,
    },
    /// Replace this copy with the latest release, if the installer script put it here
    Update {
        /// Only say whether there is a later release
        #[arg(long)]
        check: bool,
    },
    /// The explorer: parameter plane on the left, its Julia set on the right
    Explore {
        /// Archive to browse with `b` [default: archive.json in the output directory, if it is there]
        #[arg(long)]
        archive: Option<PathBuf>,
        /// Where saved recipes and exported wallpapers go
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Real pixels through the kitty graphics protocol. This is the default in Ghostty and
        /// kitty; the flag forces it elsewhere
        #[arg(long, conflicts_with = "half_blocks")]
        kitty: bool,
        /// Half-block cells even where pixels are available
        #[arg(long)]
        half_blocks: bool,
        /// Size of exported wallpapers, WIDTHxHEIGHT
        #[arg(long, default_value = "3456x2234")]
        size: String,
        /// Never touch the desktop: `w` shows the command it would have run
        #[arg(long)]
        dry_run: bool,
        /// Do not open the explorer: write one frame of it to this SVG file and leave
        #[arg(long)]
        svg: Option<PathBuf>,
        /// Screen size for --svg, COLUMNSxROWS
        #[arg(long, default_value = "120x40")]
        cells: String,
        /// Keys to press before the --svg frame is taken, e.g. "b" for the archive browser
        #[arg(long, default_value = "")]
        keys: String,
    },
}

fn size(s: &str) -> Result<(usize, usize), String> {
    let bad = || format!("size must look like 3456x2234, got {s:?}");
    let (w, h) = s.split_once('x').ok_or_else(bad)?;
    let (w, h): (usize, usize) = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(format!("size must be between 1x1 and 16384x16384, got {s:?}"));
    }
    Ok((w, h))
}

fn samples(ss: usize) -> Result<usize, String> {
    if (1..=8).contains(&ss) { Ok(ss) } else { Err(format!("ss must be 1..=8, got {ss}")) }
}

/// A recipe from a file, or, if there is no such file, from the argument itself.
fn load(recipe: &str) -> Result<Recipe, String> {
    let text = match std::fs::read_to_string(recipe) {
        Ok(text) => text,
        Err(_) if recipe.trim_start().starts_with('{') => recipe.to_string(),
        Err(e) => return Err(format!("{recipe}: {e}")),
    };
    Recipe::from_json(&text)
}

/// `--archive`, or the archive of the output directory.
fn archive_in(archive: Option<PathBuf>, out: &std::path::Path) -> PathBuf {
    archive.unwrap_or_else(|| out.join("archive.json"))
}

/// Refuse a picture file of a kind that cannot be written, or in a folder that is not there,
/// before spending seconds on rendering it. (Whether the folder may be written to is not asked.)
fn writable_picture(path: &std::path::Path) -> Result<(), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["png", "jpg", "jpeg"].contains(&ext.as_str()) {
        return Err(format!("{}: the picture must be a .png or a .jpg", path.display()));
    }
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() && !dir.is_dir() => {
            Err(format!("{}: no such directory", dir.display()))
        }
        _ => Ok(()),
    }
}

fn run() -> Result<(), String> {
    // The desktop is locked until this line, the only one that unlocks it: a library, a test or a
    // benchmark cannot set a wallpaper through `set_wallpaper`, the program a person runs can.
    // The tests run the program with JULIENNE_LOCK_DESKTOP, whatever it is set to, and anyone
    // else may. (No test runs it without: that this line unlocks is not held by a test.)
    if std::env::var_os("JULIENNE_LOCK_DESKTOP").is_none() {
        julienne::export::DESKTOP_LOCKED.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    match Cli::parse().cmd {
        Cmd::Render { recipe, out, size: s, ss, palette } => {
            let mut r = load(&recipe)?;
            if let Some(p) = palette {
                r.look.palette = p;
                r.validate()?;
            }
            let ((w, h), ss) = (size(&s)?, samples(ss)?);
            writable_picture(&out)?;
            let dt = julienne::export::wallpaper(&r, w, h, ss, &out)?;
            eprintln!("{} {w}x{h} ss{ss} rendered in {dt:.2} s", out.display());
        }
        Cmd::Hunt { candidates, seed, out, random, force } => {
            use julienne::search::{self, Config, Strategy};
            let old = out.join("archive.json");
            if old.exists() && !force {
                // it may have been culled by hand, which no seed brings back
                return Err(format!(
                    "{} is already there; --force replaces it, -o DIR hunts into another directory",
                    old.display()
                ));
            }
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            let mut log = std::io::BufWriter::new(
                std::fs::File::create(out.join("hunt.jsonl"))
                    .map_err(|e| format!("{}: {e}", out.display()))?,
            );
            let mut cfg = Config::new(seed, candidates);
            if random {
                cfg.strategy = Strategy::Random;
            }
            let t = std::time::Instant::now();
            let mut archive = search::hunt(&cfg, search::judge, Some(&mut log), |done, a| {
                if done % 8192 == 0 || done == candidates {
                    eprintln!(
                        "{done:>7} candidates  {:>5.1} s  {:>2}/64 cells  {:>3} frames  quality {:.2}",
                        t.elapsed().as_secs_f64(),
                        a.filled(),
                        a.elites.len(),
                        a.quality()
                    );
                }
            });
            let dt = t.elapsed().as_secs_f64();
            search::dress(&mut archive);
            archive.save(&out.join("archive.json"))?;
            let (rgb, w, h) = julienne::export::contact_sheet(&archive.tiles(), 432, 279);
            julienne::export::save_png(&out.join("sheet.png"), &rgb, w, h)?;
            say!(
                "{candidates} candidates in {dt:.1} s ({:.0} per second); {} of 64 cells filled; {}",
                candidates as f64 / dt,
                archive.filled(),
                out.join("sheet.png").display()
            );
        }
        Cmd::Wallpapers { archive, out, size: s, ss } => {
            let a = julienne::search::Archive::load(&archive_in(archive, &out))?;
            let (dims, ss) = (size(&s)?, samples(ss)?);
            let page = julienne::export::wallpapers(&a.tiles(), &out, dims, ss, |n, path, dt| {
                eprintln!("{n:>2}/64  {}  {dt:.2} s", path.display());
            })?;
            say!("{}", page.display());
        }
        Cmd::Cull { tiles, archive, out } => {
            let archive = archive_in(archive, &out);
            let mut a = julienne::search::Archive::load(&archive)?;
            if let Some(bad) = tiles.iter().find(|n| !(1..=64).contains(*n)) {
                return Err(format!("tiles are numbered 1 to 64, got {bad}"));
            }
            let gone = a.cull(&tiles);
            // the sheet first and the archive last: if either cannot be written the command
            // fails with the archive as it was, and a sheet can always be drawn again
            let sheet = archive.with_file_name("sheet.png");
            let (rgb, w, h) = julienne::export::contact_sheet(&a.tiles(), 432, 279);
            julienne::export::save_png(&sheet, &rgb, w, h)?;
            a.save(&archive)?;
            let frames = if gone == 1 { "frame" } else { "frames" };
            say!("{gone} {frames} culled; {} of 64 cells filled; {}", a.filled(), sheet.display());
        }
        Cmd::SetWallpaper { tile, archive, out, size: s, dry_run } => {
            let archive = archive_in(archive, &out);
            let a = julienne::search::Archive::load(&archive)?;
            let tiles = a.tiles();
            let e = tile
                .checked_sub(1)
                .and_then(|k| tiles.get(k)?.as_ref())
                .ok_or(format!("no tile {tile} in {}", archive.display()))?;
            let png =
                out.join("wallpapers").join(format!("{}.png", julienne::export::tile_stem(tile - 1, e)));
            let (w, h) = size(&s)?;
            // a path the desktop command would refuse is refused before any rendering
            julienne::export::wallpaper_command(&png)?;
            if !dry_run {
                // always rendered afresh: after a cull or another hunt the file with this number
                // may be a different picture, or a different size
                std::fs::create_dir_all(png.parent().unwrap()).map_err(|e| e.to_string())?;
                julienne::export::wallpaper(&e.recipe, w, h, 2, &png)?;
            }
            say!("{}", julienne::export::set_wallpaper(&png, dry_run)?);
        }
        Cmd::Strip { out } => {
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            let (rgb, w, h, rows) = julienne::export::v0_strip(432, 279);
            julienne::export::save_png(&out.join("v0-strip.png"), &rgb, w, h)?;
            say!("rank of 1681   c                    fill    symmetry  v0");
            for (rank, c, v) in rows {
                say!(
                    "{rank:>12}   {:+.4}{:+.4}i   {:.4}  {:.4}    {:.4}",
                    c[0],
                    c[1],
                    v.fill,
                    v.sym,
                    v.score
                );
            }
            say!("{}", out.join("v0-strip.png").display());
        }
        Cmd::Update { check } => say!("{}", julienne::update::update(check)?),
        Cmd::Bench { repeats } => {
            use julienne::bench::{fastest, kernel, rabbit, single_thread};
            let repeats = repeats.max(1);
            let threads = rayon::current_num_threads();
            say!("pixel-iterations per second, z^2 + c at c = -0.123 + 0.745i, 1600 x 1034, 1000 iterations");
            say!("                        one thread      {threads} threads");
            for (name, scalar, de) in [
                ("one orbit at a time   ", true, false),
                ("eight in lockstep     ", false, false),
                ("one at a time, with DE", true, true),
                ("lockstep, with DE     ", false, true),
            ] {
                let one = single_thread(|| kernel(scalar, de, repeats));
                let all = kernel(scalar, de, repeats);
                say!("{name}  {:>8.0} M      {:>8.0} M", one / 1e6, all / 1e6);
            }
            let r = rabbit();
            let (dt, _) = fastest(repeats, || julienne::colour::image(&r, 5120, 2880, 2));
            say!("5120 x 2880, 2 x 2 samples per pixel, with DE: {dt:.2} s");
            let (dt, a) = fastest(repeats.min(3), || {
                julienne::search::hunt(
                    &julienne::search::Config::new(1, 4096),
                    julienne::search::judge,
                    None,
                    |_, _| {},
                )
            });
            say!("hunt: {:.0} candidates per second ({} cells after 4096)", 4096.0 / dt, a.filled());
            // the explorer with the cursor moving: both panels re-iterated, painted and drawn every frame
            let fps = |cols, rows, px| {
                (0..repeats).map(|_| julienne::tui::bench(cols, rows, 60, px)).fold(0.0, f64::max)
            };
            say!("explorer, cursor moving, frames per second (both panels redone every frame)");
            say!("  half-blocks  80 x 24   {:>6.0}", fps(80, 24, None));
            say!("  half-blocks 200 x 60   {:>6.0}", fps(200, 60, None));
            say!(
                "  kitty pixels, 200 x 60 cells in a 3456 x 2234 window   {:>6.0}",
                fps(200, 60, Some((3456, 2234)))
            );
        }
        Cmd::Explore { archive, out, kitty, half_blocks, size: s, dry_run, svg, cells, keys } => {
            // an archive that was asked for must exist; the default one is welcome if it does
            let archive = match archive {
                Some(path) if !path.exists() => return Err(format!("{}: no such archive", path.display())),
                Some(path) => Some(path),
                None => Some(out.join("archive.json")).filter(|p| p.exists()),
            };
            let kitty = kitty || (!half_blocks && julienne::tui::terminal_speaks_kitty());
            let opts = julienne::tui::Options { archive, out, kitty, size: size(&s)?, dry_run };
            match svg {
                None => julienne::tui::run(opts)?,
                Some(path) => {
                    let bad = || format!("cells must look like 120x40, at most 500x200, got {cells:?}");
                    let (cols, rows) = size(&cells).map_err(|_| bad())?;
                    if cols > 500 || rows > 200 {
                        return Err(bad());
                    }
                    // a picture of the explorer must never be able to touch the desktop
                    let opts = julienne::tui::Options { dry_run: true, ..opts };
                    let frame = julienne::tui::screenshot(opts, cols as u16, rows as u16, &keys);
                    std::fs::write(&path, frame).map_err(|e| format!("{}: {e}", path.display()))?;
                    say!("{}", path.display());
                }
            }
        }
        Cmd::Score { recipe } => {
            let r = load(&recipe)?;
            let (f, t) = julienne::score::score(&r);
            let v0 = julienne::score::v0(&f);
            say!("{}", serde_json::to_string(&t).unwrap());
            let gates: Vec<String> =
                julienne::score::gates(&t).iter().map(|(name, open)| format!("{name} {open:.2}")).collect();
            say!("gates: {}", gates.join(", "));
            say!("v0: fill {:.4} + symmetry {:.4} = {:.4}", v0.fill, v0.sym, v0.score);
        }
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("julienne: {e}");
        std::process::exit(1);
    }
}
