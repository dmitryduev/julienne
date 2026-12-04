//! A terminal buffer as an SVG: pictures of the explorer for places that have no terminal.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::fmt::Write;

/// What a terminal shows where a cell names no colour of its own.
const GROUND: &str = "#0b0a0f";
const INK: &str = "#d0d0d0";
/// A cell is 9 x 18 pixels, so a half-block is a 9 pixel square. The picture is in pixels, not
/// in cells scaled up: that would need a font size below one unit, which not every renderer takes.
const PX: f32 = 9.0;

fn hex(c: Color) -> Option<String> {
    match c {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    }
}

/// The half-block glyphs are drawn as the rectangles they are, the rest as monospace text.
fn is_block(symbol: &str) -> bool {
    matches!(symbol, "▀" | "▄" | "▌" | "▐")
}

fn rect(s: &mut String, x: f32, y: f32, w: f32, h: f32, fill: &str) {
    let _ = writeln!(
        s,
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\"/>",
        x * PX,
        y * PX,
        w * PX,
        h * PX
    );
}

/// Cells to SVG: grounds and half-blocks as rectangles, everything else as text.
pub fn svg(buf: &Buffer) -> String {
    let (cols, rows) = (buf.area.width, buf.area.height);
    let at = |x: u16, y: u16| &buf[(buf.area.x + x, buf.area.y + y)];
    let (w, h) = (cols as f32 * PX, rows as f32 * 2.0 * PX);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" \
         font-family=\"ui-monospace, 'SF Mono', Menlo, Consolas, monospace\" font-size=\"15\" \
         shape-rendering=\"crispEdges\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"{GROUND}\"/>\n"
    );
    // grounds and half-blocks, one pixel row at a time; a run of one colour is one rectangle
    for y in 0..rows * 2 {
        let colour = |x: u16| {
            let c = at(x, y / 2);
            match (c.symbol(), y % 2) {
                ("▀", 0) | ("▄", 1) => hex(c.fg),
                _ => hex(c.bg),
            }
        };
        let mut x = 0;
        while x < cols {
            let (x0, fill) = (x, colour(x));
            while x < cols && colour(x) == fill {
                x += 1;
            }
            if let Some(fill) = fill {
                rect(&mut s, x0 as f32, y as f32, (x - x0) as f32, 1.0, &fill);
            }
        }
    }
    for y in 0..rows {
        // the two upright half-blocks
        for x in 0..cols {
            let c = at(x, y);
            let left = match c.symbol() {
                "▌" => x as f32,
                "▐" => x as f32 + 0.5,
                _ => continue,
            };
            let fill = hex(c.fg);
            rect(&mut s, left, y as f32 * 2.0, 0.5, 2.0, fill.as_deref().unwrap_or(INK));
        }
        // text, a run of one style at a time; textLength pins a run to its cells whatever the font
        let style = |x: u16| {
            let c = at(x, y);
            (!is_block(c.symbol())).then(|| (hex(c.fg), c.modifier.contains(Modifier::BOLD)))
        };
        let mut x = 0;
        while x < cols {
            let (x0, st) = (x, style(x));
            while x < cols && style(x) == st {
                x += 1;
            }
            let Some((fg, bold)) = st else { continue };
            let run: String = (x0..x).map(|i| at(i, y).symbol()).collect();
            let text = run.trim_matches(' ');
            if text.is_empty() {
                continue;
            }
            // spaces are one byte each, so the bytes trimmed off the front are the cells skipped
            let lead = run.len() - run.trim_start_matches(' ').len();
            let _ = writeln!(
                s,
                "<text x=\"{}\" y=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\" fill=\"{}\"{} \
                 xml:space=\"preserve\">{}</text>",
                (x0 as usize + lead) as f32 * PX,
                (y as f32 * 2.0 + 1.5) * PX,
                text.chars().count() as f32 * PX,
                fg.as_deref().unwrap_or(INK),
                if bold { " font-weight=\"bold\"" } else { "" },
                text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
            );
        }
    }
    s.push_str("</svg>\n");
    s
}
