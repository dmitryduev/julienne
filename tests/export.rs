//! Files out: wallpapers that re-render from their recipes, the gallery page, the contact sheet,
//! and a wallpaper setter that can be asked what it would do without doing it.

use julienne::export::{self, base64};
use julienne::recipe::Recipe;
use julienne::search::{self, Archive, Config};
use std::path::Path;

/// A fresh folder under the target directory, where `cargo clean` finds whatever a failed test leaves.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("export-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn small_archive() -> Archive {
    let mut a = search::hunt(&Config::new(5, 768), search::judge, None, |_, _| {});
    search::dress(&mut a);
    a
}

/// RFC 4648, section 10.
#[test]
fn base64_test_vectors() {
    for (plain, coded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64(plain.as_bytes()), coded);
    }
    assert_eq!(base64(&[0xfb, 0xff, 0xbe]), "+/++");
}

/// Any tile re-renders from the recipe written next to it: decode the PNG, render the JSON,
/// compare every byte. And the gallery page stands alone.
#[test]
fn wallpapers_rerender_from_their_recipes() {
    let dir = scratch("wallpapers");
    let tiles: Vec<_> = small_archive().tiles().into_iter().flatten().take(3).map(Some).collect();
    assert_eq!(tiles.len(), 3);
    let (w, h) = (320, 207);
    let mut seen = Vec::new();
    let page =
        export::wallpapers(&tiles, &dir, (w, h), 2, |n, path, _| seen.push((n, path.to_path_buf()))).unwrap();
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 2, 3]);
    for (_, png) in &seen {
        let img = image::open(png).unwrap().into_rgb8();
        assert_eq!((img.width(), img.height()), (w as u32, h as u32));
        let recipe =
            Recipe::from_json(&std::fs::read_to_string(png.with_extension("json")).unwrap()).unwrap();
        assert_eq!(
            img.as_raw(),
            &julienne::colour::image(&recipe, w, h, 2),
            "{} is not what its recipe renders",
            png.display()
        );
    }
    let html = std::fs::read_to_string(&page).unwrap();
    assert_eq!(html.matches("<figure>").count(), 3);
    assert_eq!(
        html.matches("src=\"data:image/jpeg;base64,/9j/").count(),
        3,
        "thumbnails are JPEGs inside the page"
    );
    assert!(!html.contains("src=\"http") && !html.contains("<script"), "the page needs nothing but itself");
    for (_, png) in &seen {
        let name = png.file_name().unwrap().to_str().unwrap();
        assert!(html.contains(&format!("href=\"wallpapers/{name}\"")), "no link to {name}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn contact_sheet_is_eight_by_eight() {
    let tiles = small_archive().tiles();
    let (tw, th) = (48, 31);
    let (rgb, w, h) = export::contact_sheet(&tiles, tw, th);
    assert_eq!((w, h), (8 * tw + 9 * 6, 8 * th + 9 * 6));
    assert_eq!(rgb.len(), w * h * 3);
    // every tile is where the sheet says it is, pixel for pixel, and an empty cell stays dark
    let mut shown = 0;
    for (k, tile) in tiles.iter().enumerate() {
        let (x0, y0) = (6 + (k % 8) * (tw + 6), 6 + (k / 8) * (th + 6));
        let block: Vec<u8> = (0..th)
            .flat_map(|j| rgb[((y0 + j) * w + x0) * 3..((y0 + j) * w + x0 + tw) * 3].to_vec())
            .collect();
        match tile {
            Some(e) => {
                assert_eq!(block, julienne::colour::image(&e.recipe, tw, th, 3), "tile {}", k + 1);
                shown += 1;
            }
            None => assert!(block.iter().all(|&v| v == 12), "tile {} should be empty", k + 1),
        }
    }
    assert!(shown >= 16, "only {shown} tiles to check");
}

/// The wallpaper setter, asked what it would do: one osascript command naming the absolute path.
/// Nothing is run, the file need not exist, and a path that could break out of the quotes is refused.
#[test]
fn set_wallpaper_dry_run_only_talks() {
    let shown = export::set_wallpaper(Path::new("out/wallpapers/07-z3.png"), true).unwrap();
    let abs = std::path::absolute("out/wallpapers/07-z3.png").unwrap();
    assert_eq!(
        shown,
        format!(
            "osascript -e 'tell application \"System Events\" to tell every desktop to set picture to \"{}\"'",
            abs.display()
        )
    );
    assert!(export::set_wallpaper(Path::new("a\"b.png"), true).is_err());
    assert!(export::set_wallpaper(Path::new("a\\b.png"), true).is_err());
    // what is shown can be pasted into a shell, an apostrophe in the path included
    let shown = export::set_wallpaper(Path::new("/tmp/it's.png"), true).unwrap();
    assert!(shown.ends_with(r#"to "/tmp/it'\''s.png"'"#), "{shown}");

    // The desktop is locked in every process but the program's own, this one included, and a
    // call that is not a dry run is refused before anything else is looked at. The file named
    // here does not exist: were the lock to fail, the answer would be "does not exist", which is
    // still short of the desktop.
    assert!(export::DESKTOP_LOCKED.load(std::sync::atomic::Ordering::Relaxed), "locked from the start");
    let missing = Path::new("no-such-folder/no-such-picture.png");
    let refused = export::set_wallpaper(missing, false).unwrap_err();
    assert!(refused.contains("the desktop is locked"), "{refused}");
    // and it is refused again: the lock does not wear off
    let again = export::set_wallpaper(missing, false).unwrap_err();
    assert!(again.contains("the desktop is locked"), "{again}");
    assert!(export::set_wallpaper(missing, true).is_ok(), "a dry run is still allowed");
}

/// The strip of the note's favourites: six discs, a blank frame, and the author's own favourite
/// ranked below every blank.
#[test]
fn v0_strip_rows() {
    let (rgb, w, h, rows) = export::v0_strip(40, 26);
    assert_eq!(rgb.len(), w * h * 3);
    assert_eq!(rows.len(), 8);
    assert_eq!(rows.iter().take(6).map(|r| r.0).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
    assert_eq!(rows[0].1, [0.0, 0.0], "the first pick is the disc");
    let (blank, favourite) = (&rows[6], &rows[7]);
    assert_eq!((blank.2.fill, blank.2.score), (0.0, 1.0));
    assert_eq!(favourite.1, julienne::score::FAVOURITE);
    assert!(favourite.2.score < blank.2.score && favourite.0 > blank.0);
}

/// A tile's number is its number on the sheet, 1 to 64, in the file name, in the caption and in
/// the link: `julienne cull 7` and `07-z3.png` are about the same picture.
#[test]
fn files_and_captions_carry_the_number_on_the_sheet() {
    let mut tiles = small_archive().tiles();
    // two tiles: a cell's own best frame, and a stand-in that sits in a cell the hunt left empty
    let own = |k: &usize| tiles[*k].as_ref().is_some_and(|e| e.cell == *k);
    let borrowed = |k: &usize| tiles[*k].as_ref().is_some_and(|e| e.cell != *k);
    let (first, last) = ((0..64).find(own).unwrap(), (0..64).rfind(borrowed).unwrap());
    assert_ne!(first, last);
    let stems: Vec<String> = [first, last].map(|k| export::tile_stem(k, tiles[k].as_ref().unwrap())).to_vec();
    for (k, stem) in [first, last].into_iter().zip(&stems) {
        let slug = tiles[k].as_ref().unwrap().recipe.family.slug();
        assert_eq!(*stem, format!("{:02}-{slug}", k + 1));
    }
    let e = tiles[first].clone().unwrap();
    assert_eq!(export::tile_stem(6, &e), format!("07-{}", e.recipe.family.slug()));
    assert_eq!(julienne::recipe::Family::Poly { n: 3 }.slug(), "z3");
    // the page, with everything but those two tiles taken off the sheet
    for (k, t) in tiles.iter_mut().enumerate() {
        if k != first && k != last {
            *t = None;
        }
    }
    let html = export::gallery(&tiles).unwrap();
    assert_eq!(html.matches("<figure>").count(), 2);
    for (k, stem) in [first, last].into_iter().zip(&stems) {
        let n = k + 1;
        assert!(html.contains(&format!("<a href=\"wallpapers/{stem}.png\">")), "tile {n}: link");
        assert!(html.contains(&format!("alt=\"tile {n}: ")), "tile {n}: alt text");
        assert!(html.contains(&format!("<figcaption>{n:02} &middot; ")), "tile {n}: caption");
        // and the page says which of the two is the stand-in
        let figure = html.split("<figure>").find(|f| f.contains(&format!("alt=\"tile {n}: "))).unwrap();
        assert_eq!(figure.contains("stand-in for an empty cell"), k == last, "tile {n}: stand-in or not");
    }
}

/// The strip is the README's table: ranks 1 to 6, a blank frame at 388 (the first of the 1,256
/// that tie at exactly 1), the favourite at 1,672 of 1,681; and each tile is where the strip says.
#[test]
fn v0_strip_is_the_table_in_the_readme() {
    let (tw, th) = (40, 26);
    let (rgb, w, h, rows) = export::v0_strip(tw, th);
    assert_eq!((w, h), (8 * tw + 9 * 6, th + 2 * 6));
    assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 388, 1672]);
    for (k, row) in rows.iter().enumerate() {
        let want = julienne::colour::image(&Recipe::quadratic(row.1[0], row.1[1]), tw, th, 2);
        let x0 = 6 + k * (tw + 6);
        let block: Vec<u8> = (0..th).flat_map(|j| rgb[((6 + j) * w + x0) * 3..][..tw * 3].to_vec()).collect();
        assert!(block == want, "tile {} of the strip", k + 1);
    }
    // the margins are the sheet's dark ground
    assert!(rgb[..6 * w * 3].iter().chain(&rgb[(6 + th) * w * 3..]).all(|&v| v == 12));
}
