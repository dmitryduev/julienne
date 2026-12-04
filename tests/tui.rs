//! The explorer, driven without a terminal: keys, mouse and time go into the `App`, and what
//! comes out is a ratatui buffer, kitty bytes and files.
//!
//! No test here can change the desktop: every `App` is built with `dry_run: true`, and nothing
//! runs `osascript`.

use julienne::recipe::Recipe;
use julienne::render::{Grid, render};
use julienne::search::Archive;
use julienne::tui::{App, Options, bench, screenshot, svg};
use julienne::{colour, export};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// 42 frames of the README's hunt, cut down by tools/thin_archive.py.
const ARCHIVE: &str = "tests/snapshots/archive.json";
const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (200, 60)];

/// The stand-in for `osascript` and the file it leaves its mark in. From the first call on, the
/// stand-in's folder is first on the PATH of this process and of everything it starts: if a bug
/// ever made the explorer start `osascript` by a route the lock does not cover, it would start
/// this, which changes nothing.
fn stand_in() -> &'static (PathBuf, PathBuf) {
    static PLACED: std::sync::OnceLock<(PathBuf, PathBuf)> = std::sync::OnceLock::new();
    PLACED.get_or_init(|| {
        use std::os::unix::fs::PermissionsExt;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/stand-in");
        let mode = std::fs::metadata(dir.join("osascript")).unwrap().permissions().mode();
        assert!(mode & 0o111 != 0, "tools/stand-in/osascript is not executable, so it stands in for nothing");
        let mark = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tui-osascript-was-started");
        let _ = std::fs::remove_file(&mark);
        let rest = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(&rest)));
        // SAFETY: the environment is written here and nowhere else in this test binary, once,
        // inside the OnceLock. Everything else in it reads the environment through std, which
        // takes a lock that this write holds, or not at all.
        unsafe {
            std::env::set_var("PATH", path.unwrap());
            std::env::set_var("JULIENNE_STAND_IN_MARK", &mark);
        }
        (dir, mark)
    })
}

/// Nothing the tests in this file did started `osascript`, the stand-in included.
fn nothing_was_started() {
    let mark = &stand_in().1;
    assert!(!mark.exists(), "osascript was started: {}", std::fs::read_to_string(mark).unwrap_or_default());
}

/// (Whatever a test here presses, and whatever bug loses `dry_run` on its way to the desktop: in
/// this process the desktop is locked, as it is in every process but the `julienne` program's.
/// The two tests that press `y` check that it is; and every App here is made after the stand-in
/// for `osascript` is in place.)
fn opts(out: &Path) -> Options {
    stand_in();
    Options { archive: Some(ARCHIVE.into()), out: out.into(), kitty: false, size: (96, 60), dry_run: true }
}

/// A fresh directory under the target directory for the test called `name`.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tui-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

type Term = Terminal<TestBackend>;

fn screen(cols: u16, rows: u16) -> Term {
    Terminal::new(TestBackend::new(cols, rows)).unwrap()
}

fn draw<'a>(term: &'a mut Term, app: &mut App) -> &'a Buffer {
    term.draw(|f| app.draw(f)).unwrap();
    term.backend().buffer()
}

fn row(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
}

/// The two panels, as the explorer lays them out: side by side under a title row, over two rows
/// of text.
fn panels(cols: u16, rows: u16) -> [Rect; 2] {
    let w = (cols - 1) / 2;
    [Rect::new(0, 1, w, rows - 3), Rect::new(w + 1, 1, cols - w - 1, rows - 3)]
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }
}

fn find(buf: &Buffer, symbol: &str) -> Option<(u16, u16)> {
    let a = buf.area;
    (0..a.height).flat_map(|y| (0..a.width).map(move |x| (x, y))).find(|&p| buf[p].symbol() == symbol)
}

// ---- snapshots

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The symbols of a buffer as lines of text, and a digest of every cell's colours and modifiers.
fn snapshot(buf: &Buffer) -> (String, u64) {
    let (mut text, mut colours) = (String::new(), Vec::new());
    for y in 0..buf.area.height {
        text.push_str(row(buf, y).trim_end());
        text.push('\n');
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            for colour in [c.fg, c.bg] {
                match colour {
                    Color::Reset => colours.extend([0, 0, 0, 0]),
                    Color::Rgb(r, g, b) => colours.extend([1, r, g, b]),
                    other => panic!("the explorer draws in RGB or not at all, not in {other:?}"),
                }
            }
            colours.extend(c.modifier.bits().to_le_bytes());
        }
    }
    (text, fnv1a(&colours))
}

/// Compare a screen with `tests/snapshots/<name>.txt`; `UPDATE_SNAPSHOTS=1` writes it instead.
///
/// The symbols must match everywhere. The colours go through the platform's `powf` and `cbrt`,
/// which may differ in the last bit from one libm to another, so their digest is held only on the
/// platform that wrote the golden file; elsewhere it is reported and not judged.
fn check(name: &str, buf: &Buffer) {
    let path = Path::new("tests/snapshots").join(format!("{name}.txt"));
    let (text, digest) = snapshot(buf);
    let here = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        let golden = format!("colours fnv1a {digest:016x} on {here}\n{text}");
        std::fs::write(&path, golden).unwrap();
        return;
    }
    let hint = format!(
        "if the change is meant, `UPDATE_SNAPSHOTS=1 cargo test --release --test tui` rewrites {}",
        path.display()
    );
    let golden = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; {hint}", path.display()));
    let (head, want) = golden.split_once('\n').unwrap();
    if want != text {
        let at = want
            .lines()
            .zip(text.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(want.lines().count().min(text.lines().count()));
        panic!(
            "{name}: the screen differs from the golden file, first on row {at}:\n  golden: {:?}\n  screen: {:?}\n{hint}",
            want.lines().nth(at).unwrap_or("(no such row)"),
            text.lines().nth(at).unwrap_or("(no such row)"),
        );
    }
    let now = format!("colours fnv1a {digest:016x}");
    match head.split_once(" on ") {
        Some((was, platform)) if platform == here => {
            assert_eq!(was, now, "{name}: the symbols match the golden file but the colours do not; {hint}")
        }
        _ => eprintln!("{name}: {now} here on {here}, golden {head}: colours not judged"),
    }
}

fn shoot(name: &str, keys: &str, sizes: &[(u16, u16)]) {
    for &(cols, rows) in sizes {
        let mut app = App::new(opts(Path::new("unused")));
        let mut term = screen(cols, rows);
        // the size of the panels decides how far a key moves c, so the app sees the screen first
        draw(&mut term, &mut app);
        app.feed(keys);
        check(&format!("{name}-{cols}x{rows}"), draw(&mut term, &mut app));
    }
}

#[test]
fn snapshot_of_the_first_screen() {
    shoot("first", "", &SIZES);
}

#[test]
fn snapshot_after_moving_the_cursor() {
    shoot("moved", "lllkkL", &SIZES);
}

#[test]
fn snapshot_of_the_archive_browser() {
    shoot("browser", "bjl", &SIZES);
}

#[test]
fn snapshot_of_the_full_screen_julia_set() {
    shoot("full", "lllkkz", &[(120, 40)]);
}

/// The legend is cut between items, never inside one, and a wide screen shows all of it.
#[test]
fn legend_fits_every_width() {
    let legend = |cols: u16| {
        let mut app = App::new(opts(Path::new("unused")));
        let line = row(draw(&mut screen(cols, 24), &mut app), 23);
        assert_eq!(line.chars().count(), cols as usize);
        line.trim().to_string()
    };
    let all = legend(200);
    let items: Vec<&str> = all.split("  ").collect();
    assert_eq!(items.len(), 18, "{all}");
    assert!(items.contains(&"z full screen"));
    assert!(all.starts_with("? help  q quit") && all.ends_with("space pause"));
    for cols in [80, 120] {
        let line = legend(cols);
        assert!(line.starts_with("? help  q quit"), "{line}");
        assert!(all.starts_with(&line), "{line}");
        assert!(items.contains(&line.split("  ").last().unwrap()), "{line}");
    }
}

// ---- the live link

/// Moving the cursor redraws the Julia set, and what is on screen is exactly the renderer's
/// picture of the new recipe at the panel's size.
#[test]
fn the_julia_set_follows_the_cursor() {
    let (cols, rows) = (120, 40);
    let julia = panels(cols, rows)[1];
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(cols, rows);
    draw(&mut term, &mut app);
    let (before, c0) = (app.julia().0.to_vec(), app.recipe().c);

    app.feed("l");
    let buf = draw(&mut term, &mut app).clone();
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), (julia.width as usize, julia.height as usize * 2));
    assert!(app.recipe().c[0] > c0[0] && app.recipe().c[1] == c0[1]);
    assert_ne!(rgb, before);
    let r = app.recipe();
    assert_eq!(rgb, colour::halve(&colour::paint_field(r, &render(r, 2 * w, 2 * h, true)), w, h));

    // and those pixels are the cells: the upper pixel is the glyph, the lower its ground
    let px = |x: u16, j: usize| {
        let k = (j * w + x as usize) * 3;
        Color::Rgb(rgb[k], rgb[k + 1], rgb[k + 2])
    };
    for y in 0..julia.height {
        for x in 0..julia.width {
            let cell = &buf[(julia.x + x, julia.y + y)];
            assert_eq!(cell.symbol(), "▀");
            assert_eq!(cell.fg, px(x, y as usize * 2));
            assert_eq!(cell.bg, px(x, y as usize * 2 + 1));
        }
    }
}

/// A key that changes only the look repaints and does not move anything.
#[test]
fn palette_changes_the_colours_and_nothing_else() {
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(80, 24);
    draw(&mut term, &mut app);
    let (before, was) = (app.julia().0.to_vec(), app.recipe().clone());
    app.feed("p");
    draw(&mut term, &mut app);
    assert_ne!(app.julia().0, before);
    assert_ne!(app.recipe().look.palette, was.look.palette);
    assert_eq!((app.recipe().c, app.recipe().view), (was.c, was.view));
    app.feed("P");
    draw(&mut term, &mut app);
    assert_eq!(app.julia().0, before);
}

#[test]
fn the_mouse_points_zooms_and_recentres() {
    use MouseEventKind::*;
    let (cols, rows) = (120, 40);
    let [map, julia] = panels(cols, rows);
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(cols, rows);
    draw(&mut term, &mut app);
    let c0 = app.recipe().c;

    // pointing at the map puts the cursor, and c, under the pointer
    let at = (map.x + 12, map.y + 7);
    app.on_mouse(mouse(Moved, at.0, at.1));
    let buf = draw(&mut term, &mut app);
    assert_eq!(find(buf, "┼"), Some(at));
    assert_ne!(app.recipe().c, c0);
    let (rgb, w, h) = app.julia();
    let r = app.recipe();
    assert_eq!(rgb, colour::halve(&colour::paint_field(r, &render(r, 2 * w, 2 * h, true)), w, h));

    // the wheel zooms the map about the pointer: the cursor stays where it is, the map does not
    let c1 = app.recipe().c;
    let facts = row(buf, rows - 2);
    assert!(facts.contains("map 1.0x"), "{facts}");
    app.on_mouse(mouse(ScrollUp, at.0, at.1));
    let buf = draw(&mut term, &mut app);
    assert_eq!(find(buf, "┼"), Some(at));
    assert_eq!(app.recipe().c, c1);
    let facts = row(buf, rows - 2);
    assert!(!facts.contains("map 1.0x") && facts.contains("julia 1.0x"), "{facts}");

    // a click in the Julia panel puts the clicked point in the middle
    let view = app.recipe().view;
    let (x, y) = (julia.x + 40, julia.y + 9);
    let want = Grid::new(&view, julia.width as usize, julia.height as usize * 2)
        .at((x - julia.x) as f64 + 0.5, (y - julia.y) as f64 * 2.0 + 1.0);
    app.on_mouse(mouse(Down(MouseButton::Left), x, y));
    assert_eq!(app.recipe().view.center, [want.0, want.1]);
    assert_eq!(app.recipe().view.height, view.height);
    // and the wheel there zooms the Julia set, not the map
    app.on_mouse(mouse(ScrollDown, x, y));
    assert!(app.recipe().view.height > view.height);
    assert_eq!(app.recipe().c, c1);

    // outside both panels the mouse does nothing
    let was = app.recipe().clone();
    for kind in [Moved, Down(MouseButton::Left), ScrollUp] {
        app.on_mouse(mouse(kind, 5, 0));
        app.on_mouse(mouse(kind, 5, rows - 1));
    }
    assert_eq!(app.recipe(), &was);
}

#[test]
fn keys_act_on_the_focused_panel() {
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(120, 40);
    draw(&mut term, &mut app);
    let home = app.recipe().view;

    // the map has the focus first: zooming and panning it leaves the Julia set's camera alone
    app.feed("++WD");
    assert_eq!(app.recipe().view, home);
    let facts = row(draw(&mut term, &mut app), 38);
    assert!(!facts.contains("map 1.0x"), "{facts}");

    app.feed("\t+");
    assert!(app.recipe().view.height < home.height);
    app.feed("D");
    assert!(app.recipe().view.center[0] > 0.0 && app.recipe().view.center[1] == 0.0);
    app.feed("]]");
    assert_eq!(app.recipe().view.angle, 30.0);
    app.feed("[[[");
    assert_eq!(app.recipe().view.angle, 345.0);

    let it = app.recipe().max_iter;
    app.feed("i");
    assert_eq!(app.recipe().max_iter, it * 2);
    app.feed("II");
    assert_eq!(app.recipe().max_iter, it / 2);

    app.feed("r");
    assert_eq!(app.recipe().view, home);
    let facts = row(draw(&mut term, &mut app), 38);
    assert!(facts.contains("map 1.0x") && facts.contains("julia 1.0x"), "{facts}");

    // panning the map can take the cursor off it; a reset, like the next move, brings it back
    app.feed("\tAAAAAAAAAAAA");
    assert_eq!(find(draw(&mut term, &mut app), "┼"), None);
    app.feed("r");
    assert!(find(draw(&mut term, &mut app), "┼").is_some());
}

/// `f` goes through twelve families and comes back; every recipe on the way is a valid one.
#[test]
fn families_cycle() {
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(80, 24);
    let first = app.recipe().clone();
    let mut names = Vec::new();
    for _ in 0..12 {
        app.recipe().validate().unwrap();
        let title = row(draw(&mut term, &mut app), 0);
        assert!(find(term.backend().buffer(), "┼").is_some(), "{title}");
        names.push(app.recipe().family.name());
        app.feed("f");
    }
    assert_eq!(app.recipe(), &first);
    names.dedup();
    assert_eq!(names.len(), 12, "{names:?}");
    assert!(names.contains(&"newton z^5-1".to_string()) && names.contains(&"phoenix".to_string()));
    app.feed("F");
    assert_eq!(app.recipe().family.name(), "phoenix");
}

/// `a` takes c round |c| = 0.7885 for z^2 + c, space holds it, and time is the only thing that
/// moves it.
#[test]
fn animation_runs_on_ticks() {
    let mut app = App::new(opts(Path::new("unused")));
    let radius = |app: &App| app.recipe().c[0].hypot(app.recipe().c[1]);
    app.feed("a");
    assert!(app.busy());
    app.tick(1.0);
    let c1 = app.recipe().c;
    assert!((radius(&app) - 0.7885).abs() < 1e-12);
    app.tick(1.0);
    assert_ne!(app.recipe().c, c1);
    assert!((radius(&app) - 0.7885).abs() < 1e-12);

    app.feed(" ");
    let held = app.recipe().c;
    app.tick(5.0);
    assert_eq!(app.recipe().c, held);
    assert!(!app.busy());
    app.feed(" ");
    app.tick(1.0);
    assert_ne!(app.recipe().c, held);

    // a whole lap comes back to where it started
    let start = app.recipe().c;
    for _ in 0..240 {
        app.tick(0.1);
    }
    let end = app.recipe().c;
    assert!((end[0] - start[0]).hypot(end[1] - start[1]) < 1e-9);

    app.feed("a");
    let stopped = app.recipe().c;
    app.tick(1.0);
    assert_eq!(app.recipe().c, stopped);
}

// ---- the archive

#[test]
fn enter_flies_into_the_selected_tile() {
    let tiles = Archive::load(Path::new(ARCHIVE)).unwrap().tiles();
    let want = tiles[9].clone().unwrap().recipe;
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(120, 40);
    draw(&mut term, &mut app);

    app.feed("bjl");
    let buf = draw(&mut term, &mut app);
    let label = row(buf, 38);
    assert!(label.contains(&tiles[9].as_ref().unwrap().label()), "{label}");
    assert_eq!(find(buf, "┼"), None);

    // Esc goes back and changes nothing
    let was = app.recipe().clone();
    app.feed("\x1b");
    assert_eq!(app.recipe(), &was);
    assert!(find(draw(&mut term, &mut app), "┼").is_some());

    // Enter: the tile's map and parameter at once, its camera after a flight of under a second
    app.feed("b\n");
    assert!(app.busy());
    assert_eq!((app.recipe().family, app.recipe().c), (want.family, want.c));
    assert_eq!(app.recipe().look, want.look);
    assert_eq!(app.recipe().view.height, 2.6);
    app.tick(0.4);
    let mid = app.recipe().view.height;
    assert!(mid < 2.6 && mid > want.view.height);
    let buf = draw(&mut term, &mut app);
    assert!(find(buf, "┼").is_some() && row(buf, 0).contains("parameter plane"));
    app.tick(0.5);
    assert_eq!(app.recipe(), &want);
    assert!(!app.busy());
}

/// Whatever is typed or clicked during the flight into a tile lands the flight first and then
/// does what it does: nothing is flown over a second later.
#[test]
fn keys_during_a_flight_are_kept() {
    let tile = Archive::load(Path::new(ARCHIVE)).unwrap().tiles()[9].clone().unwrap().recipe;
    let home = Recipe::quadratic(0.0, 0.0).view;
    let julia = panels(120, 40)[1];
    // into the tile, a tenth of a second of flight, then `act`, then the rest of the second the
    // flight would have taken: what `act` made of the picture is still what it is
    let fly = |act: &dyn Fn(&mut App)| {
        let mut app = App::new(opts(Path::new("unused")));
        draw(&mut screen(120, 40), &mut app);
        app.feed("bjl\n");
        app.tick(0.1);
        let v = app.recipe().view;
        assert!(v.height < home.height && v.height > tile.view.height, "in flight");
        act(&mut app);
        let then = app.recipe().clone();
        assert!(!app.busy(), "the flight has landed");
        app.tick(1.0);
        app.tick(1.0);
        assert_eq!(app.recipe(), &then, "what was done during the flight was undone after it");
        then
    };
    // a key that changes nothing lands on the tile's frame, at once
    assert_eq!(fly(&|app| app.feed("x")), tile);
    // a reset is a reset
    assert_eq!(fly(&|app| app.feed("r")).view, home);
    // zoom, turn and pan are the tile's frame zoomed, turned and panned
    let zoomed = fly(&|app| app.feed("\t+")).view;
    assert_eq!(
        (zoomed.height, zoomed.center, zoomed.angle),
        (tile.view.height * 0.8, tile.view.center, tile.view.angle)
    );
    let turned = fly(&|app| app.feed("]")).view;
    assert_eq!((turned.height, turned.center), (tile.view.height, tile.view.center));
    assert_eq!(turned.angle, (tile.view.angle + 15.0).rem_euclid(360.0));
    let panned = fly(&|app| app.feed("\tD")).view;
    assert_eq!((panned.height, panned.angle), (tile.view.height, tile.view.angle));
    assert_ne!(panned.center, tile.view.center);
    // another family is that family whole, not the old tile's crop of it
    let other = fly(&|app| app.feed("f"));
    assert_ne!(other.family, tile.family);
    assert_eq!(other.view, home);
    // a click in the Julia panel recentres the tile's frame on the point clicked
    let (x, y) = (julia.x + 10, julia.y + 5);
    let want = Grid::new(&tile.view, julia.width as usize, julia.height as usize * 2)
        .at((x - julia.x) as f64 + 0.5, (y - julia.y) as f64 * 2.0 + 1.0);
    let clicked = fly(&|app| app.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, y))).view;
    assert_eq!((clicked.center, clicked.height), ([want.0, want.1], tile.view.height));
    // a pointer that merely moves does not cut the flight short
    let mut app = App::new(opts(Path::new("unused")));
    draw(&mut screen(120, 40), &mut app);
    app.feed("bjl\n");
    app.tick(0.1);
    app.on_mouse(mouse(MouseEventKind::Moved, x, y));
    assert!(app.busy() && app.recipe().view.height > tile.view.height);
    app.tick(1.0);
    assert_eq!(app.recipe(), &tile);
}

#[test]
fn the_browser_selection_stays_on_the_grid() {
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(80, 24);
    let label = |app: &mut App, term: &mut Term| row(draw(term, app), 22).trim().to_string();
    app.feed("b");
    let first = label(&mut app, &mut term);
    app.feed("hhkk");
    assert_eq!(label(&mut app, &mut term), first);
    // the bottom right corner, by way of rows that are scrolled off an 80 x 24 screen
    app.feed("jjjjjjjjjjllllllllll");
    let last = label(&mut app, &mut term);
    app.feed("jl");
    assert_eq!(label(&mut app, &mut term), last);
    assert_ne!(last, first);
    // cell 2 is not in the fixture: the tile is empty, says so, and Enter on it stays put
    app.feed("kkkkkkkhhhhh");
    let empty = label(&mut app, &mut term);
    assert!(empty.starts_with("nothing filed under z^2+c"), "{empty}");
    app.feed("\n");
    assert_eq!(label(&mut app, &mut term), empty);
}

/// Esc and then a key, read together, look like Alt and the key. They are taken as what they
/// most likely are: two keys.
#[test]
fn a_quick_esc_and_a_key_are_two_keys() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(80, 24);
    // out of the browser, and then the help: not the help over the browser
    app.feed("b");
    app.on_key(alt('?'));
    app.feed(" ");
    assert!(row(draw(&mut term, &mut app), 0).contains("parameter plane"));
    // out of the full screen, and then a step to the right
    app.feed("z");
    let c = app.recipe().c;
    app.on_key(alt('l'));
    assert!(find(draw(&mut term, &mut app), "┼").is_some());
    assert!(app.recipe().c[0] > c[0]);
}

#[test]
fn no_archive_no_browser() {
    let mut app = App::new(Options { archive: None, ..opts(Path::new("unused")) });
    let mut term = screen(80, 24);
    app.feed("b");
    let buf = draw(&mut term, &mut app);
    assert!(row(buf, 22).contains("no archive"));
    assert!(row(buf, 0).contains("parameter plane"));
}

// ---- files

/// JSON keeps a double to within a rounding of its last bit, so that is how close a reloaded
/// recipe has to be.
fn same_recipe(a: &Recipe, b: &Recipe) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-12 * x.abs().max(1.0);
    a.family == b.family
        && a.max_iter == b.max_iter
        && a.look == b.look
        && close(a.c[0], b.c[0])
        && close(a.c[1], b.c[1])
        && close(a.view.center[0], b.view.center[0])
        && close(a.view.center[1], b.view.center[1])
        && close(a.view.height, b.view.height)
        && close(a.view.angle, b.view.angle)
}

#[test]
fn a_saved_recipe_reloads() {
    let dir = scratch("save");
    let mut app = App::new(opts(&dir));
    let mut term = screen(80, 24);
    draw(&mut term, &mut app);
    app.feed("llkp\t+D]s");
    let path = dir.join("recipes").join("recipe-001.json");
    let back = Recipe::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(same_recipe(&back, app.recipe()), "{back:?}");
    assert_ne!(&back, &Recipe::quadratic(-0.8, 0.156));
    let status = app.status();
    assert!(status.starts_with("saved recipe-001.json in "), "{status}");

    // a second save is a second file
    app.feed("fs");
    let second = dir.join("recipes").join("recipe-002.json");
    let back = Recipe::from_json(&std::fs::read_to_string(second).unwrap()).unwrap();
    assert!(same_recipe(&back, app.recipe()));
    assert_eq!(back.family.name(), "z^3+c");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Let the export thread finish. Nothing here is timed: it waits as long as it takes.
fn land(app: &mut App) {
    assert!(app.exporting());
    while app.exporting() {
        app.tick(0.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn export_writes_a_png_of_the_asked_size() {
    let dir = scratch("export");
    let mut app = App::new(opts(&dir));
    let mut term = screen(80, 24);
    app.feed("e");
    let status = row(draw(&mut term, &mut app), 22);
    assert!(status.contains("exporting a 96x60 wallpaper"), "{status}");
    land(&mut app);
    let path = dir.join("wallpaper-001.png");
    assert_eq!(image::image_dimensions(&path).unwrap(), (96, 60));
    let status = app.status();
    assert!(status.starts_with("wrote wallpaper-001.png in "), "{status}");
    // `e` does not ask about the desktop, so `y` is just a key
    app.feed("y");
    assert_eq!(app.desktop(), None);
    // the file is the recipe's picture
    let want = colour::image(app.recipe(), 96, 60, 2);
    assert_eq!(image::open(&path).unwrap().into_rgb8().into_raw(), want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Is the question about the desktop anywhere on this screen, `y/n` and all?
fn question_on(buf: &Buffer) -> bool {
    (0..buf.area.height).any(|y| row(buf, y).contains("set as desktop wallpaper? y/n"))
}

/// `w` exports and then asks; only `y` sets the desktop, and in a dry run "sets" means "says how".
#[test]
fn the_desktop_waits_for_a_yes() {
    let dir = scratch("desktop");
    let options = opts(&dir);
    assert!(options.dry_run, "this test must never be able to touch the desktop");
    let mut app = App::new(options);
    assert!(export::DESKTOP_LOCKED.load(std::sync::atomic::Ordering::Relaxed), "locked before any key");
    let mut term = screen(80, 24);
    // `w`, the export done, and a frame drawn: the question is on the screen
    let mut ask = |app: &mut App| {
        app.feed("w");
        land(app);
        assert!(question_on(draw(&mut term, app)));
    };

    // `w` alone: a file and a question, nothing set
    ask(&mut app);
    assert!(dir.join("wallpaper-001.png").exists());
    let asked = app.status();
    assert!(asked.starts_with("set as desktop wallpaper? y/n"), "{asked}");
    assert!(asked.ends_with("wallpaper-001.png"), "{asked}");
    assert_eq!(app.desktop(), None);
    // and the question is what the status row shows, as far as the row is wide: on the narrowest
    // screen that has panels at all it is still there, `y/n` and all
    let shown = row(draw(&mut screen(80, 24), &mut app), 22);
    assert!(asked.starts_with(shown.trim()) && shown.trim().len() > 70, "{shown}");
    assert!(question_on(draw(&mut screen(32, 8), &mut app)));
    // time passing is not an answer
    app.tick(60.0);
    assert_eq!(app.status(), asked);
    assert_eq!(app.desktop(), None);

    // `n` is a no, and the question is gone: a `y` after it answers nothing
    app.feed("n");
    assert_eq!(app.desktop(), None);
    assert_eq!(app.status(), "desktop left alone");
    app.feed("y");
    assert_eq!(app.desktop(), None);

    // any key but `y` is a no, a capital Y included, and it is not also taken as a command
    for key in ["\n", "Y", "q", "\x1b", "b", "?"] {
        ask(&mut app);
        app.feed(key);
        assert_eq!(app.desktop(), None, "{key:?}");
        assert_eq!(app.status(), "desktop left alone", "{key:?}");
        assert!(!app.done());
    }

    // `y`: the command for the file just written, shown and not run
    ask(&mut app);
    app.feed("y");
    let file = dir.join("wallpaper-008.png");
    assert!(file.exists());
    let cmd = app.desktop().expect("y sets the desktop").to_string();
    assert_eq!(cmd, export::set_wallpaper(&file, true).unwrap());
    assert!(cmd.starts_with("osascript -e ") && cmd.contains("wallpaper-008.png"), "{cmd}");
    let said = app.status();
    assert!(said.starts_with("dry run") && said.contains(&cmd), "{said}");
    nothing_was_started();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The question can only be answered where it can be read. When the export lands behind the
/// archive browser, under the help box, on a screen too small to draw on, or before a frame has
/// been drawn, there is no question on the screen, and then a `y` is not an answer: it is
/// whatever `y` is there. The question waits, and is asked when the panels are back.
#[test]
fn the_question_is_answered_only_where_it_is_seen() {
    let dir = scratch("unseen");
    let options = opts(&dir);
    assert!(options.dry_run, "this test must never be able to touch the desktop");
    let mut app = App::new(options);
    assert!(export::DESKTOP_LOCKED.load(std::sync::atomic::Ordering::Relaxed), "locked before any key");
    let mut term = screen(80, 24);
    draw(&mut term, &mut app);
    // `y` with nothing on the screen to say yes to: the desktop is as it was. Then the question
    // comes up, and `y` is a yes to the wallpaper it names.
    let blind_then_seen = |app: &mut App, term: &mut Term, back: &str, file: &str| {
        let before = app.desktop().map(str::to_string);
        assert!(!question_on(draw(term, app)), "{file}");
        app.feed("y");
        assert_eq!(app.desktop().map(str::to_string), before, "a blind y set the desktop ({file})");
        app.feed(back);
        assert!(question_on(draw(term, app)), "{file}");
        assert_eq!(app.desktop().map(str::to_string), before, "{file}");
        app.feed("y");
        assert!(app.desktop().is_some_and(|cmd| cmd.contains(file)), "{:?}", app.desktop());
    };

    // into the browser while the export is on its way: `y` there is no key at all, nor are others
    app.feed("wb");
    land(&mut app);
    app.feed("lj");
    assert_eq!(app.desktop(), None);
    blind_then_seen(&mut app, &mut term, "\x1b", "wallpaper-001.png");

    // the help box up when the export lands, on a screen where it covers the status row: the
    // blind `y` has closed the box, as any key does, and that is all it did
    let mut low = screen(80, 20);
    app.feed("w?");
    land(&mut app);
    blind_then_seen(&mut app, &mut low, "", "wallpaper-002.png");

    // a screen too small to draw anything on
    app.feed("w");
    land(&mut app);
    assert!(!question_on(draw(&mut screen(20, 5), &mut app)));
    app.feed("y");
    assert!(app.desktop().is_some_and(|cmd| cmd.contains("wallpaper-002.png")));
    assert!(question_on(draw(&mut term, &mut app)));
    app.feed("y");
    assert!(app.desktop().is_some_and(|cmd| cmd.contains("wallpaper-003.png")));

    // the export landed and no frame has been drawn since: the question has not been asked yet
    app.feed("w");
    land(&mut app);
    app.feed("y");
    assert!(app.desktop().is_some_and(|cmd| cmd.contains("wallpaper-003.png")));
    assert!(question_on(draw(&mut term, &mut app)));
    app.feed("n");
    assert_eq!(app.status(), "desktop left alone");
    assert!(app.desktop().is_some_and(|cmd| cmd.contains("wallpaper-003.png")));
    assert!(dir.join("wallpaper-004.png").exists() && !dir.join("wallpaper-005.png").exists());
    nothing_was_started();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the Julia set alone

/// `z` gives the Julia set the whole screen but the two rows of text, the keys go on working
/// there, and `z` or Esc gives the map back.
#[test]
fn z_fills_the_screen_with_the_julia_set() {
    let (cols, rows) = (120u16, 40u16);
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(cols, rows);
    draw(&mut term, &mut app);
    let small = app.julia().0.to_vec();

    app.feed("z");
    let buf = draw(&mut term, &mut app).clone();
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), (cols as usize, (rows as usize - 2) * 2));
    let r = app.recipe();
    assert_eq!(rgb, colour::halve(&colour::paint_field(r, &render(r, 2 * w, 2 * h, true)), w, h));
    assert_ne!(rgb, small);
    // the picture is every cell above the text, title row included, and nothing is drawn on it
    for y in 0..rows - 2 {
        assert!(row(&buf, y).chars().all(|c| c == '▀'), "row {y}");
    }
    assert_eq!(find(&buf, "┼"), None);
    // c, which the title had, is on the status row; the legend is where it was
    let facts = row(&buf, rows - 2);
    assert!(facts.contains("c = -0.800000+0.156000i") && !facts.contains("map"), "{facts}");
    assert!(row(&buf, rows - 1).contains("z full screen"));

    // zoom, pan, turn and palette act on the picture, whichever panel had the focus before
    let home = app.recipe().view;
    let look = app.recipe().look.clone();
    app.feed("+D]p");
    let v = app.recipe().view;
    assert!(v.height < home.height && v.center[0] > 0.0 && v.angle == 15.0);
    assert_ne!(app.recipe().look, look);
    // the arrows still move c, and the picture follows
    let before = app.julia().0.to_vec();
    let c = app.recipe().c;
    app.feed("l");
    draw(&mut term, &mut app);
    assert!(app.recipe().c[0] > c[0]);
    assert_ne!(app.julia().0, before);

    // the mouse: a click recentres on the cell clicked, the wheel zooms
    let view = app.recipe().view;
    let want = Grid::new(&view, w, h).at(30.5, 2.0 * 12.0 + 1.0);
    app.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 30, 12));
    assert_eq!(app.recipe().view.center, [want.0, want.1]);
    app.on_mouse(mouse(MouseEventKind::ScrollUp, 30, 12));
    assert!(app.recipe().view.height < view.height);
    // there is no map under the pointer to point at
    let c = app.recipe().c;
    app.on_mouse(mouse(MouseEventKind::Moved, 30, 12));
    assert_eq!(app.recipe().c, c);

    // Esc and `z` both go back to the two panels, with the focus where it was: Tab did nothing
    app.feed("\t\x1b");
    let buf = draw(&mut term, &mut app);
    assert!(find(buf, "┼").is_some());
    assert!(row(buf, 0).starts_with("▸ z^2+c"), "{}", row(buf, 0));
    assert_eq!(app.julia().1, panels(cols, rows)[1].width as usize);
    app.feed("z");
    assert_eq!(find(draw(&mut term, &mut app), "┼"), None);
    app.feed("z");
    assert!(find(draw(&mut term, &mut app), "┼").is_some());
}

// ---- kitty

/// The pixels of a cell in these tests: big enough that a panel of an 80 x 24 screen has more
/// pixels than a frame is given, and so needs its worker.
const CELL: (usize, usize) = (20, 40);

/// Two pictures are the same picture. (Said without printing megabytes of pixels when not.)
#[track_caller]
fn same(a: &[u8], b: &[u8]) {
    let differ = a.iter().zip(b).filter(|(x, y)| x != y).count();
    assert!(a == b, "the pictures differ: {} and {} bytes, {differ} of them not the same", a.len(), b.len());
}

/// The pixels of a rectangle of cells.
fn pixels(r: Rect) -> (usize, usize) {
    (r.width as usize * CELL.0, r.height as usize * CELL.1)
}

/// What a picture is drawn with at once, before a worker has made all of it: at most 400 000
/// pixels, one in so many across, and as many down as keep the shape of its cells.
fn coarse((w, h): (usize, usize)) -> (usize, usize) {
    let div = ((w * h) as f64 / 400_000.0).sqrt().ceil() as usize;
    assert!(div > 1, "a {w} x {h} picture is drawn whole at once");
    (w / div, ((w / div * h) as f64 / w as f64).round() as usize)
}

struct KittyImage {
    /// Where the cursor was put before the picture, 1-based as on the wire.
    row: usize,
    col: usize,
    keys: HashMap<String, String>,
    rgb: Vec<u8>,
}

impl KittyImage {
    fn key(&self, k: &str) -> usize {
        self.keys[k].parse().unwrap()
    }

    fn id(&self) -> usize {
        self.key("i")
    }

    /// The cells the picture is shown over.
    fn rect(&self) -> Rect {
        Rect::new(self.col as u16 - 1, self.row as u16 - 1, self.key("c") as u16, self.key("r") as u16)
    }

    /// Its pixels, across and down.
    fn size(&self) -> (usize, usize) {
        (self.key("s"), self.key("v"))
    }

    /// The pixels of a rectangle of it.
    fn block(&self, x: usize, y: usize, w: usize, h: usize) -> Vec<u8> {
        let s = self.key("s");
        (y..y + h).flat_map(|j| self.rgb[(j * s + x) * 3..][..w * 3].iter().copied()).collect()
    }
}

/// What `App::kitty_frame` tells the terminal: show a picture, or take one away.
enum Wire {
    Show(KittyImage),
    Delete(usize),
}

fn unbase64(text: &[u8]) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("not base64: {:?}", c as char),
    };
    assert_eq!(text.len() % 4, 0);
    let mut out = Vec::new();
    for quad in text.chunks(4) {
        let pad = quad.iter().rev().take_while(|&&c| c == b'=').count();
        assert!(pad <= 2);
        let n = quad[..4 - pad].iter().fold(0u32, |n, &c| n << 6 | value(c) as u32) << (6 * pad);
        out.extend(&n.to_be_bytes()[1..4 - pad]);
    }
    out
}

/// Read what `App::kitty_frame` wrote, holding it to the protocol. A picture is a cursor move,
/// then one APC `G` sequence with the keys and the first piece of base64, then pieces that carry
/// only `m` and `q`, each at most 4096 bytes and all but the last a whole number of quads, with
/// nothing in between. Taking a picture away is one sequence, by id. Nothing else is in there.
fn parse_kitty(mut bytes: &[u8]) -> Vec<Wire> {
    fn cut<'a>(bytes: &mut &'a [u8], open: &[u8], close: &[u8]) -> &'a [u8] {
        let b: &'a [u8] = bytes;
        assert!(b.starts_with(open), "expected {open:?} at {:?}", &b[..b.len().min(24)]);
        let end = b.windows(close.len()).position(|w| w == close).expect("unterminated sequence");
        *bytes = &b[end + close.len()..];
        &b[open.len()..end]
    }
    fn control(text: &[u8]) -> HashMap<String, String> {
        std::str::from_utf8(text)
            .unwrap()
            .split(',')
            .map(|kv| kv.split_once('=').unwrap())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    let mut wire = Vec::new();
    while !bytes.is_empty() {
        if bytes.starts_with(b"\x1b_G") {
            // by id, pixels and all (the capital I), and without an answer
            let keys = control(cut(&mut bytes, b"\x1b_G", b"\x1b\\"));
            assert_eq!((keys["a"].as_str(), keys["d"].as_str(), keys["q"].as_str()), ("d", "I", "2"));
            assert_eq!(keys.len(), 4);
            wire.push(Wire::Delete(keys["i"].parse().unwrap()));
            continue;
        }
        let at = String::from_utf8(cut(&mut bytes, b"\x1b[", b"H").to_vec()).unwrap();
        let (row, col) = at.split_once(';').unwrap();
        let (mut keys, mut payload, mut pieces) = (HashMap::new(), Vec::new(), 0);
        loop {
            let body = cut(&mut bytes, b"\x1b_G", b"\x1b\\");
            let semi = body.iter().position(|&b| b == b';').unwrap();
            let control = control(&body[..semi]);
            let piece = &body[semi + 1..];
            assert!(!piece.is_empty() && piece.len() <= 4096);
            // no piece may be answered: an answer would be read as keys
            assert_eq!(control["q"], "2");
            let more = control["m"] == "1";
            if more {
                assert_eq!(piece.len() % 4, 0);
            }
            if pieces == 0 {
                keys = control;
            } else {
                assert_eq!(control.len(), 2, "later pieces carry m and q and nothing else");
            }
            payload.extend(piece);
            pieces += 1;
            if !more {
                break;
            }
        }
        assert_eq!(pieces, payload.len().div_ceil(4096));
        let im = KittyImage {
            row: row.parse().unwrap(),
            col: col.parse().unwrap(),
            keys,
            rgb: unbase64(&payload),
        };
        // what every picture of the explorer's is: raw RGB shown as it is sent, the cursor left
        // alone, one placement, under the text and under cells with a ground of their own
        for (key, value) in [("a", "T"), ("f", "24"), ("C", "1"), ("p", "1")] {
            assert_eq!(im.keys[key], value, "{key}");
        }
        assert!(im.keys["z"].parse::<i64>().unwrap() < i32::MIN as i64 / 2);
        assert_eq!(im.rgb.len(), im.key("s") * im.key("v") * 3);
        assert!(im.key("c") > 0 && im.key("r") > 0);
        wire.push(Wire::Show(im));
    }
    wire
}

/// A pretend terminal: the pictures it would be showing after the frames it was given, and the
/// cells it would be showing them over.
#[derive(Default)]
struct Shown(BTreeMap<usize, Rect>);

impl Shown {
    /// Take in the bytes of a frame. Returns the pictures in it.
    fn take(&mut self, bytes: &[u8]) -> Vec<KittyImage> {
        let mut images = Vec::new();
        for w in parse_kitty(bytes) {
            match w {
                Wire::Show(im) => {
                    self.0.insert(im.id(), im.rect());
                    images.push(im);
                }
                Wire::Delete(id) => {
                    assert!(self.0.remove(&id).is_some(), "picture {id} was taken away but was not there")
                }
            }
        }
        images
    }

    fn ids(&self) -> Vec<usize> {
        self.0.keys().copied().collect()
    }

    /// A picture shows through a cell only if the cell has no background of its own, so every
    /// cell over a picture must have none: anything the explorer draws over one is bare glyphs,
    /// and what needs a ground (the help box) takes the pictures away first.
    fn check(&self, buf: &Buffer) {
        for (id, r) in &self.0 {
            assert!(
                buf.area.contains((r.right() - 1, r.bottom() - 1).into()),
                "picture {id} is off the screen"
            );
            for (x, y) in (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| (x, y))) {
                assert_eq!(buf[(x, y)].bg, Color::Reset, "the cell at ({x}, {y}) hides picture {id}");
            }
        }
    }
}

fn kitty_app(cols: u16, rows: u16) -> (App, Term, Shown) {
    let mut app = App::new(Options { kitty: true, ..opts(Path::new("unused")) });
    app.set_cell_px(CELL.0 as u16, CELL.1 as u16);
    (app, screen(cols, rows), Shown::default())
}

/// One turn of the loop with kitty: draw, send the pictures, and hold the cells to them.
fn frame(app: &mut App, term: &mut Term, shown: &mut Shown) -> Vec<KittyImage> {
    let buf = draw(term, app).clone();
    let images = shown.take(&app.kitty_frame());
    shown.check(&buf);
    images
}

/// Frames until no worker has a picture in the making. Nothing here is timed: it takes as long
/// as it takes. Returns the pictures those frames brought, by id (which of two workers is done
/// first is anybody's guess) and for one id in the order they came.
fn settle(app: &mut App, term: &mut Term, shown: &mut Shown) -> Vec<KittyImage> {
    let mut images = Vec::new();
    loop {
        images.extend(frame(app, term, shown));
        if !app.rendering() {
            images.sort_by_key(|im| im.id());
            return images;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The two panels with kitty: whenever something changes, a picture at once with as many pixels
/// as a frame is given; all of them from a worker once it is at rest; and nothing sent twice.
#[test]
fn kitty_frames_are_well_formed() {
    let (cols, rows) = (80u16, 24u16);
    let rects = panels(cols, rows);
    let (mut app, mut term, mut shown) = kitty_app(cols, rows);

    // the first frame: both pictures at once, coarse, each hung on its panel's top left cell
    let buf = draw(&mut term, &mut app).clone();
    // the panels are empty cells for the pictures to show through, but for the cursor
    assert!(find(&buf, "▀").is_none());
    let cursor = find(&buf, "┼").expect("the cursor is text over the picture");
    assert!(rects[0].contains(cursor.into()));
    let images = shown.take(&app.kitty_frame());
    shown.check(&buf);
    assert_eq!(images.len(), 2);
    for (k, im) in images.iter().enumerate() {
        // a fixed picture id per panel: the next frame replaces this one
        assert_eq!((im.id(), im.rect()), (k + 1, rects[k]));
        assert_eq!(im.size(), coarse(pixels(rects[k])));
    }
    // more than one piece went by: 400 x 420 pixels are 672 000 bytes of base64
    assert!(images[1].rgb.len() > 3 * 4096);
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), coarse(pixels(rects[1])));
    same(&images[1].rgb, rgb);
    assert!(app.rendering() && app.busy());

    // then all the pixels of both, from the workers
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(
        images.iter().map(|im| (im.id(), im.rect(), im.size())).collect::<Vec<_>>(),
        [(1, rects[0], pixels(rects[0])), (2, rects[1], pixels(rects[1]))]
    );
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), pixels(rects[1]));
    same(&images[1].rgb, rgb);
    let r = app.recipe();
    same(rgb, &colour::paint_field(r, &render(r, w, h, true)));
    assert!(!app.busy());

    // nothing changed, nothing sent
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());

    // c moves: the Julia set alone, coarse, and no worker while it moves
    app.feed("l");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].size()), (2, coarse(pixels(rects[1]))));
    same(&images[0].rgb, app.julia().0);
    assert!(app.busy() && !app.rendering());

    // the tick after a key carries the wait before the key, however long: that is not rest
    app.tick(5.0);
    assert!(app.busy());
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());
    assert!(!app.rendering());
    // still moving: still coarse
    app.tick(0.1);
    app.feed("l");
    app.tick(0.1);
    app.tick(0.1);
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].size(), coarse(pixels(rects[1])));

    // at rest for 150 ms: once more, in full, when the worker is done
    app.tick(0.06);
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].size()), (2, pixels(rects[1])));
    same(&images[0].rgb, app.julia().0);
    let r = app.recipe();
    same(&images[0].rgb, &colour::paint_field(r, &render(r, w, h, true)));
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());

    // a picture that comes back from its worker after c has moved on is dropped
    app.feed("l");
    app.tick(0.0);
    app.tick(0.2);
    assert_eq!(frame(&mut app, &mut term, &mut shown).len(), 1);
    assert!(app.rendering());
    app.feed("l");
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1, "the picture of where c was must not be shown");
    let (rgb, cw, ch) = app.julia();
    assert_eq!((cw, ch), coarse(pixels(rects[1])));
    same(&images[0].rgb, rgb);
    let r = app.recipe();
    same(rgb, &colour::paint_field(r, &render(r, cw, ch, true)));
    // and when c rests, the picture of where it is now is made
    app.tick(0.0);
    app.tick(0.2);
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    let r = app.recipe();
    same(&images[0].rgb, &colour::paint_field(r, &render(r, w, h, true)));

    // a new palette is nothing moving: both pictures coarse in the same frame, then both in full
    app.feed("p");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.iter().map(|im| im.size()).collect::<Vec<_>>(), rects.map(|r| coarse(pixels(r))));
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.iter().map(|im| im.size()).collect::<Vec<_>>(), rects.map(pixels));

    // the help box is cells with a ground of their own, and such cells never go over a picture:
    // while it is up the pictures are taken away, and when it goes they are back as they were
    app.feed("?");
    let buf = draw(&mut term, &mut app).clone();
    assert!(shown.take(&app.kitty_frame()).is_empty());
    assert!(shown.ids().is_empty());
    assert_ne!(buf[(cols / 2, rows / 2)].bg, Color::Reset);
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());
    app.feed("?");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(
        images.iter().map(|im| (im.id(), im.size())).collect::<Vec<_>>(),
        [(1, pixels(rects[0])), (2, pixels(rects[1]))]
    );
    same(&images[1].rgb, app.julia().0);
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());

    // a resized window has lost its pictures: both go again, as they are
    app.set_cell_px(CELL.0 as u16, CELL.1 as u16);
    shown.0.clear();
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(
        images.iter().map(|im| (im.id(), im.size())).collect::<Vec<_>>(),
        [(1, pixels(rects[0])), (2, pixels(rects[1]))]
    );
    same(&images[1].rgb, app.julia().0);

    // a screen too small for panels shows no pictures: the ones there are taken away
    term.backend_mut().resize(20, 5);
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());
    assert!(shown.ids().is_empty());
}

/// The archive browser with kitty: cells at once, then the page of tiles as one picture of real
/// pixels, with the frame round the chosen tile in cells on top.
#[test]
fn kitty_browser_shows_pixels() {
    let (cols, rows) = (120u16, 40u16);
    let tiles = Archive::load(Path::new(ARCHIVE)).unwrap().tiles();
    let (mut app, mut term, mut shown) = kitty_app(cols, rows);
    settle(&mut app, &mut term, &mut shown);
    assert_eq!(shown.ids(), [1, 2]);

    // cells first: the page in half-blocks, every cell with a colour of its own, and the two
    // panels' pictures gone
    app.feed("b");
    let buf = draw(&mut term, &mut app).clone();
    assert!((0..rows).all(|y| (0..cols).all(|x| buf[(x, y)].bg != Color::Reset)));
    assert!(shown.take(&app.kitty_frame()).is_empty());
    assert!(shown.ids().is_empty());
    assert!(app.rendering() && app.busy());
    // the grid, read off the cells: the frame round the first tile is a bar on either side
    let (left, top) = find(&buf, "▐").unwrap();
    let right = find(&buf, "▌").unwrap().0;
    let th = (top..rows).take_while(|&y| buf[(left, y)].symbol() == "▐").count() as u16;
    let (iw, tw) = (right - left - 1, right - left);
    let span = Rect::new(left + 1, top, 7 * tw + iw, 8 * th);
    assert!(span.right() < cols && span.bottom() <= rows - 2 && th >= 3);
    let tile = |k: usize| Rect::new(span.x + (k % 8) as u16 * tw, span.y + (k / 8) as u16 * th, iw, th);

    // then pixels: the whole page as one picture, with the pixels its cells have
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    let sheet = &images[0];
    assert_eq!((sheet.id(), sheet.rect(), sheet.size()), (3, span, pixels(span)));
    assert_eq!(shown.ids(), [3]);
    // a tile is the recipe's picture where the half-blocks had it, on half a row less than its
    // cells; an empty one is flat; between them is the ground of the cells around
    let (pw, ph) = (iw as usize * CELL.0, (2 * th as usize - 1) * CELL.1 / 2);
    let corner = |k: usize| ((tile(k).x - span.x) as usize * CELL.0, (tile(k).y - span.y) as usize * CELL.1);
    // the first two and the last two tiles there are, whichever cells the fixture happens to fill
    let filled: Vec<usize> = (0..64).filter(|&k| tiles[k].is_some()).collect();
    for &k in filled.iter().take(2).chain(filled.iter().rev().take(2)) {
        let e = tiles[k].as_ref().unwrap();
        let (x, y) = corner(k);
        same(&sheet.block(x, y, pw, ph), &colour::image(&e.recipe, pw, ph, 2));
    }
    let empty = (0..64).find(|&k| tiles[k].is_none()).unwrap();
    let (x, y) = corner(empty);
    let flat = sheet.block(x, y, pw, ph);
    assert!(flat.chunks(3).all(|px| px == &flat[..3]));
    let ground = sheet.block(pw, 0, 1, 1);
    assert_ne!(ground, flat[..3]);
    assert!(sheet.block(pw, 0, CELL.0, pixels(span).1).chunks(3).all(|px| px == ground), "a gap column");
    assert!(sheet.block(0, ph, pixels(span).0, CELL.1 / 2).chunks(3).all(|px| px == ground), "a gap row");

    // the cells over the picture are empty, but for the frame round the chosen tile, which is
    // line glyphs on its edge; the cells round the picture keep their colour
    let buf = draw(&mut term, &mut app).clone();
    assert!(app.kitty_frame().is_empty());
    let framed = |buf: &Buffer, k: usize| {
        let r = tile(k);
        let at = |x: u16, y: u16| buf[(x, y)].symbol().to_string();
        let corners = [
            at(r.x, r.y),
            at(r.right() - 1, r.y),
            at(r.x, r.bottom() - 1),
            at(r.right() - 1, r.bottom() - 1),
        ];
        corners == ["┏", "┓", "┗", "┛"]
            && at(r.x + 1, r.y) == "━"
            && at(r.x + 1, r.bottom() - 1) == "━"
            && at(r.x, r.y + 1) == "┃"
            && at(r.right() - 1, r.y + 1) == "┃"
            && at(r.x + 1, r.y + 1) == " "
    };
    assert!(framed(&buf, 0) && !framed(&buf, 1));
    let glyphs = (span.y..span.bottom())
        .flat_map(|y| (span.x..span.right()).map(move |x| (x, y)))
        .filter(|&p| buf[p].symbol() != " ")
        .count();
    assert_eq!(
        glyphs,
        2 * iw as usize + 2 * th as usize - 4,
        "nothing but the frame is drawn on the picture"
    );
    assert!(find(&buf, "▀").is_none());
    for (x, y) in
        [(0, 0), (span.x - 1, span.y), (span.right(), span.y), (span.x, span.bottom()), (5, rows - 2)]
    {
        assert_ne!(buf[(x, y)].bg, Color::Reset, "({x}, {y}) is not over the picture");
    }

    // choosing another tile moves the frame and sends nothing
    app.feed("lj");
    let buf = draw(&mut term, &mut app).clone();
    assert!(app.kitty_frame().is_empty());
    shown.check(&buf);
    assert!(framed(&buf, 9) && !framed(&buf, 0));
    let label = row(&buf, rows - 2);
    assert!(label.contains(&tiles[9].as_ref().unwrap().label()), "{label}");

    // the help box over the browser: the picture goes, the page is cells again behind the box,
    // and the picture is back, without being made again, when the box goes
    app.feed("?");
    let buf = draw(&mut term, &mut app).clone();
    assert!(shown.take(&app.kitty_frame()).is_empty());
    assert!(shown.ids().is_empty());
    assert!(find(&buf, "▀").is_some());
    assert!((0..rows).all(|y| (0..cols).all(|x| buf[(x, y)].bg != Color::Reset)));
    app.feed("?");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    same(&images[0].rgb, &sheet.rgb);
    assert!(!app.rendering());

    // Esc: the page is taken away, and the panels' pictures are back, as they were
    app.feed("\x1b");
    let images = frame(&mut app, &mut term, &mut shown);
    let rects = panels(cols, rows);
    assert_eq!(
        images.iter().map(|im| (im.id(), im.rect(), im.size())).collect::<Vec<_>>(),
        [(1, rects[0], pixels(rects[0])), (2, rects[1], pixels(rects[1]))]
    );
    assert_eq!(shown.ids(), [1, 2]);
    same(&images[1].rgb, app.julia().0);

    // the page is still in hand: opening the browser again shows it in the same frame
    app.feed("b");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].rect()), (3, span));
    same(&images[0].rgb, &sheet.rgb);
    assert_eq!(shown.ids(), [3]);
    assert!(!app.rendering());

    // Enter flies into the chosen tile: the page goes, the panels come back with its recipe
    app.feed("\n");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.iter().map(|im| im.id()).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(shown.ids(), [1, 2]);
    assert_eq!(app.recipe().c, tiles[9].as_ref().unwrap().recipe.c);
    // the flight lands, and after a rest the picture is whole
    app.tick(1.0);
    app.tick(0.0);
    app.tick(0.2);
    settle(&mut app, &mut term, &mut shown);
    assert_eq!(app.recipe(), &tiles[9].as_ref().unwrap().recipe);
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), pixels(rects[1]));
    let r = app.recipe();
    same(rgb, &colour::paint_field(r, &render(r, w, h, true)));
}

/// A page that does not fit is scrolled, and a scrolled page is another picture.
#[test]
fn kitty_browser_pages() {
    let (cols, rows) = (80u16, 24u16);
    let (mut app, mut term, mut shown) = kitty_app(cols, rows);
    app.feed("b");
    let first = settle(&mut app, &mut term, &mut shown);
    assert_eq!(first.len(), 1);
    assert_eq!(shown.ids(), [3]);
    let span = first[0].rect();
    assert_eq!(first[0].size(), pixels(span));
    // seven rows of three cells fit under the spare row: the eighth is a page down
    assert_eq!((span.y, span.height), (1, 21));

    // down the first page: the same picture stays
    app.feed("jjjjjj");
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());
    assert_eq!(shown.ids(), [3]);
    // onto the last row: the page scrolls, its picture goes, cells stand in, a new one comes
    app.feed("j");
    let buf = draw(&mut term, &mut app).clone();
    assert!(shown.take(&app.kitty_frame()).is_empty());
    assert!(shown.ids().is_empty());
    assert!(find(&buf, "▀").is_some() && app.rendering());
    let second = settle(&mut app, &mut term, &mut shown);
    assert_eq!(second.len(), 1);
    assert_eq!((second[0].id(), second[0].rect()), (3, span));
    // the page moved up a row of tiles: what was the second row is now the first
    let (w, h) = pixels(span);
    let band = h / 7;
    same(&second[0].block(0, 0, w, band * 6), &first[0].block(0, band, w, band * 6));
    assert_ne!(second[0].rgb, first[0].rgb);

    // a window of another size has cells of another size: the picture is made again for them
    app.set_cell_px(10, 20);
    shown.0.clear();
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!(
        (images[0].rect(), images[0].size()),
        (span, (span.width as usize * 10, span.height as usize * 20))
    );
}

/// `z` with kitty: the Julia set over the whole screen but the two rows of text, coarse at once
/// and then with every pixel that area has, and the map's picture gone until `z` or Esc.
#[test]
fn kitty_full_screen_has_every_pixel() {
    let (cols, rows) = (80u16, 24u16);
    let rects = panels(cols, rows);
    let whole = Rect::new(0, 0, cols, rows - 2);
    let (mut app, mut term, mut shown) = kitty_app(cols, rows);
    let before = settle(&mut app, &mut term, &mut shown);
    let map = before.iter().rfind(|im| im.id() == 1).unwrap();
    assert_eq!(map.size(), pixels(rects[0]));

    app.feed("z");
    let buf = draw(&mut term, &mut app).clone();
    let images = shown.take(&app.kitty_frame());
    shown.check(&buf);
    // the map's picture is taken away, and the Julia set's is over everything but the text
    assert_eq!(shown.ids(), [2]);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].rect(), images[0].size()), (2, whole, coarse(pixels(whole))));
    // nothing is drawn on it: no title, no cursor
    for y in 0..rows - 2 {
        assert_eq!(row(&buf, y).trim(), "", "row {y}");
    }
    assert!(row(&buf, rows - 2).contains("c = -0.800000+0.156000i"));

    // at rest it has every pixel of that area: 1600 x 880 here
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].rect(), images[0].size()), (2, whole, (1600, 880)));
    let (rgb, w, h) = app.julia();
    assert_eq!((w, h), (1600, 880));
    same(&images[0].rgb, rgb);
    let r = app.recipe();
    same(rgb, &colour::paint_field(r, &render(r, w, h, true)));
    assert!(frame(&mut app, &mut term, &mut shown).is_empty());

    // the keys go on working: a zoom is the picture coarse at once, and in full after a rest
    app.feed("+");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].rect(), images[0].size()), (whole, coarse(pixels(whole))));
    app.tick(0.0);
    app.tick(0.2);
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].size(), (1600, 880));
    let r = app.recipe();
    same(&images[0].rgb, &colour::paint_field(r, &render(r, 1600, 880, true)));

    // Esc: the two panels again. The map was never thrown away and goes as it was; the Julia
    // set is drawn for its panel, coarse and then in full
    app.feed("\x1b");
    let images = frame(&mut app, &mut term, &mut shown);
    assert_eq!(shown.ids(), [1, 2]);
    assert_eq!(
        images.iter().map(|im| (im.id(), im.rect(), im.size())).collect::<Vec<_>>(),
        [(1, rects[0], pixels(rects[0])), (2, rects[1], coarse(pixels(rects[1])))]
    );
    same(&images[0].rgb, &map.rgb);
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].id(), images[0].rect(), images[0].size()), (2, rects[1], pixels(rects[1])));

    // `z` from the browser's side of things: fly into a tile while the Julia set has the screen
    app.feed("zb");
    settle(&mut app, &mut term, &mut shown);
    assert_eq!(shown.ids(), [3]);
    app.feed("\n");
    app.tick(1.0);
    app.tick(0.0);
    app.tick(0.2);
    let images = settle(&mut app, &mut term, &mut shown);
    assert_eq!(shown.ids(), [2]);
    assert_eq!((images.last().unwrap().rect(), images.last().unwrap().size()), (whole, (1600, 880)));
}

// ---- pictures and numbers for the README

#[test]
fn svg_draws_half_blocks_as_squares_and_text_as_text() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 6, 2));
    buf[(0, 0)].set_symbol("▀").set_fg(Color::Rgb(255, 0, 0)).set_bg(Color::Rgb(0, 0, 255));
    buf[(1, 0)].set_symbol("▀").set_fg(Color::Rgb(255, 0, 0)).set_bg(Color::Rgb(0, 255, 0));
    buf.set_string(1, 1, "a<b &", ratatui::style::Style::new().fg(Color::Rgb(1, 2, 3)));
    let s = svg(&buf);
    // 9 x 18 pixels a cell
    assert!(s.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 54 36\""));
    assert!(s.trim_end().ends_with("</svg>"));
    // the two red upper pixels are one rectangle, the lower ones one each
    assert!(s.contains("<rect x=\"0\" y=\"0\" width=\"18\" height=\"9\" fill=\"#ff0000\"/>"));
    assert!(s.contains("<rect x=\"0\" y=\"9\" width=\"9\" height=\"9\" fill=\"#0000ff\"/>"));
    assert!(s.contains("<rect x=\"9\" y=\"9\" width=\"9\" height=\"9\" fill=\"#00ff00\"/>"));
    // the text starts at its cell, is pinned to its five cells, and is escaped
    assert!(s.contains("<text x=\"9\" y=\"31.5\" textLength=\"45\""), "{s}");
    assert!(s.contains("fill=\"#010203\"") && s.contains(">a&lt;b &amp;</text>"), "{s}");
    assert!(!s.contains('▀'));
}

#[test]
fn screenshot_is_the_screen_after_the_keys() {
    let shot = |keys: &str| screenshot(opts(Path::new("unused")), 80, 24, keys);
    let first = shot("");
    assert!(first.contains("viewBox=\"0 0 720 432\" width=\"720\" height=\"432\""));
    assert!(first.contains("parameter plane") && first.contains("? help"));
    assert!(first.matches("<rect").count() > 1000);
    assert_eq!(first, shot(""), "a screenshot is a function of its keys");
    assert_ne!(first, shot("ll"));
    // a flight has landed by the time the picture is taken: the tile's own frame is on screen
    let tile = Archive::load(Path::new(ARCHIVE)).unwrap().tiles()[0].clone().unwrap();
    let landed = shot("b\n");
    assert!(landed.contains(&format!("{:+.6}", tile.recipe.c[0])), "c of the tile in the title");
    // kitty is ignored: an SVG has no terminal to draw into
    let kitty = Options { kitty: true, ..opts(Path::new("unused")) };
    assert_eq!(screenshot(kitty, 80, 24, ""), first);
}

/// A picture of the explorer leaves nothing behind: the keys that write files write none.
#[test]
fn a_screenshot_writes_no_files() {
    let dir = scratch("shot");
    let shot = screenshot(opts(&dir), 80, 24, "lsew");
    assert!(!dir.exists(), "a screenshot wrote into {}", dir.display());
    // no export was started for the picture to be caught in the middle of, and none to ask about
    assert!(!shot.contains("exporting") && !shot.contains("y/n") && !shot.contains("saved"));
    // the status row says why nothing happened, and the keys before those still count
    assert!(shot.contains("`w` writes a file, and a picture of the explorer writes none"), "{}", {
        let at = shot.find("writes").unwrap_or(0);
        &shot[at.saturating_sub(80)..(at + 80).min(shot.len())]
    });
    assert_ne!(screenshot(opts(&dir), 80, 24, "lse"), screenshot(opts(&dir), 80, 24, "se"));
    assert!(!dir.exists());
}

/// Where doubles run out, measured, and where the explorer stops zooming.
///
/// The rows of a 3456 x 2234 frame, as the renderer places them, about a point with coordinates
/// between 1 and 2: the coarsest doubles a Julia set has to live on, 2.2e-16 apart.
#[test]
fn zoom_stops_short_of_where_doubles_run_out() {
    let rows = |height: f64, samples: usize| -> Vec<f64> {
        let mut view = Recipe::quadratic(0.0, 0.0).view;
        (view.center, view.height) = ([1.3, 1.3], height);
        let g = Grid::new(&view, 3456, 2234 * samples);
        (0..2234 * samples).map(|j| g.at(0.5, j as f64 + 0.5).1).collect()
    };
    let distinct = |ys: &[f64]| 1 + ys.windows(2).filter(|p| p[0] != p[1]).count();
    // a frame 5e-13 high: every row is still a number of its own. A little lower, they are not.
    assert_eq!(distinct(&rows(5.0e-13, 1)), 2234);
    assert!(distinct(&rows(4.5e-13, 1)) < 2234);
    // the two samples a wallpaper takes for each pixel give out sooner: below 1e-12
    assert_eq!(distinct(&rows(1e-12, 2)), 4468);
    assert!(distinct(&rows(7e-13, 2)) < 4468);
    // rows that are different numbers are not yet rows that are where they should be: at 1e-12
    // some are half a pixel out, at 1e-11 none is more than a twentieth
    let uneven = |height: f64| {
        let step = height / 2234.0;
        rows(height, 1).windows(2).map(|p| ((p[0] - p[1]) / step - 1.0).abs()).fold(0.0, f64::max)
    };
    assert!(uneven(1e-12) > 0.4, "{}", uneven(1e-12));
    assert!(uneven(1e-11) < 0.05, "{}", uneven(1e-11));

    // 1e-11 is where the explorer stops, with the keys and with the wheel
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(120, 40);
    draw(&mut term, &mut app);
    app.feed("\t");
    (0..200).for_each(|_| app.feed("+"));
    assert_eq!(app.recipe().view.height, 1e-11);
    app.feed("-");
    assert_eq!(app.recipe().view.height, 1e-11 * 1.25);
    let julia = panels(120, 40)[1];
    (0..9).for_each(|_| app.on_mouse(mouse(MouseEventKind::ScrollUp, julia.x + 7, julia.y + 7)));
    assert_eq!(app.recipe().view.height, 1e-11);
    // and it is still a picture there
    draw(&mut term, &mut app);
    app.recipe().validate().unwrap();
}

/// The speed is whatever the machine gives; what is held is that the helper runs both ways.
#[test]
fn bench_counts_frames() {
    let blocks = bench(80, 24, 6, None);
    let kitty = bench(80, 24, 6, Some((640, 384)));
    assert!(blocks.is_finite() && blocks > 0.0, "{blocks}");
    assert!(kitty.is_finite() && kitty > 0.0, "{kitty}");
}

// ---- robustness

/// No size of terminal, however silly, and no key or click on it, panics.
#[test]
fn small_screens_do_not_panic() {
    use MouseEventKind::*;
    for (cols, rows) in [(1, 1), (5, 2), (20, 5), (31, 8), (32, 7), (32, 8), (33, 9), (47, 11), (80, 8)] {
        for kitty in [false, true] {
            let mut app = App::new(Options { kitty, ..opts(Path::new("unused")) });
            let mut term = screen(cols, rows);
            // the explorer, the help over it, the browser, the help over that, a flight, and back
            let steps = [
                "",
                "lLkK",
                "\t+-WASD[]",
                "a",
                "?",
                " ",
                "b",
                "jjjjjjjjllllllll",
                "?",
                " ",
                "\n",
                "r",
                "b",
                "\x1b",
                "z",
                "+D]pl",
                "bl\n",
                "\x1b",
            ];
            for keys in steps {
                app.feed(keys);
                app.tick(0.5);
                for kind in [Moved, Down(MouseButton::Left), ScrollUp, ScrollDown] {
                    for (x, y) in [(0, 0), (cols - 1, rows - 1), (cols / 2, rows / 2)] {
                        app.on_mouse(mouse(kind, x, y));
                    }
                }
                draw(&mut term, &mut app);
                app.kitty_frame();
                app.recipe().validate().unwrap();
            }
        }
    }
}

// ---- the real thing

/// Without a terminal to draw on there is no explorer: one line of why, and not a byte of escape
/// codes into the file or the pipe that standard output is.
#[test]
fn the_explorer_wants_a_terminal() {
    use std::process::{Command, Stdio};
    for mode in [&[][..], &["--kitty"], &["--half-blocks"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_julienne"))
            .args(["explore", "--dry-run", "--archive", ARCHIVE])
            .args(mode)
            .env("JULIENNE_LOCK_DESKTOP", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{mode:?}");
        assert!(out.stdout.is_empty(), "{mode:?}: {:?}", String::from_utf8_lossy(&out.stdout));
        assert_eq!(said.trim_end().lines().count(), 1, "{mode:?}: {said}");
        assert!(said.contains("standard output is not") && said.contains("terminal"), "{mode:?}: {said}");
    }
}

/// The binary in a pseudo-terminal: it starts, takes keys, quits on `q` with status 0 and gives
/// the screen back; and under --dry-run a `y` to the question about the desktop is a dry run.
/// Needs python3 for the pty. Without it the test is skipped, unless JULIENNE_REQUIRE_PTY is set,
/// as it is in CI: this is the one test that holds the --dry-run of `julienne explore`.
#[test]
fn the_binary_runs_in_a_pty() {
    use std::process::Command;
    stand_in();
    let python = Command::new("python3").arg("--version").output();
    if !python.is_ok_and(|o| o.status.success()) {
        assert!(
            std::env::var_os("JULIENNE_REQUIRE_PTY").is_none(),
            "no python3, and JULIENNE_REQUIRE_PTY says this test must run"
        );
        eprintln!("SKIP the_binary_runs_in_a_pty: no python3");
        return;
    }
    // half-blocks; pictures on a terminal that says how big its cells are; pictures on one that
    // does not. (The mode is always named: left to itself the explorer would go by the terminal
    // these tests happen to be run in.)
    // And left to itself in Ghostty: pictures unasked, and half-blocks when asked for.
    let cases: [(bool, &[&str], &[&str]); 5] = [
        (false, &[], &["--half-blocks"]),
        (false, &[], &["--kitty"]),
        (false, &["--mute"], &["--kitty"]),
        (true, &["--pictures"], &[]),
        (true, &[], &["--half-blocks"]),
    ];
    for (ghostty, terminal, mode) in cases {
        let mut smoke = Command::new("python3");
        smoke
            .arg("tools/pty_smoke.py")
            .args(terminal)
            .args([env!("CARGO_BIN_EXE_julienne"), "explore", "--dry-run", "--archive", ARCHIVE])
            // the script presses `w` and `y`: the wallpaper that writes is small and goes here
            .args(["--size", "96x60", "-o"])
            .arg(scratch("smoke"))
            .args(mode);
        smoke.env("JULIENNE_LOCK_DESKTOP", "1");
        if ghostty {
            smoke.env("TERM_PROGRAM", "ghostty").env("TERM", "xterm-256color").env_remove("TMUX");
        }
        let out = smoke.output().unwrap();
        assert!(
            out.status.success(),
            "ghostty {ghostty} {terminal:?} {mode:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let _ = scratch("smoke"); // which removes it
    nothing_was_started();
}

/// Moving c off the map slides the map after it, whichever way c went: the cursor is on the map
/// after every key.
#[test]
fn the_map_follows_the_cursor() {
    let (cols, rows) = (120, 40);
    let map = panels(cols, rows)[0];
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(cols, rows);
    draw(&mut term, &mut app);
    // up, down, left, right, each far enough to leave the map as it stood
    for (key, axis, sign) in [("k", 1, 1.0), ("j", 1, -1.0), ("h", 0, -1.0), ("l", 0, 1.0)] {
        let start = app.recipe().c;
        for press in 0..90 {
            app.feed(key);
            let at = find(draw(&mut term, &mut app), "┼");
            let on_map = at.is_some_and(|(x, y)| map.contains((x, y).into()));
            assert!(
                on_map,
                "{key:?} pressed {} times: the cursor is at {at:?}, the map is {map:?}",
                press + 1
            );
        }
        let moved = (app.recipe().c[axis] - start[axis]) * sign;
        assert!(moved > 1.0, "{key:?}: c went {moved} that way");
    }
}

/// What the map panel shows when the explorer opens on z^2 + c: the parameter plane about -0.6,
/// 2.8 high, in the Julia panel's palette and without glow (a critical orbit has no distance
/// estimate).
fn map_recipe(julia: &Recipe) -> Recipe {
    use julienne::recipe::{Look, View};
    Recipe {
        c: [0.0, 0.0],
        view: View { center: [-0.6, 0.0], height: 2.8, angle: 0.0 },
        look: Look { glow: 0.0, ..julia.look.clone() },
        ..julia.clone()
    }
}

/// The left panel is the parameter plane, pixel for pixel: every cell of it but the seven of the
/// cursor is the renderer's map at twice the size, halved.
#[test]
fn the_map_panel_is_the_parameter_plane() {
    use julienne::render::render_map;
    let (cols, rows) = (120, 40);
    let map = panels(cols, rows)[0];
    let mut app = App::new(opts(Path::new("unused")));
    let buf = draw(&mut screen(cols, rows), &mut app).clone();
    let (w, h) = (map.width as usize, map.height as usize * 2);
    let r = map_recipe(app.recipe());
    let field = render_map(r.family, &r.view, r.max_iter, 2 * w, 2 * h);
    // a Mandelbrot set, not something flat: a fifth of the frame never escapes
    let inside = (0..field.n.len()).filter(|&k| field.inside(k)).count() as f64 / field.n.len() as f64;
    assert!((0.15..0.25).contains(&inside), "{inside}"); // measured 0.1925
    let rgb = colour::halve(&colour::paint_field(&r, &field), w, h);
    let px = |x: u16, j: usize| {
        let k = (j * w + x as usize) * 3;
        Color::Rgb(rgb[k], rgb[k + 1], rgb[k + 2])
    };
    let mut pictured = 0;
    for y in 0..map.height {
        for x in 0..map.width {
            let cell = &buf[(map.x + x, map.y + y)];
            // under the cursor the lower pixel still shows
            assert_eq!(cell.bg, px(x, y as usize * 2 + 1), "({x}, {y})");
            if cell.symbol() == "▀" {
                assert_eq!(cell.fg, px(x, y as usize * 2), "({x}, {y})");
                pictured += 1;
            }
        }
    }
    assert_eq!(pictured, map.width as usize * map.height as usize - 7);
}

/// The same with kitty: the picture sent at once and the one the worker makes are both the
/// parameter plane, at their own sizes.
#[test]
fn kitty_map_panel_is_the_parameter_plane() {
    use julienne::render::render_map;
    let (cols, rows) = (80u16, 24u16);
    let map = panels(cols, rows)[0];
    let (mut app, mut term, mut shown) = kitty_app(cols, rows);
    let r = map_recipe(app.recipe());
    let plane =
        |(w, h): (usize, usize)| colour::paint_field(&r, &render_map(r.family, &r.view, r.max_iter, w, h));
    let first = frame(&mut app, &mut term, &mut shown);
    assert_eq!((first[0].id(), first[0].size()), (1, coarse(pixels(map))));
    same(&first[0].rgb, &plane(coarse(pixels(map))));
    let full = settle(&mut app, &mut term, &mut shown);
    let whole = full.iter().rfind(|im| im.id() == 1).unwrap();
    assert_eq!(whole.size(), pixels(map));
    same(&whole.rgb, &plane(pixels(map)));
}

/// Every key that changes what the Julia panel shows redraws it: after each one the pixels are
/// the renderer's picture of the recipe as it now stands.
#[test]
fn every_key_that_changes_the_picture_redraws_it() {
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(120, 40);
    draw(&mut term, &mut app);
    // iterations, then (Tab: the Julia set has the focus) zoom, pan, turn, reset, family, palette
    for keys in ["i", "I", "\t+", "D", "W", "]", "-", "r", "f", "p", "I"] {
        let before = app.recipe().clone();
        app.feed(keys);
        draw(&mut term, &mut app);
        let (rgb, w, h) = app.julia();
        let r = app.recipe();
        assert_ne!(r, &before, "{keys:?} changed nothing");
        assert!(
            rgb == colour::halve(&colour::paint_field(r, &render(r, 2 * w, 2 * h, true)), w, h),
            "after {keys:?} the Julia panel is not the picture of its recipe"
        );
    }
}

/// The keys that had no test: W A S D each go their own way, + keeps the cursor where it is on
/// the map, `i` stops at the most a recipe may have, a second export waits, and Ctrl-C quits.
/// (dry_run is on, as everywhere in this file, and the question is answered with `n`.)
#[test]
fn the_other_keys() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let dir = scratch("other-keys");
    let mut app = App::new(opts(&dir));
    let mut term = screen(120, 40);
    draw(&mut term, &mut app);

    // the map has the focus: + zooms it about the cursor, which stays in its cell
    let cursor = find(draw(&mut term, &mut app), "┼").unwrap();
    app.feed("++");
    let buf = draw(&mut term, &mut app);
    assert_eq!(find(buf, "┼"), Some(cursor));
    assert!(row(buf, 38).contains("map 1.6x"), "{}", row(buf, 38));

    // the Julia set: W is up and A is left on screen, a tenth of the height each; S and D undo them
    app.feed("r\tW");
    let c = app.recipe().view.center;
    assert!(c[0] == 0.0 && (c[1] - 0.26).abs() < 1e-12, "W: {c:?}");
    app.feed("SA");
    let c = app.recipe().view.center;
    assert!((c[0] + 0.26).abs() < 1e-12 && c[1].abs() < 1e-12, "S then A: {c:?}");
    app.feed("D");
    assert!(app.recipe().view.center[0].abs() < 1e-12);

    // `i` doubles up to the limit of a recipe and no further
    app.feed("iiiiiiiiiiii");
    assert_eq!(app.recipe().max_iter, 100_000);
    app.recipe().validate().unwrap();
    app.feed("IIIIIIIIIIIIIIII");
    assert_eq!(app.recipe().max_iter, 16);

    // one export at a time: an `e` while `w` is writing starts nothing, and `w` still asks
    app.feed("we");
    land(&mut app);
    let asked = app.status();
    assert!(
        asked.starts_with("set as desktop wallpaper? y/n") && asked.ends_with("wallpaper-001.png"),
        "{asked}"
    );
    assert!(!dir.join("wallpaper-002.png").exists());
    app.feed("n");
    assert_eq!(app.desktop(), None);

    // Ctrl-C quits; Ctrl with anything else does not
    app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
    assert!(!app.done());
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.done());
    nothing_was_started();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The mouse on the map: a drag moves c like a click, a pointer passing over does not stop a lap,
/// and behind the archive browser the mouse does nothing.
#[test]
fn the_mouse_and_the_lap() {
    use MouseEventKind::*;
    let (cols, rows) = (120, 40);
    let map = panels(cols, rows)[0];
    let mut app = App::new(opts(Path::new("unused")));
    let mut term = screen(cols, rows);
    draw(&mut term, &mut app);

    let at = (map.x + 20, map.y + 9);
    app.on_mouse(mouse(Drag(MouseButton::Left), at.0, at.1));
    assert_eq!(find(draw(&mut term, &mut app), "┼"), Some(at));

    // a lap goes on under a passing pointer, and a click takes c off it
    app.feed("a");
    app.tick(1.0);
    app.on_mouse(mouse(Moved, map.x + 5, map.y + 5));
    app.tick(1.0);
    let c = app.recipe().c;
    assert!((c[0].hypot(c[1]) - 0.7885).abs() < 1e-12 && app.busy(), "{c:?}");
    app.on_mouse(mouse(Down(MouseButton::Left), at.0, at.1));
    assert!(!app.busy());
    assert_eq!(find(draw(&mut term, &mut app), "┼"), Some(at));

    // behind the browser nothing listens to the mouse
    let was = app.recipe().clone();
    app.feed("b");
    draw(&mut term, &mut app);
    for kind in [Moved, Down(MouseButton::Left), Drag(MouseButton::Left), ScrollUp] {
        app.on_mouse(mouse(kind, map.x + 30, map.y + 12));
    }
    assert_eq!(app.recipe(), &was);
}
