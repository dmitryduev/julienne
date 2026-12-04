//! The explorer: the parameter plane on the left, the Julia set of the parameter under the cursor
//! on the right, live.
//!
//! [`App`] is the whole state machine and never touches a terminal: keys, mouse and time go in, a
//! ratatui frame comes out (and, with `--kitty`, the graphics-protocol bytes that go with it).
//! [`run`] is the crossterm loop around it.

mod kitty;
mod svg;

pub use svg::svg;

use crate::colour::{self, PALETTES};
use crate::export;
use crate::recipe::{Family, Look, Recipe, View};
use crate::render::{self, C, Field, Grid};
use crate::search::{ASPECT, Archive, Elite, cell_name};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, window_size};
use ratatui::crossterm::{execute, queue};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Widget};
use ratatui::{DefaultTerminal, Frame, Terminal};
use rayon::prelude::*;
use std::f64::consts::TAU;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Options {
    /// Archive to browse (`hunt` writes one); none is fine.
    pub archive: Option<PathBuf>,
    /// Where saved recipes and exported wallpapers go.
    pub out: PathBuf,
    /// Draw pixels with the kitty graphics protocol instead of half-blocks.
    pub kitty: bool,
    /// Size of exported wallpapers.
    pub size: (usize, usize),
    /// Never touch the desktop: show the command that would have run.
    pub dry_run: bool,
}

/// Does the environment say that the terminal is one the explorer's pictures are written for,
/// Ghostty or kitty? They say so in `TERM_PROGRAM`, `TERM` or a variable of their own. Inside
/// tmux or screen the answer is no, whatever is outside: they do not pass the protocol through.
/// Other terminals that speak the kitty graphics protocol (WezTerm does) layer pictures and text
/// in their own ways, and are left to an explicit `--kitty`.
pub fn terminal_speaks_kitty() -> bool {
    speaks_kitty(|name| std::env::var(name).ok())
}

/// [`terminal_speaks_kitty`] for any environment. A variable that is set but empty counts as unset.
fn speaks_kitty(var: impl Fn(&str) -> Option<String>) -> bool {
    let var = |name: &str| var(name).filter(|v| !v.is_empty());
    let term = var("TERM").unwrap_or_default();
    if var("TMUX").is_some() || term.starts_with("screen") || term.starts_with("tmux") {
        return false;
    }
    var("TERM_PROGRAM").as_deref() == Some("ghostty")
        || term.contains("ghostty")
        || term.contains("kitty")
        || var("KITTY_WINDOW_ID").is_some()
        || var("GHOSTTY_RESOURCES_DIR").is_some()
}

const MAP: usize = 0;
const JULIA: usize = 1;
/// The archive browser's page of tiles, which with kitty is one picture.
const SHEET: usize = 2;
/// One kitty image id per picture, so that a new frame replaces the old one.
const IMAGE_ID: [u32; 3] = [1, 2, 3];
/// With kitty whatever changes is drawn at once, with at most this many pixels: about what a
/// frame can afford (a third of them each way, for a panel of 200 x 60 cells in a 3456 x 2234
/// window). A panel that has more gets them all from a worker ...
const QUICK_PIXELS: usize = 400_000;
/// ... once nothing has moved for this many seconds.
const REFINE_AFTER: f64 = 0.15;
/// The smallest frame the explorer zooms to, by its height in the plane. Doubles between 1 and 2
/// are 2.2e-16 apart, so the 2234 rows of a wallpaper stop being different numbers when the frame
/// is less than 5e-13 high, and the two samples a wallpaper takes per pixel below 1e-12 (nearer
/// the origin the doubles are finer and it is half or a quarter of that). The explorer stops well
/// short: at 1e-11 a row is twenty doubles from the next and the rows are even to 4 %, so what is
/// on screen is what a wallpaper of it will be. (tests/tui.rs measures these numbers.)
const DEEPEST: f64 = 1e-11;
const FLY_SECONDS: f64 = 0.8;
/// One lap of `a`.
const LAP_SECONDS: f64 = 24.0;

const TEXT: Color = Color::Rgb(222, 222, 222);
const FAINT: Color = Color::Rgb(130, 130, 130);
const NOTE: Color = Color::Rgb(246, 200, 110);
/// Behind the archive browser and the help box. With kitty a picture shows through every cell
/// that has no colour of its own, so the cells over a picture have none; and cells that have one
/// are never drawn over a picture, because kitty would still let it through wherever this colour
/// happened to be the terminal's own.
const GROUND_RGB: [u8; 3] = [14, 13, 18];
const GROUND: Color = Color::Rgb(GROUND_RGB[0], GROUND_RGB[1], GROUND_RGB[2]);
const NO_TILE: [u8; 3] = [30, 29, 36];

/// What `f` walks through, each with a parameter worth starting on.
const FAMILIES: [(Family, [f64; 2]); 12] = [
    (Family::Poly { n: 2 }, [-0.8, 0.156]),
    (Family::Poly { n: 3 }, [0.2003, 0.7476]),
    (Family::Poly { n: 4 }, [0.2003, 0.7476]),
    (Family::Poly { n: 5 }, [-0.5155, 0.6144]),
    (Family::Poly { n: 6 }, [0.1693, 0.6317]),
    (Family::Rational { n: 2, m: 2 }, [0.1222, 0.0445]),
    (Family::Rational { n: 3, m: 3 }, [0.0132, 0.0048]),
    (Family::Rational { n: 2, m: 1 }, [0.1748, 0.0636]),
    (Family::Newton { n: 3 }, [1.0, 0.0]),
    (Family::Newton { n: 4 }, [1.0, 0.0]),
    (Family::Newton { n: 5 }, [1.0, 0.0]),
    (Family::Phoenix { p: [-0.5, 0.0] }, [0.5667, 0.0]),
];

/// The whole Julia set of any of them, as `Recipe::quadratic` frames it.
fn julia_home() -> View {
    Recipe::quadratic(0.0, 0.0).view
}

/// The part of a family's parameter plane where there is something to point at.
fn map_home(f: Family) -> View {
    let (center, height) = match f {
        Family::Poly { n: 2 } => ([-0.6, 0.0], 2.8),
        Family::Poly { .. } => ([0.0, 0.0], 2.8),
        Family::Rational { .. } => ([0.0, 0.0], 1.2),
        Family::Newton { .. } => ([1.0, 0.0], 2.6),
        Family::Phoenix { .. } => ([-0.35, 0.0], 2.6),
    };
    View { center, height, ..julia_home() }
}

const LEGEND: [&str; 18] = [
    "? help",
    "q quit",
    "arrows/hjkl move c",
    "tab focus",
    "+/- zoom",
    "WASD pan",
    "b archive",
    "z full screen",
    "p palette",
    "f family",
    "a animate",
    "s save",
    "e export",
    "w wallpaper",
    "i iter",
    "[ ] rotate",
    "r reset",
    "space pause",
];
const BROWSER_LEGEND: [&str; 5] = ["arrows/hjkl select", "enter fly in", "esc back", "? help", "q quit"];

const HELP: &str = "\
arrows  h j k l   move c on the map (Shift: 8 steps)
Tab               which panel + - W A S D act on
+  -              zoom it
W A S D           pan it
[  ]              turn the Julia set
z                 the Julia set alone, full screen
r                 both views back home
p P   f F   i I   palette, family, iterations
a  space          send c round a loop, pause it
b                 the archive: arrows, Enter, Esc
s                 save the recipe as JSON
e                 export a wallpaper PNG
w                 export, then ask to set the desktop
mouse             map: point at c   wheel: zoom
                  Julia set: click to recentre
?  q              this page, quit";

/// As many of `items`, in order, as fit in `width` columns: the first ones matter most.
fn legend(items: &[&str], width: usize) -> String {
    let mut s = String::new();
    for item in items {
        let sep = if s.is_empty() { "" } else { "  " };
        if s.chars().count() + sep.len() + item.chars().count() > width {
            break;
        }
        s.push_str(sep);
        s.push_str(item);
    }
    s
}

/// The first `stem-NNN.ext` that is not in `dir` yet: nothing already saved is written over.
fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let p = dir.join(format!("{stem}-{n:03}.{ext}"));
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// The map and the Julia set side by side, under a title row and over the status and legend rows.
/// On a screen too small for two pictures and three lines of text there are no panels: nothing
/// is drawn, and nothing is there to click.
fn panes(a: Rect) -> [Rect; 2] {
    if a.width < 32 || a.height < 8 {
        return [Rect::ZERO; 2];
    }
    let (w, h) = ((a.width - 1) / 2, a.height - 3);
    [Rect::new(a.x, a.y + 1, w, h), Rect::new(a.x + w + 1, a.y + 1, a.width - w - 1, h)]
}

/// Half-blocks: the glyph is the upper pixel and its ground the lower, so a cell shows two.
/// A picture with an odd number of rows ends on half a row of [`GROUND`].
fn blit(buf: &mut Buffer, r: Rect, rgb: &[u8], w: usize) {
    let px = |i: u16, j: usize| {
        let k = (j * w + i as usize) * 3;
        match rgb.get(k..k + 3) {
            Some(p) => Color::Rgb(p[0], p[1], p[2]),
            None => GROUND,
        }
    };
    for y in 0..r.height {
        for x in 0..r.width {
            buf[(r.x + x, r.y + y)]
                .set_symbol("▀")
                .set_fg(px(x, 2 * y as usize))
                .set_bg(px(x, 2 * y as usize + 1));
        }
    }
}

fn draw_help(buf: &mut Buffer, a: Rect) {
    let w = HELP.lines().map(|l| l.chars().count()).max().unwrap_or(0) as u16 + 4;
    let h = HELP.lines().count() as u16 + 2;
    let (w, h) = (w.min(a.width), h.min(a.height));
    let r = Rect::new(a.x + (a.width - w) / 2, a.y + (a.height - h) / 2, w, h);
    Clear.render(r, buf);
    Paragraph::new(HELP)
        .style(Style::new().fg(TEXT).bg(GROUND))
        .block(Block::bordered().title(" keys ").padding(Padding::horizontal(1)))
        .render(r, buf);
}

/// A panel's field: the parameter plane, or the Julia set with its distance estimate.
fn iterate(r: &Recipe, w: usize, h: usize, map: bool) -> Field {
    if map { render::render_map(r.family, &r.view, r.max_iter, w, h) } else { render::render(r, w, h, true) }
}

thread_local! {
    /// True on the workers' threads. A panic there is caught where the work is done and told on
    /// the status row; it is no reason to give the terminal back, because the explorer lives on.
    static WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The workers' own threads. On the threads rayon shares, a frame drawn while a worker is busy
/// would wait its turn behind the worker's millions of pixels, and the workers are there so that
/// frames do not wait.
fn workers() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .start_handler(|_| WORKER.set(true))
            .build()
            .expect("threads for the workers")
    })
}

/// What a worker sends back: what it made, or, if it panicked, what it said, for the status row.
type Landing<T> = Receiver<Result<T, String>>;

/// Do `job` on the workers' threads. `what` names it if it dies: "the render died: ...".
fn work<T: Send + 'static>(what: &'static str, job: impl FnOnce() -> T + Send + 'static) -> Landing<T> {
    let (tx, rx) = channel();
    workers().spawn(move || {
        // left to itself a panic here would take the process with it (rayon's way with a spawned
        // job), and nobody would give the terminal back
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).map_err(|panic| {
            let said = panic.downcast_ref::<&str>().map(|s| s.to_string());
            let said = said.or_else(|| panic.downcast_ref::<String>().cloned());
            format!("the {what} died: {}", said.as_deref().unwrap_or("it did not say why"))
        });
        let _ = tx.send(made);
    });
    rx
}

/// Something being made by a worker, and what it is. Whoever asked may have moved on by the time
/// it is done, so a result goes only to someone who still wants `key`.
struct Job<K, T> {
    key: K,
    rx: Landing<T>,
    done: Option<T>,
    /// The worker died. The job stays where it is, so that the same thing is not tried again.
    failed: bool,
}

impl<K, T: Send + 'static> Job<K, T> {
    fn start(key: K, make: impl FnOnce() -> T + Send + 'static) -> Option<Job<K, T>> {
        Some(Job { key, rx: work("render", make), done: None, failed: false })
    }
}

/// Hear from the worker of the job in `slot`, if it has finished. If it died, what it said comes
/// back, once.
fn poll<K, T>(slot: &mut Option<Job<K, T>>) -> Option<String> {
    let job = slot.as_mut().filter(|j| j.done.is_none() && !j.failed)?;
    match job.rx.try_recv().ok()? {
        Ok(made) => job.done = Some(made),
        Err(why) => {
            job.failed = true;
            return Some(why);
        }
    }
    None
}

fn running<K, T>(slot: &Option<Job<K, T>>) -> bool {
    slot.as_ref().is_some_and(|j| j.done.is_none() && !j.failed)
}

/// Clear a finished job out of `slot`, and hand over what it made if that is what `key` asks for.
fn take<K: PartialEq, T>(slot: &mut Option<Job<K, T>>, key: &K) -> Option<T> {
    let job = slot.take_if(|j| j.done.is_some())?;
    if job.key == *key { job.done } else { None }
}

/// May a job for `key` start in `slot`? One at a time, and not one that has died before.
fn free<K: PartialEq, T>(slot: &Option<Job<K, T>>, key: &K) -> bool {
    slot.as_ref().is_none_or(|j| j.failed && j.key != *key)
}

/// What a worker makes of a panel: its pixels, and the protocol bytes that show them.
struct Made {
    rgb: Vec<u8>,
    bytes: Vec<u8>,
}

/// A panel in full: what it shows, at how many pixels, over which cells.
type PaneKey = (Recipe, usize, usize, Rect);

/// One panel's picture, kept until what it shows changes.
#[derive(Default)]
struct Pane {
    /// What `rgb` shows, and at how many pixels.
    shown: Option<(Recipe, usize, usize)>,
    field: Option<Field>,
    rgb: Vec<u8>,
    /// Kitty: the terminal has these pixels.
    sent: bool,
    /// Kitty: protocol bytes that show these pixels over a rectangle, when a worker made them.
    bytes: Option<(Rect, Vec<u8>)>,
    /// Kitty: all the pixels of the panel, on their way from a worker.
    job: Option<Job<PaneKey, Made>>,
}

impl Pane {
    /// Bring the picture up to date: iterate only if the mathematics or the size changed, repaint
    /// if only the look did, and do nothing if neither.
    ///
    /// With `fine` the field is iterated at twice the size each way and the picture halved: a
    /// half-block is a big pixel, and one sample per big pixel is grit.
    fn update(&mut self, r: &Recipe, w: usize, h: usize, map: bool, fine: bool) {
        if let Some((was, ww, wh)) = &self.shown {
            let same_field = (*ww, *wh) == (w, h)
                && was.family == r.family
                && was.c == r.c
                && was.view == r.view
                && was.max_iter == r.max_iter;
            if same_field && was.look == r.look {
                return;
            }
            if !same_field {
                self.field = None;
            }
        }
        let (fw, fh) = if fine { (2 * w, 2 * h) } else { (w, h) };
        let field = self.field.get_or_insert_with(|| iterate(r, fw, fh, map));
        let rgb = colour::paint_field(r, field);
        self.rgb = if fine { colour::halve(&rgb, w, h) } else { rgb };
        self.shown = Some((r.clone(), w, h));
        (self.sent, self.bytes) = (false, None);
    }
}

/// Where the archive browser puts its tiles, in cells: eight to a row, each `iw` wide and `th`
/// high and `tw` from the next, `rows` rows of them starting with row `top` of the archive.
#[derive(Clone, Copy, PartialEq)]
struct Tiles {
    x0: u16,
    y0: u16,
    tw: u16,
    iw: u16,
    th: u16,
    rows: usize,
    top: usize,
}

impl Tiles {
    /// The grid on a screen (one that has panels, see [`panes`]) with tile `selected` in view.
    fn new(a: Rect, selected: usize) -> Tiles {
        // a spare row on top, the selected tile's label and the legend below
        let avail = a.height - 3;
        let tw = (a.width - 1) / 8;
        let iw = tw - 1;
        // tiles were framed `ASPECT` wide for one high; the last half row of each is the gap
        // to the row below
        let ideal = (((iw as f64 / ASPECT + 1.0) / 2.0).round() as u16).max(2);
        // all eight rows on screen if that leaves a tile three rows, else scroll
        let th = ideal.min(avail / 8).max(ideal.min(3)).min(avail);
        let rows = (avail / th).min(8) as usize;
        let top = (selected / 8 + 1).saturating_sub(rows);
        Tiles { x0: a.x + (a.width - (8 * tw + 1)) / 2 + 1, y0: a.y + 1, tw, iw, th, rows, top }
    }

    fn visible(&self) -> Range<usize> {
        self.top * 8..(self.top + self.rows) * 8
    }

    fn rect(&self, k: usize) -> Rect {
        let (col, row) = ((k % 8) as u16, (k / 8 - self.top) as u16);
        Rect::new(self.x0 + col * self.tw, self.y0 + row * self.th, self.iw, self.th)
    }

    /// The cells the visible tiles span, the gaps between them included.
    fn span(&self) -> Rect {
        Rect::new(self.x0, self.y0, 7 * self.tw + self.iw, self.rows as u16 * self.th)
    }
}

/// A page of tiles and the pixels of a cell: what a sheet is a picture of.
type SheetKey = (Tiles, (usize, usize));

/// Kitty: a page of the archive browser as one picture, made by a worker.
#[derive(Default)]
struct Sheet {
    /// What `bytes` shows.
    key: Option<SheetKey>,
    bytes: Vec<u8>,
    /// The terminal has it.
    sent: bool,
    job: Option<Job<SheetKey, Vec<u8>>>,
}

/// A page of tiles as one picture, in protocol bytes: every tile with the pixels its cells have,
/// where the half-blocks would put it, on the ground the cells around it have.
fn sheet_bytes(recipes: &[Option<Recipe>], t: Tiles, (cw, ch): (usize, usize)) -> Vec<u8> {
    let span = t.span();
    let (w, h) = (span.width as usize * cw, span.height as usize * ch);
    // as with half-blocks, the last half row of a tile is the gap to the row below
    let (pw, ph) = (t.iw as usize * cw, ((2 * t.th as usize - 1) * ch / 2).max(1));
    let tiles: Vec<Vec<u8>> = recipes
        .par_iter()
        .map(|r| match r {
            Some(r) => colour::image(r, pw, ph, 2),
            None => NO_TILE.repeat(pw * ph),
        })
        .collect();
    let mut sheet = GROUND_RGB.repeat(w * h);
    for (k, tile) in tiles.iter().enumerate() {
        let (x, y) = (k % 8 * t.tw as usize * cw, k / 8 * t.th as usize * ch);
        for j in 0..ph {
            sheet[((y + j) * w + x) * 3..][..pw * 3].copy_from_slice(&tile[j * pw * 3..][..pw * 3]);
        }
    }
    let mut bytes = Vec::new();
    kitty::image(&mut bytes, IMAGE_ID[SHEET], &sheet, w, h, span);
    bytes
}

/// `a`: c goes round a circle.
struct Lap {
    centre: [f64; 2],
    radius: f64,
    turn: f64,
}

/// Enter in the browser: the camera goes from the whole set to the tile's frame.
struct Fly {
    from: View,
    to: View,
    t: f64,
}

impl Fly {
    fn view(&self) -> View {
        if self.t >= 1.0 {
            return self.to;
        }
        let s = self.t * self.t * (3.0 - 2.0 * self.t);
        let (a, b) = (self.from, self.to);
        let height = a.height * (b.height / a.height).powf(s);
        // the centre closes in at the rate the frame shrinks, which keeps the target in the frame
        // all the way down
        let k = if a.height == b.height { 1.0 - s } else { (height - b.height) / (a.height - b.height) };
        let turn = (b.angle - a.angle + 180.0).rem_euclid(360.0) - 180.0;
        let mut v = b;
        v.center = [0, 1].map(|i| b.center[i] + (a.center[i] - b.center[i]) * k);
        v.height = height;
        v.angle = a.angle + turn * s;
        v
    }
}

pub struct App {
    opts: Options,
    /// The Julia panel: family, c, camera, look. This is what `s` saves and `e` exports.
    recipe: Recipe,
    map_view: View,
    focus: usize,
    pane: [Pane; 2],
    /// The screen as last drawn; keys and the mouse are read against it.
    area: Rect,
    /// Pixels in a cell: 1 x 2 with half-blocks, the terminal's own with kitty.
    cell: (usize, usize),
    /// `z`: the Julia set alone, over everything but the two rows of text.
    full: bool,
    /// Kitty: the panel is moving and is drawn coarse.
    coarse: [bool; 2],
    /// Kitty: the cells over which the terminal shows each picture, if it shows it.
    on_screen: [Option<Rect>; 3],
    sheet: Sheet,
    /// Something moved since the last tick.
    moved: bool,
    /// Seconds of ticks since anything moved.
    idle: f64,
    lap: Option<Lap>,
    paused: bool,
    fly: Option<Fly>,
    tiles: Vec<Option<Elite>>,
    thumbs: Vec<Vec<u8>>,
    thumb_px: (usize, usize),
    selected: usize,
    browsing: bool,
    help: bool,
    status: String,
    /// A wallpaper being written, and whether to ask about the desktop when it lands.
    export: Option<(Landing<Result<PathBuf, String>>, bool)>,
    /// The wallpaper the question about the desktop is about, until it is answered.
    confirm: Option<PathBuf>,
    /// That question was on the screen in the frame last drawn. Only then is a key an answer.
    asked: bool,
    desktop: Option<String>,
    quit: bool,
}

impl App {
    pub fn new(opts: Options) -> App {
        let (tiles, status) = match opts.archive.as_deref().map(Archive::load) {
            Some(Ok(a)) => (a.tiles(), String::new()),
            Some(Err(e)) => (Vec::new(), e),
            None => (Vec::new(), String::new()),
        };
        let (family, c) = FAMILIES[0];
        App {
            recipe: Recipe { family, c, ..Recipe::quadratic(0.0, 0.0) },
            map_view: map_home(family),
            focus: MAP,
            pane: Default::default(),
            area: Rect::new(0, 0, 80, 24),
            // a guess until `set_cell_px` knows better
            cell: if opts.kitty { (10, 20) } else { (1, 2) },
            full: false,
            coarse: [false; 2],
            on_screen: [None; 3],
            sheet: Sheet::default(),
            moved: false,
            idle: 0.0,
            lap: None,
            paused: false,
            fly: None,
            tiles,
            thumbs: Vec::new(),
            thumb_px: (0, 0),
            selected: 0,
            browsing: false,
            help: false,
            status,
            export: None,
            confirm: None,
            asked: false,
            desktop: None,
            quit: false,
            opts,
        }
    }

    /// The recipe of the Julia panel.
    pub fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    /// The pixels of the Julia panel as last drawn: RGB8, width, height. With kitty they are
    /// `paint_field(recipe, render(recipe, width, height, true))`; with half-blocks, that picture
    /// at twice the size each way, halved.
    pub fn julia(&self) -> (&[u8], usize, usize) {
        let (w, h) = self.pane[JULIA].shown.as_ref().map_or((0, 0), |s| (s.1, s.2));
        (&self.pane[JULIA].rgb, w, h)
    }

    /// The command line `export::set_wallpaper` returned, once `w` was answered with `y`.
    pub fn desktop(&self) -> Option<&str> {
        self.desktop.as_deref()
    }

    /// What the status row says, however narrow the screen.
    pub fn status(&self) -> String {
        self.status_row().0
    }

    pub fn exporting(&self) -> bool {
        self.export.is_some()
    }

    pub fn done(&self) -> bool {
        self.quit
    }

    /// Kitty: true while a worker is making a picture. The screen changes when it is done.
    pub fn rendering(&self) -> bool {
        self.pane.iter().any(|p| running(&p.job)) || running(&self.sheet.job)
    }

    /// True while the picture changes by itself, so the loop should not sleep long.
    pub fn busy(&self) -> bool {
        self.fly.is_some()
            || (self.lap.is_some() && !self.paused)
            || self.export.is_some()
            || self.coarse != [false; 2]
            || self.rendering()
    }

    /// Kitty: how many pixels the terminal gives a cell. Also call it when the window changes:
    /// ratatui clears the screen then (ED 2), which takes the pictures with it, so they go again.
    pub fn set_cell_px(&mut self, w: u16, h: u16) {
        if self.opts.kitty {
            self.cell = (w.max(1) as usize, h.max(1) as usize);
            self.on_screen = [None; 3];
        }
    }

    /// Type `keys` at the app. Every character is a key; newline is Enter, tab is Tab, `\x1b` is
    /// Esc, and h j k l stand in for the arrows.
    pub fn feed(&mut self, keys: &str) {
        for ch in keys.chars() {
            let code = match ch {
                '\n' => KeyCode::Enter,
                '\t' => KeyCode::Tab,
                '\x1b' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            let shift = if ch.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
            self.on_key(KeyEvent::new(code, shift));
        }
    }

    // ---- geometry

    fn full_px(&self, r: Rect) -> (usize, usize) {
        (r.width as usize * self.cell.0, r.height as usize * self.cell.1)
    }

    /// The cells of the map and of the Julia set: side by side, or with `z` the Julia set alone
    /// over everything but the two rows of text.
    fn rects(&self) -> [Rect; 2] {
        let (a, two) = (self.area, panes(self.area));
        if self.full && !two[JULIA].is_empty() {
            [Rect::ZERO, Rect::new(a.x, a.y, a.width, a.height - 2)]
        } else {
            two
        }
    }

    fn view_mut(&mut self, k: usize) -> &mut View {
        if k == MAP { &mut self.map_view } else { &mut self.recipe.view }
    }

    /// The parameter plane as a recipe, for the painter: same palette, no glow (a critical orbit
    /// has no distance estimate).
    fn map_recipe(&self) -> Recipe {
        Recipe {
            c: [0.0, 0.0],
            view: self.map_view,
            look: Look { glow: 0.0, ..self.recipe.look.clone() },
            ..self.recipe.clone()
        }
    }

    /// Panel `k` moved: with kitty it is drawn coarse until things have been still for a moment.
    fn touch(&mut self, k: usize) {
        self.moved = true;
        self.coarse[k] = self.opts.kitty;
    }

    /// Slide the map just far enough that the cursor is on it.
    fn show_c(&mut self) {
        let r = panes(self.area)[MAP];
        if r.is_empty() {
            return;
        }
        let (w, h) = self.full_px(r);
        let g = Grid::new(&self.map_view, w, h);
        let (px, py) = g.pixel(C(self.recipe.c[0], self.recipe.c[1]));
        // the map is never turned, so its pixel axes are the plane's
        let (mx, my) = (self.cell.0 as f64 / 2.0, self.cell.1 as f64 / 2.0);
        let dx = px - px.clamp(mx, w as f64 - mx);
        let dy = py - py.clamp(my, h as f64 - my);
        if dx != 0.0 || dy != 0.0 {
            self.map_view.center[0] += dx * g.step;
            self.map_view.center[1] -= dy * g.step;
            self.touch(MAP);
        }
    }

    fn set_c(&mut self, c: [f64; 2]) {
        self.recipe.c = c;
        self.lap = None;
        self.touch(JULIA);
    }

    /// Move c by half-block pixels of the map, whatever the map is drawn with.
    fn move_c(&mut self, dx: f64, dy: f64) {
        let rows = panes(self.area)[MAP].height.max(1) as f64;
        let step = self.map_view.height / (2.0 * rows);
        let c = self.recipe.c;
        self.set_c([c[0] + dx * step, c[1] + dy * step]);
        self.show_c();
    }

    /// Scale panel `k`'s frame by `factor`, keeping the point `about` where it is on screen.
    fn zoom(&mut self, k: usize, factor: f64, about: [f64; 2]) {
        let v = self.view_mut(k);
        let height = (v.height * factor).clamp(DEEPEST, 50.0);
        let f = height / v.height;
        v.center = [0, 1].map(|i| about[i] + (v.center[i] - about[i]) * f);
        v.height = height;
        self.touch(k);
    }

    /// Pan panel `k` by tenths of its height, in screen directions.
    fn pan(&mut self, k: usize, sx: f64, sy: f64) {
        let r = self.rects()[k];
        if r.is_empty() {
            return;
        }
        let (w, h) = self.full_px(r);
        let (w, h) = (w as f64, h as f64);
        let v = self.view_mut(k);
        let p = Grid::new(v, w as usize, h as usize).at(w * 0.5 + sx * 0.1 * h, h * 0.5 + sy * 0.1 * h);
        v.center = [p.0, p.1];
        self.touch(k);
    }

    /// Both views back where they started, give or take what keeps the cursor on the map.
    fn home(&mut self) {
        self.map_view = map_home(self.recipe.family);
        self.recipe.view = julia_home();
        self.show_c();
        self.touch(MAP);
        self.touch(JULIA);
    }

    /// A flight into a tile ends where it was going, now. Anything typed or clicked does this
    /// first: what it does to the view is done to the tile's frame, and is not flown over.
    fn land(&mut self) {
        if let Some(fly) = self.fly.take() {
            self.recipe.view = fly.to;
            self.touch(JULIA);
        }
    }

    // ---- keys

    pub fn on_key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        if key.kind == KeyEventKind::Release {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit |= key.code == Char('c');
            return;
        }
        // A terminal sends Alt+x as ESC x, and that is also what Esc and then x look like when
        // they are read together, as they are when the explorer was busy writing a picture.
        // The explorer has no Alt keys, so it is the second.
        if key.modifiers.contains(KeyModifiers::ALT) && key.code != Esc {
            self.on_key(KeyEvent::new(Esc, KeyModifiers::NONE));
            return self.on_key(KeyEvent::new(key.code, key.modifiers - KeyModifiers::ALT));
        }
        // A question on the status row takes the next key, whatever it is, and only `y` is a yes.
        // But only a question that was on the screen: one that the browser or the help box hides
        // waits until it is seen, and until then a key means what it means there.
        if self.asked
            && let Some(path) = self.confirm.take()
        {
            self.asked = false;
            self.status = match key.code {
                Char('y') => match export::set_wallpaper(&path, self.opts.dry_run) {
                    Ok(cmd) => {
                        let said = if self.opts.dry_run {
                            format!("dry run, the desktop is as it was; the command is {cmd}")
                        } else {
                            format!("desktop set with {cmd}")
                        };
                        self.desktop = Some(cmd);
                        said
                    }
                    Err(e) => e,
                },
                _ => "desktop left alone".into(),
            };
            return;
        }
        self.status.clear();
        if self.help {
            self.help = false;
            return;
        }
        self.land();
        let big = match key.code {
            Char('H' | 'J' | 'K' | 'L') => 8.0,
            _ if key.modifiers.contains(KeyModifiers::SHIFT) => 8.0,
            _ => 1.0,
        };
        // with `z` there is one panel, and the keys are its
        let k = if self.full { JULIA } else { self.focus };
        match key.code {
            Char('q') => self.quit = true,
            Char('?') => self.help = true,
            _ if self.browsing => self.browser_key(key.code),
            Left | Char('h' | 'H') => self.move_c(-big, 0.0),
            Right | Char('l' | 'L') => self.move_c(big, 0.0),
            Up | Char('k' | 'K') => self.move_c(0.0, big),
            Down | Char('j' | 'J') => self.move_c(0.0, -big),
            Tab if !self.full => self.focus = 1 - k,
            Char('z') => self.full = !self.full,
            Esc => self.full = false,
            Char('+' | '=') | Char('-' | '_') => {
                let factor = if matches!(key.code, Char('+' | '=')) { 0.8 } else { 1.25 };
                // the map zooms on the cursor, the Julia set on its own middle
                let about = if k == MAP { self.recipe.c } else { self.recipe.view.center };
                self.zoom(k, factor, about);
            }
            Char('W') => self.pan(k, 0.0, -1.0),
            Char('S') => self.pan(k, 0.0, 1.0),
            Char('A') => self.pan(k, -1.0, 0.0),
            Char('D') => self.pan(k, 1.0, 0.0),
            Char('[') | Char(']') => {
                // the frame turns one way, so the picture turns the other: `[` is anticlockwise
                let step = if key.code == Char('[') { -15.0 } else { 15.0 };
                let v = &mut self.recipe.view;
                v.angle = (v.angle + step).rem_euclid(360.0);
                self.touch(JULIA);
            }
            Char('r') => self.home(),
            Char('p') | Char('P') => {
                let n = PALETTES.len();
                let at = PALETTES.iter().position(|p| p.name == self.recipe.look.palette).unwrap_or(0);
                let step = if key.code == Char('p') { 1 } else { n - 1 };
                self.recipe.look.palette = PALETTES[(at + step) % n].name.into();
            }
            Char('f') | Char('F') => {
                let n = FAMILIES.len();
                // a family that came from the archive may not be on the list: start over then
                let step = if key.code == Char('f') { 1 } else { n - 1 };
                let next =
                    FAMILIES.iter().position(|f| f.0 == self.recipe.family).map_or(0, |at| (at + step) % n);
                (self.recipe.family, self.recipe.c) = FAMILIES[next];
                self.lap = None;
                self.home();
            }
            Char('i') | Char('I') => {
                let it = self.recipe.max_iter;
                self.recipe.max_iter =
                    if key.code == Char('i') { (it * 2).min(100_000) } else { (it / 2).max(16) };
                self.touch(MAP);
                self.touch(JULIA);
            }
            Char('a') => self.start_lap(),
            Char(' ') if self.lap.is_some() => {
                self.paused = !self.paused;
                if self.paused {
                    self.status = "paused; space goes on".into();
                }
            }
            Char('b') if self.tiles.is_empty() => {
                self.status = "no archive to browse; `julienne hunt` writes one".into();
            }
            Char('b') => self.browsing = true,
            Char('s') => self.save(),
            Char('e') => self.export(false),
            Char('w') => self.export(true),
            _ => {}
        }
    }

    fn browser_key(&mut self, code: KeyCode) {
        use KeyCode::*;
        let (col, row) = (self.selected % 8, self.selected / 8);
        match code {
            Esc | Char('b') => self.browsing = false,
            Left | Char('h') => self.selected = row * 8 + col.saturating_sub(1),
            Right | Char('l') => self.selected = row * 8 + (col + 1).min(7),
            Up | Char('k') => self.selected = row.saturating_sub(1) * 8 + col,
            Down | Char('j') => self.selected = (row + 1).min(7) * 8 + col,
            Enter => {
                if let Some(e) = self.tiles[self.selected].clone() {
                    self.status = e.label();
                    self.fly = Some(Fly { from: julia_home(), to: e.recipe.view, t: 0.0 });
                    self.recipe = Recipe { view: julia_home(), ..e.recipe };
                    self.map_view = map_home(self.recipe.family);
                    self.lap = None;
                    self.browsing = false;
                    self.show_c();
                    self.touch(MAP);
                    self.touch(JULIA);
                }
            }
            _ => {}
        }
    }

    /// `a`: z^2 + c gets the classic, the circle |c| = 0.7885; the others a circle through c about
    /// the middle of their map. A second `a` stops it.
    fn start_lap(&mut self) {
        if self.lap.take().is_some() {
            return;
        }
        let c = self.recipe.c;
        let (centre, mut radius) = match self.recipe.family {
            Family::Poly { n: 2 } => ([0.0, 0.0], 0.7885),
            _ => {
                let m = self.map_view.center;
                (m, (c[0] - m[0]).hypot(c[1] - m[1]))
            }
        };
        if radius < 1e-9 {
            // c sits on the middle of the map (plain Newton does): any circle will do
            radius = 0.25 * self.map_view.height;
        }
        self.lap = Some(Lap { centre, radius, turn: (c[1] - centre[1]).atan2(c[0] - centre[0]) });
        self.paused = false;
        self.status = "c is going round; space pauses, a stops".into();
    }

    fn save(&mut self) {
        let dir = self.opts.out.join("recipes");
        let saved = std::fs::create_dir_all(&dir).and_then(|_| {
            let p = free_name(&dir, "recipe", "json");
            std::fs::write(&p, self.recipe.to_json()).map(|_| p)
        });
        self.status = match saved {
            // the name first: the row cuts a long path off at the right
            Ok(p) => format!("saved {}", name_first(&p)),
            Err(e) => format!("{}: {e}", dir.display()),
        };
    }

    /// Have a worker write the wallpaper; `tick` hears when it is done.
    fn export(&mut self, ask: bool) {
        if self.export.is_some() {
            self.status = "one export at a time".into();
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&self.opts.out) {
            self.status = format!("{}: {e}", self.opts.out.display());
            return;
        }
        let path = free_name(&self.opts.out, "wallpaper", "png");
        let (r, (w, h)) = (self.recipe.clone(), self.opts.size);
        let rx = work("export", move || export::wallpaper(&r, w, h, 2, &path).map(|_| path));
        self.export = Some((rx, ask));
    }

    // ---- mouse

    pub fn on_mouse(&mut self, m: MouseEvent) {
        use MouseEventKind::*;
        if self.browsing || self.help || self.confirm.is_some() {
            return;
        }
        // (a pointer that merely passes by does not cut a flight short)
        if m.kind != Moved {
            self.land();
        }
        let rects = self.rects();
        let at = Position::new(m.column, m.row);
        let Some(k) = (0..2).find(|&k| rects[k].contains(at)) else {
            return;
        };
        let (w, h) = self.full_px(rects[k]);
        let p = Grid::new(self.view_mut(k), w, h).at(
            ((m.column - rects[k].x) as f64 + 0.5) * self.cell.0 as f64,
            ((m.row - rects[k].y) as f64 + 0.5) * self.cell.1 as f64,
        );
        let p = [p.0, p.1];
        match m.kind {
            // a pointer that merely passes over the map does not stop a lap
            Moved if k == MAP && self.lap.is_none() => self.set_c(p),
            Down(MouseButton::Left) | Drag(MouseButton::Left) if k == MAP => self.set_c(p),
            Down(MouseButton::Left) => {
                self.recipe.view.center = p;
                self.touch(JULIA);
            }
            ScrollUp => self.zoom(k, 0.8, p),
            ScrollDown => self.zoom(k, 1.25, p),
            _ => {}
        }
    }

    // ---- time

    pub fn tick(&mut self, dt: f64) {
        // stillness is counted from the first tick after a movement: that tick's `dt` is mostly
        // the wait before the key, not time spent still after it
        self.idle = if self.moved { 0.0 } else { self.idle + dt };
        self.moved = false;
        if let Some(f) = &mut self.fly {
            f.t += dt / FLY_SECONDS;
            self.recipe.view = f.view();
            if f.t >= 1.0 {
                self.fly = None;
            }
            self.touch(JULIA);
        }
        if let Some(lap) = &mut self.lap
            && !self.paused
        {
            lap.turn += TAU * dt / LAP_SECONDS;
            self.recipe.c =
                [lap.centre[0] + lap.radius * lap.turn.cos(), lap.centre[1] + lap.radius * lap.turn.sin()];
            self.show_c();
            self.touch(JULIA);
        }
        if !self.moved && self.idle >= REFINE_AFTER {
            self.coarse = [false; 2];
        }
        // the rest is for an export on its way
        let Some((rx, ask)) = &self.export else {
            return;
        };
        let Ok(landed) = rx.try_recv() else {
            return;
        };
        // it went wrong if the worker died, or if the worker lived to say that it went wrong
        match (landed.and_then(|written| written), *ask) {
            (Ok(path), true) => self.confirm = Some(path),
            (Ok(path), false) => self.status = format!("wrote {}", name_first(&path)),
            (Err(e), _) => self.status = e,
        }
        self.export = None;
    }

    // ---- drawing

    pub fn draw(&mut self, f: &mut Frame) {
        self.area = f.area();
        self.asked = false;
        if panes(self.area)[MAP].is_empty() {
            return;
        }
        // whatever the workers have finished since the last frame is there to be taken; one
        // that died instead is news for the status row
        let died = self.pane.iter_mut().filter_map(|p| poll(&mut p.job)).chain(poll(&mut self.sheet.job));
        if let Some(why) = died.last() {
            self.status = why;
        }
        let buf = f.buffer_mut();
        if self.browsing {
            self.draw_browser(buf);
        } else {
            self.draw_explorer(buf);
        }
        if self.help {
            draw_help(buf, self.area);
        }
        // the status row, where the question about the desktop is put, is the panels' screen's
        // and may be under the help box
        self.asked = self.confirm.is_some() && !self.browsing && !self.help;
    }

    /// What the status row says: a question first, then news, then the standing facts.
    fn status_row(&self) -> (String, Color) {
        if let Some(p) = &self.confirm {
            // the question first: whatever the path, `y/n` is on the narrowest screen there is
            return (format!("set as desktop wallpaper? y/n  {}", p.display()), NOTE);
        }
        if self.export.is_some() {
            let (w, h) = self.opts.size;
            return (format!("exporting a {w}x{h} wallpaper ..."), NOTE);
        }
        if !self.status.is_empty() {
            return (self.status.clone(), NOTE);
        }
        let (r, home) = (&self.recipe, map_home(self.recipe.family));
        let julia = julia_home().height / r.view.height;
        // with `z` there is no map and no title: c, which the title had, takes the map's place
        let middle = if self.full {
            format!("c = {:+.6}{:+.6}i · {julia:.1}x", r.c[0], r.c[1])
        } else {
            format!("map {:.1}x · julia {julia:.1}x", home.height / self.map_view.height)
        };
        let facts =
            format!("{} · {} iterations · {middle} at {:.0}°", r.look.palette, r.max_iter, r.view.angle);
        (facts, TEXT)
    }

    /// Bring panel `k`'s picture up to date with `recipe`, for the cells of `r`.
    ///
    /// Half-blocks are few and are drawn here. With kitty, what is drawn here, at once and
    /// whatever changed, is a picture of at most [`QUICK_PIXELS`]; if the panel has more, all of
    /// them come from a worker once it is at rest, so a picture of millions of pixels never holds
    /// up a key.
    fn refresh(&mut self, k: usize, r: Rect, recipe: &Recipe) {
        let (w, h) = self.full_px(r);
        if !self.opts.kitty {
            return self.pane[k].update(recipe, w, h, k == MAP, true);
        }
        let (moving, map, id) = (self.coarse[k], k == MAP, IMAGE_ID[k]);
        let key = (recipe.clone(), w, h, r);
        let p = &mut self.pane[k];
        if let Some(made) = take(&mut p.job, &key)
            && !moving
        {
            p.rgb = made.rgb;
            p.field = None;
            p.shown = Some((recipe.clone(), w, h));
            (p.sent, p.bytes) = (false, Some((r, made.bytes)));
        }
        if p.shown.as_ref().is_some_and(|s| s.0 == *recipe && (s.1, s.2) == (w, h)) {
            return;
        }
        // one pixel in `div` each way, with the shape of the cells kept as nearly as whole pixels
        // allow: a terminal may fit a picture into its cells rather than stretch it over them
        // (see `kitty::image`)
        let div = ((w * h) as f64 / QUICK_PIXELS as f64).sqrt().ceil().max(1.0) as usize;
        let qw = (w / div).max(1);
        let qh = ((qw * h) as f64 / w as f64).round().max(1.0) as usize;
        p.update(recipe, qw, qh, map, false);
        if (qw, qh) != (w, h) && !moving && free(&p.job, &key) {
            let recipe = recipe.clone();
            p.job = Job::start(key, move || {
                let rgb = colour::paint_field(&recipe, &iterate(&recipe, w, h, map));
                let mut bytes = Vec::new();
                kitty::image(&mut bytes, id, &rgb, w, h, r);
                Made { rgb, bytes }
            });
        }
    }

    fn draw_explorer(&mut self, buf: &mut Buffer) {
        let a = self.area;
        let rects = self.rects();
        let c = self.recipe.c;
        let titles = [
            format!("{} · parameter plane", self.recipe.family.name()),
            format!("Julia set · c = {:+.6}{:+.6}i", c[0], c[1]),
        ];
        let recipes = [self.map_recipe(), self.recipe.clone()];
        for k in [MAP, JULIA] {
            let r = rects[k];
            // with `z` the map is away, and the Julia set has the title row too
            if r.is_empty() {
                continue;
            }
            if !self.full {
                let (mark, style) = if k == self.focus {
                    ("▸", Style::new().fg(TEXT).add_modifier(Modifier::BOLD))
                } else {
                    (" ", Style::new().fg(FAINT))
                };
                let title = format!("{mark} {}", titles[k]);
                buf.set_stringn(r.x, a.y, title, r.width as usize, style);
            }
            self.refresh(k, r, &recipes[k]);
            // with kitty the cells stay empty and the picture shows through them
            if !self.opts.kitty {
                blit(buf, r, &self.pane[k].rgb, r.width as usize);
            }
        }
        if !self.full {
            self.draw_crosshair(buf, rects[MAP]);
        }
        let width = a.width as usize - 2;
        let (status, colour) = self.status_row();
        let y = a.bottom() - 2;
        buf.set_stringn(a.x + 1, y, status, width, Style::new().fg(colour));
        let keys = legend(&LEGEND, width);
        buf.set_stringn(a.x + 1, y + 1, keys, width, Style::new().fg(FAINT));
    }

    /// The cursor: text cells over the map, in both drawing modes.
    fn draw_crosshair(&self, buf: &mut Buffer, r: Rect) {
        let (w, h) = self.full_px(r);
        let (px, py) = Grid::new(&self.map_view, w, h).pixel(C(self.recipe.c[0], self.recipe.c[1]));
        if !(0.0..w as f64).contains(&px) || !(0.0..h as f64).contains(&py) {
            return;
        }
        let (cx, cy) =
            (r.x as i32 + (px / self.cell.0 as f64) as i32, r.y as i32 + (py / self.cell.1 as f64) as i32);
        let Some((_, pw, ph)) = &self.pane[MAP].shown else {
            return;
        };
        let arms =
            [(0, 0, "┼"), (-2, 0, "─"), (-1, 0, "─"), (1, 0, "─"), (2, 0, "─"), (0, -1, "│"), (0, 1, "│")];
        for (dx, dy, glyph) in arms {
            let (x, y) = (cx + dx, cy + dy);
            if x < r.x as i32 || x >= r.right() as i32 || y < r.y as i32 || y >= r.bottom() as i32 {
                continue;
            }
            // the glyph replaces the upper pixel and stands on the lower one (kitty: on the
            // picture), so it is written in whatever shows on that: dark on the bright rim of
            // the set, light elsewhere
            let i = ((x - r.x as i32) as usize * 2 + 1) * pw / (r.width as usize * 2);
            let j = ((y - r.y as i32) as usize * 4 + 3) * ph / (r.height as usize * 4);
            let p = &self.pane[MAP].rgb[(j * pw + i) * 3..][..3];
            let luma = (p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10;
            let ink = if luma > 120 { Color::Rgb(0, 0, 0) } else { Color::Rgb(255, 255, 255) };
            buf[(x as u16, y as u16)].set_symbol(glyph).set_fg(ink);
        }
    }

    /// Kitty: is the picture of this page of tiles in hand? If not, a worker is put on it, and
    /// until it is done the page is drawn in cells.
    fn sheet_ready(&mut self, t: Tiles) -> bool {
        let key = (t, self.cell);
        if let Some(bytes) = take(&mut self.sheet.job, &key) {
            self.sheet = Sheet { key: Some(key), bytes, sent: false, job: None };
        }
        if self.sheet.key == Some(key) {
            return true;
        }
        if free(&self.sheet.job, &key) {
            let recipes: Vec<Option<Recipe>> =
                self.tiles[t.visible()].iter().map(|e| e.as_ref().map(|e| e.recipe.clone())).collect();
            let cell = self.cell;
            self.sheet.job = Job::start(key, move || sheet_bytes(&recipes, t, cell));
        }
        false
    }

    fn draw_browser(&mut self, buf: &mut Buffer) {
        let a = self.area;
        buf.set_style(a, Style::new().fg(TEXT).bg(GROUND));
        let t = Tiles::new(a, self.selected);
        let lit = Color::Rgb(255, 214, 102);
        let chosen = t.rect(self.selected);
        // (under the help box the page is cells: see `wanted`)
        if self.opts.kitty && !self.help && self.sheet_ready(t) {
            // the tiles are one picture under these cells, which therefore have no colour of
            // their own; the frame round the chosen tile is line glyphs on top of its edge
            buf.set_style(t.span(), Style::reset());
            for y in chosen.y..chosen.bottom() {
                for x in chosen.x..chosen.right() {
                    let (left, right) = (x == chosen.x, x == chosen.right() - 1);
                    let glyph = match (y == chosen.y, y == chosen.bottom() - 1) {
                        (true, _) if left => "┏",
                        (true, _) if right => "┓",
                        (_, true) if left => "┗",
                        (_, true) if right => "┛",
                        (true, _) | (_, true) => "━",
                        _ if left || right => "┃",
                        _ => continue,
                    };
                    buf[(x, y)].set_symbol(glyph).set_fg(lit);
                }
            }
        } else {
            let (iw, ih) = (t.iw as usize, t.th as usize * 2 - 1);
            if self.thumb_px != (iw, ih) {
                self.thumbs = self
                    .tiles
                    .par_iter()
                    .map(|t| match t {
                        Some(e) => colour::image(&e.recipe, iw, ih, 2),
                        None => NO_TILE.repeat(iw * ih),
                    })
                    .collect();
                self.thumb_px = (iw, ih);
            }
            for k in t.visible() {
                blit(buf, t.rect(k), &self.thumbs[k], iw);
            }
            // a frame out of what is between the tiles: the gap columns, the half row under the
            // chosen tile and the half row under the one above it
            let r = chosen;
            for y in r.y..r.bottom() {
                buf[(r.x - 1, y)].set_symbol("▐").set_fg(lit);
                buf[(r.right(), y)].set_symbol("▌").set_fg(lit);
            }
            for x in r.x..r.right() {
                buf[(x, r.bottom() - 1)].set_bg(lit);
                if r.y == t.y0 {
                    buf[(x, r.y - 1)].set_symbol("▄").set_fg(lit);
                } else {
                    buf[(x, r.y - 1)].set_bg(lit);
                }
            }
        }
        let width = a.width as usize - 2;
        let label = match &self.tiles[self.selected] {
            Some(e) => format!("{}  ·  {}", e.label(), cell_name(e.cell)),
            None => format!("nothing filed under {}", cell_name(self.selected)),
        };
        let y = a.bottom() - 2;
        buf.set_stringn(a.x + 1, y, label, width, Style::new().fg(NOTE));
        let keys = legend(&BROWSER_LEGEND, width);
        buf.set_stringn(a.x + 1, y + 1, keys, width, Style::new().fg(FAINT));
    }

    /// Kitty: the cells over which each picture belongs on this screen, if it belongs on it and
    /// there are pixels of it to show.
    fn wanted(&self) -> [Option<Rect>; 3] {
        let rects = self.rects();
        // the help box is cells with a ground of their own, and those do not go over a picture
        // (see `GROUND`): while it is up there are no pictures, and they come back when it goes
        if rects[JULIA].is_empty() || self.help {
            return [None; 3];
        }
        if self.browsing {
            let t = Tiles::new(self.area, self.selected);
            return [None, None, (self.sheet.key == Some((t, self.cell))).then(|| t.span())];
        }
        let pane = |k: usize| (!rects[k].is_empty() && self.pane[k].shown.is_some()).then_some(rects[k]);
        [pane(MAP), pane(JULIA), None]
    }

    /// Kitty: the bytes that bring the terminal's pictures up to date with the frame just drawn:
    /// new pixels for the pictures this screen shows, and the end of the ones it does not.
    /// Empty with half-blocks, and empty when nothing changed.
    ///
    /// The bytes are whole escape sequences and must be written as they are, with nothing in
    /// between: a picture is many sequences that only make sense together.
    pub fn kitty_frame(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.opts.kitty {
            return out;
        }
        let want = self.wanted();
        // first the pictures this screen has no place for, then the ones it has
        for k in [MAP, JULIA, SHEET] {
            if want[k].is_none() && self.on_screen[k].take().is_some() {
                kitty::delete(&mut out, IMAGE_ID[k]);
            }
        }
        for k in [MAP, JULIA, SHEET] {
            let Some(at) = want[k] else { continue };
            let sent = if k == SHEET { &mut self.sheet.sent } else { &mut self.pane[k].sent };
            if *sent && self.on_screen[k] == Some(at) {
                continue;
            }
            *sent = true;
            self.on_screen[k] = Some(at);
            if k == SHEET {
                out.extend(&self.sheet.bytes);
                continue;
            }
            let p = &mut self.pane[k];
            match (p.bytes.take(), &p.shown) {
                (Some((r, bytes)), _) if r == at => out.extend(bytes),
                (_, Some((_, w, h))) => kitty::image(&mut out, IMAGE_ID[k], &p.rgb, *w, *h, at),
                _ => {}
            }
        }
        out
    }
}

/// The screen as an SVG after `keys` (see [`App::feed`]) were typed a second apart, so a flight
/// into a tile has landed. Always half-blocks: there is no kitty in an SVG.
///
/// A picture of the explorer leaves nothing behind but the picture: the keys that write files
/// (`s`, `e` and `w`) write none here, and the status row says so instead.
pub fn screenshot(mut opts: Options, cols: u16, rows: u16, keys: &str) -> String {
    opts.kitty = false;
    let mut app = App::new(opts);
    let mut term = Terminal::new(TestBackend::new(cols, rows)).expect("the test backend is infallible");
    // drawn before the keys as well: how far a key moves depends on the size of the panels
    let _ = term.draw(|f| app.draw(f));
    let mut one = [0u8; 4];
    for ch in keys.chars() {
        if matches!(ch, 's' | 'e' | 'w') {
            app.status = format!("`{ch}` writes a file, and a picture of the explorer writes none");
            continue;
        }
        app.feed(ch.encode_utf8(&mut one));
        app.tick(1.0);
    }
    let _ = term.draw(|f| app.draw(f));
    svg(term.backend().buffer())
}

/// Frames per second of the explorer while c moves: `frames` steps round the circle
/// |c| = 0.7885 on a `cols` x `rows` screen, each one iterating and painting BOTH panels and then
/// drawing them. A plain cursor move keeps the map and is cheaper than this; the map is redone
/// every frame here so that the number also covers panning and zooming it.
///
/// With `kitty_px`, the size of the terminal window in pixels, the frames are kitty frames:
/// rendered with the pixels a moving picture gets (at most 400 000 a panel: a third of them each
/// way for 200 x 60 cells in 3456 x 2234 pixels, all of them in a small window) and encoded to
/// protocol bytes. Without, they are half-blocks drawn into a ratatui buffer.
pub fn bench(cols: u16, rows: u16, frames: u32, kitty_px: Option<(usize, usize)>) -> f64 {
    let mut app = App::new(Options {
        archive: None,
        out: PathBuf::new(),
        kitty: kitty_px.is_some(),
        size: (1, 1),
        dry_run: true,
    });
    if let Some((w, h)) = kitty_px {
        app.set_cell_px((w / cols as usize) as u16, (h / rows as usize) as u16);
    }
    let mut term = Terminal::new(TestBackend::new(cols, rows)).expect("the test backend is infallible");
    app.feed("a");
    let t = Instant::now();
    for _ in 0..frames {
        app.tick(LAP_SECONDS / frames as f64);
        app.pane[MAP] = Pane::default();
        app.touch(MAP);
        let _ = term.draw(|f| app.draw(f));
        std::hint::black_box(app.kitty_frame());
    }
    frames as f64 / t.elapsed().as_secs_f64()
}

/// `recipe-001.json in out/recipes`, for a status row that may be too narrow for the folder.
fn name_first(path: &std::path::Path) -> String {
    match (path.file_name(), path.parent()) {
        (Some(name), Some(dir)) => format!("{} in {}", name.to_string_lossy(), dir.display()),
        _ => path.display().to_string(),
    }
}

/// The terminal's answer to `CSI 16 t`, "how many pixels is a cell?", if `bytes`, which is what
/// has been read from it so far, ends with one: `CSI 6 ; height ; width t`. Width first here.
fn cell_size_reply(bytes: &[u8]) -> Option<(u16, u16)> {
    let body = bytes.strip_suffix(b"t")?;
    let start = body.windows(4).rposition(|w| w == b"\x1b[6;")?;
    let (high, wide) = std::str::from_utf8(&body[start + 4..]).ok()?.split_once(';')?;
    // digits and nothing else: `parse` alone would take a sign
    let number = |s: &str| s.parse::<u16>().ok().filter(|&n| n > 0 && s.bytes().all(|b| b.is_ascii_digit()));
    Some((number(wide)?, number(high)?))
}

/// Reading the terminal without waiting for it takes this flag, and `std` does not name it.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
const O_NONBLOCK: i32 = 0o4000;

/// Ask the terminal how many pixels a cell has, and give it a tenth of a second to say.
///
/// crossterm cannot be asked to listen: it throws away an answer it does not know. So the answer
/// is read here, off the terminal itself, one byte at a time and no further than its last byte.
/// Call it when the keys typed so far have been taken: whatever comes in before the answer does
/// is read as well, and lost.
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))
))]
fn ask_cell_size(out: &mut impl Write) -> Option<(u16, u16)> {
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    let mut tty = std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open("/dev/tty").ok()?;
    out.write_all(b"\x1b[16t").ok()?;
    out.flush().ok()?;
    let (mut seen, mut byte, asked) = (Vec::new(), [0u8], Instant::now());
    while asked.elapsed() < Duration::from_millis(100) {
        match tty.read(&mut byte) {
            Ok(1) => {
                seen.push(byte[0]);
                if let Some(cell) = cell_size_reply(&seen) {
                    return Some(cell);
                }
            }
            Ok(_) => return None,
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(1)),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    None
}

#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))
)))]
fn ask_cell_size(_: &mut impl Write) -> Option<(u16, u16)> {
    None
}

/// Kitty: find out how many pixels a cell has. With `ask` the terminal is asked, because it
/// knows; if it does not say, the window's pixels are divided by its cells, which can come out a
/// pixel too many (the window may have a few pixels more than its cells take up); failing that, a
/// guess. Says whether the terminal answered.
fn measure(app: &mut App, out: &mut impl Write, ask: bool) -> bool {
    if !app.opts.kitty {
        return false;
    }
    let divided = || match window_size() {
        Ok(s) if s.columns > 0 && s.rows > 0 && s.width >= s.columns && s.height >= s.rows => {
            Some((s.width / s.columns, s.height / s.rows))
        }
        _ => None,
    };
    let answer = if ask { ask_cell_size(out) } else { None };
    let (w, h) = answer.or_else(divided).unwrap_or((10, 20));
    app.set_cell_px(w, h);
    answer.is_some()
}

/// Undo what the loop asked of the terminal beyond raw mode and the alternate screen, which
/// `ratatui::restore` undoes.
fn leave(kitty: bool) {
    let mut bytes = Vec::new();
    if kitty {
        // every picture there may be, whatever the screen was showing
        IMAGE_ID.iter().for_each(|&id| kitty::delete(&mut bytes, id));
    }
    let mut out = std::io::stdout();
    let _ = out.write_all(&bytes);
    let _ = execute!(out, DisableMouseCapture);
}

fn event_loop(term: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    let mut out = std::io::stdout();
    // before the mouse is asked to report: its reports would be in the way of the answer
    let answers = measure(app, &mut out, true);
    let mut measured = term.size()?;
    execute!(out, EnableMouseCapture)?;
    let mut last = Instant::now();
    while !app.done() {
        let mut pictures = Vec::new();
        term.draw(|f| {
            app.draw(f);
            pictures = app.kitty_frame();
            // The frame is made; what is left is writing it. Text and pictures reach the screen
            // together, and a picture being replaced is not seen half gone. The update is opened
            // only now because a terminal gives up on one that takes too long (Ghostty after a
            // second), and making a frame can take a while where writing it does not.
            let _ = queue!(std::io::stdout(), BeginSynchronizedUpdate);
        })?;
        // one write, nothing in between: the pieces of a picture only make sense together
        // ponytail: a picture is made and encoded off this thread, but written on it, and a write
        // lasts as long as the terminal takes to read: some 20 MB for a full screen of 3456 x 2234.
        // Local terminals keep up; over a slow link, keys wait that long. If it is ever felt,
        // send fewer bytes: PNG (f=100) or deflate (o=z), compressed by the worker.
        out.write_all(&pictures)?;
        execute!(out, EndSynchronizedUpdate)?;
        let nap = Duration::from_millis(if app.busy() { 16 } else { 250 });
        let mut waiting = event::poll(nap)?;
        // a window that is not the size it was measured at has been resized, word of it or not
        // (there is none of a resize that came before the first wait for one)
        let mut resized = app.area.as_size() != measured;
        // everything that queued up while the frame was drawn goes in before the next one:
        // a burst of mouse moves costs one frame, not one each
        while waiting {
            match event::read()? {
                Event::Key(k) => app.on_key(k),
                Event::Mouse(m) => app.on_mouse(m),
                Event::Resize(..) => resized = true,
                _ => {}
            }
            waiting = event::poll(Duration::ZERO)?;
        }
        if resized {
            // A new font size is a resize too; and the pictures went with the screen. A terminal
            // that did not answer the first time is not asked again: waiting for an answer takes
            // in whatever is typed meanwhile, which is only worth it when an answer comes.
            measure(app, &mut out, answers);
            measured = term.size()?;
        }
        let now = Instant::now();
        app.tick((now - last).as_secs_f64());
        last = now;
    }
    Ok(())
}

pub fn run(opts: Options) -> Result<(), String> {
    use std::io::IsTerminal;
    // raw mode and a screenful of escape codes are for a terminal, not for a file or a pipe
    if !std::io::stdout().is_terminal() {
        return Err("the explorer draws on a terminal, and standard output is not one \
                    (`explore --svg FILE` writes a picture of it instead)"
            .into());
    }
    let kitty = opts.kitty;
    let mut app = App::new(opts);
    let mut term = ratatui::try_init().map_err(|e| {
        // it may have got as far as raw mode before it failed
        let _ = ratatui::try_restore();
        e.to_string()
    })?;
    // ratatui has hooked panics to restore the terminal; this goes in front of it for the rest.
    // Not for a worker's panic, which is caught and told on the status row: the explorer goes on.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !WORKER.get() {
            leave(kitty);
            hook(info);
        }
    }));
    let result = event_loop(&mut term, &mut app);
    leave(kitty);
    ratatui::restore();
    // a wallpaper still being written is finished, not left cut in half
    if let Some((rx, _)) = app.export.take() {
        eprintln!("finishing the export ...");
        match rx.recv().map(|landed| landed.and_then(|written| written)) {
            Ok(Ok(path)) => eprintln!("wrote {}", path.display()),
            Ok(Err(e)) => eprintln!("{e}"),
            Err(_) => {}
        }
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker that panics says what went wrong and nothing else comes of it: the picture it
    /// was making is not made, the status row has the news, and the explorer goes on.
    #[test]
    fn a_worker_that_panics_is_news_and_not_the_end() {
        // as in `run`: what a worker says when it dies is for the status row, not for stderr
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !WORKER.get() {
                hook(info);
            }
        }));
        assert_eq!(work("render", || 7).recv().unwrap(), Ok(7));
        let died = work("render", || -> u8 { panic!("boom") });
        assert_eq!(died.recv().unwrap(), Err("the render died: boom".to_string()));
        let died = work("export", || -> u8 { panic!("{} pixels too many", 3) });
        assert_eq!(died.recv().unwrap(), Err("the export died: 3 pixels too many".to_string()));
        let died = work("export", || -> u8 { std::panic::panic_any(5) });
        assert_eq!(died.recv().unwrap(), Err("the export died: it did not say why".to_string()));

        // the full picture of the Julia panel, as the explorer would ask for it, from a worker
        // that dies
        let mut app = App::new(Options {
            archive: None,
            out: PathBuf::new(),
            kitty: true,
            size: (1, 1),
            dry_run: true,
        });
        app.set_cell_px(20, 40);
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let rect = panes(Rect::new(0, 0, 80, 24))[JULIA];
        let (w, h) = (rect.width as usize * 20, rect.height as usize * 40);
        app.pane[JULIA].job = Job::start((app.recipe.clone(), w, h, rect), || panic!("boom"));
        let mut frames = |app: &mut App| {
            while {
                term.draw(|f| app.draw(f)).unwrap();
                app.rendering()
            } {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        frames(&mut app);
        // the news is on the status row; the panel keeps the quick picture it had; the map,
        // whose worker lived, is whole; and the picture that died is not tried again
        assert_eq!(app.status(), "the render died: boom");
        let size = |app: &App, k: usize| app.pane[k].shown.as_ref().map(|s| (s.1, s.2)).unwrap();
        assert!(size(&app, JULIA).0 < w);
        assert_eq!(size(&app, MAP).1, h);
        assert!(app.pane[JULIA].job.as_ref().is_some_and(|j| j.failed));
        frames(&mut app);
        assert!(app.pane[JULIA].job.as_ref().is_some_and(|j| j.failed));

        // the explorer goes on: c moves, rests, and its picture is made whole by a worker
        app.feed("l");
        assert!(!app.status().contains("died"), "a key clears the news");
        app.tick(0.0);
        app.tick(0.2);
        frames(&mut app);
        assert_eq!(size(&app, JULIA), (w, h));
        assert!(!app.status().contains("died"));
    }

    fn speaks(env: &[(&str, &str)]) -> bool {
        speaks_kitty(|name| env.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn the_answer_about_the_cell_size_is_read_and_nothing_else_is() {
        use super::cell_size_reply as reply;
        // Ghostty's answer for a 17 x 36 pixel cell: height first on the wire
        assert_eq!(reply(b"\x1b[6;36;17t"), Some((17, 36)));
        // a key and a mouse report that came in first are not it, and do not hide it
        assert_eq!(reply(b"l\x1b[<35;10;5M\x1b[6;16;8t"), Some((8, 16)));
        // not there yet: every prefix of an answer is no answer, so reading stops on its last byte
        let whole = b"\x1b[6;20;10t";
        for n in 0..whole.len() {
            assert_eq!(reply(&whole[..n]), None, "{:?}", &whole[..n]);
        }
        assert_eq!(reply(whole), Some((10, 20)));
        // something has been read past the answer: it is not at the end any more
        assert_eq!(reply(b"\x1b[6;20;10tq"), None);
        // other reports and nonsense: the window in pixels (to `CSI 14 t`), the screen in cells
        // (to `CSI 18 t`), a cell of no size, no numbers, signs, too many fields
        for not in [
            &b"\x1b[4;720;1280t"[..],
            b"\x1b[8;24;80t",
            b"\x1b[6;0;8t",
            b"\x1b[6;16;0t",
            b"\x1b[6;;t",
            b"\x1b[6;16t",
            b"\x1b[6;+16;8t",
            b"\x1b[6;16;8;2t",
            b"\x1b[6;99999;8t",
            b"6;16;8t",
            b"t",
            b"",
        ] {
            assert_eq!(reply(not), None, "{not:?}");
        }
    }

    #[test]
    fn the_environment_says_whether_the_terminal_speaks_kitty() {
        // what Ghostty and kitty set
        assert!(speaks(&[("TERM_PROGRAM", "ghostty"), ("TERM", "xterm-ghostty")]));
        assert!(speaks(&[("TERM_PROGRAM", "ghostty"), ("TERM", "xterm-256color")]));
        assert!(speaks(&[("TERM", "xterm-ghostty")]));
        assert!(speaks(&[("TERM", "xterm-256color"), ("GHOSTTY_RESOURCES_DIR", "/somewhere")]));
        assert!(speaks(&[("TERM", "xterm-kitty")]));
        assert!(speaks(&[("TERM", "xterm-256color"), ("KITTY_WINDOW_ID", "1")]));

        // terminals that say nothing of the kind
        assert!(!speaks(&[]));
        assert!(!speaks(&[("TERM", "xterm-256color")]));
        assert!(!speaks(&[("TERM_PROGRAM", "Apple_Terminal"), ("TERM", "xterm-256color")]));
        assert!(!speaks(&[("TERM_PROGRAM", "iTerm.app"), ("TERM", "xterm-256color")]));
        assert!(!speaks(&[("TERM_PROGRAM", "vscode"), ("TERM", "xterm-256color")]));
        // WezTerm speaks the protocol but stacks pictures and cells its own way: not by default
        assert!(!speaks(&[("TERM_PROGRAM", "WezTerm"), ("TERM", "xterm-256color")]));
        // set but empty is not set
        assert!(!speaks(&[("TERM", "xterm-256color"), ("KITTY_WINDOW_ID", "")]));

        // a multiplexer in between does not pass pictures on, whatever is outside it
        let ghostty = [("TERM_PROGRAM", "ghostty"), ("GHOSTTY_RESOURCES_DIR", "/somewhere")];
        let inside = |more: &[(&str, &str)]| speaks(&[&ghostty[..], more].concat());
        assert!(inside(&[("TERM", "xterm-ghostty")]));
        assert!(!inside(&[("TERM", "xterm-ghostty"), ("TMUX", "/tmp/tmux-501/default,1,0")]));
        assert!(!inside(&[("TERM", "tmux-256color")]));
        assert!(!inside(&[("TERM", "screen-256color")]));
        assert!(!inside(&[("TERM", "screen")]));
        assert!(!speaks(&[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "3"), ("TMUX", "x")]));
        // an empty TMUX is no tmux
        assert!(inside(&[("TERM", "xterm-ghostty"), ("TMUX", "")]));
    }
}
