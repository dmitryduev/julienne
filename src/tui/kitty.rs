//! The kitty graphics protocol, as far as the explorer needs it: put raw RGB in a rectangle of
//! cells, replace it, take it away. Written for Ghostty and kitty.
//!
//! Checked against the specification (sw.kovidgoyal.net/kitty/graphics-protocol), which is where
//! the rules paraphrased below come from, and against what Ghostty 1.4 does with them.

use ratatui::layout::Rect;

/// Under the text, so the crosshair and the frame round a tile are plain glyphs on top and need
/// no graphics of their own; and under cell backgrounds as well (a z-index below INT32_MIN/2 puts
/// a picture under any cell whose background is not the default). The explorer does
/// not lean on the second: kitty takes a background that happens to be the terminal's own colour
/// for none at all and lets the picture through. So nothing with a background is ever drawn over
/// a picture; the picture is taken away first.
const UNDER_EVERYTHING: i32 = i32::MIN / 2 - 1;

/// A chunk of payload may be at most 4096 bytes, and all but the last a multiple of 4: this is one.
const CHUNK: usize = 4096;

/// Show `rgb` (`w` x `h` pixels, 3 bytes each) over the cells of `at`. A picture sent with an `id`
/// that is already on screen replaces it (the old image and all its placements go), so each
/// picture keeps one id.
///
/// `w` to `h` should be what `at` is in pixels, as nearly as can be. Ghostty and kitty stretch a
/// picture over the cells it is given, where the specification would have it boxed to keep its
/// shape; a picture of the right shape looks the same either way.
///
/// The bytes must reach the terminal whole and in order: no other graphics command may come
/// between the chunks of one image, and the picture lands where the cursor is when the last chunk
/// arrives. Between the first piece
/// and the last the old picture is gone and the new one not there yet, so the bytes belong inside
/// a synchronized update.
pub fn image(out: &mut Vec<u8>, id: u32, rgb: &[u8], w: usize, h: usize, at: Rect) {
    // Ghostty wants exactly this many bytes; given any other number it shows nothing, and with
    // q=2 it says nothing either
    debug_assert_eq!(rgb.len(), w * h * 3, "a {w} x {h} picture of {} bytes", rgb.len());
    // the picture hangs from the cursor's cell, and C=1 leaves the cursor there
    out.extend(format!("\x1b[{};{}H", at.y + 1, at.x + 1).bytes());
    let payload = crate::export::base64(rgb).into_bytes();
    let mut chunks = payload.chunks(CHUNK).peekable();
    // only the first piece carries the keys. p=1: one placement per picture. Ghostty before 1.4
    // kept the placements of a picture that was sent again, and without an id of their own they
    // piled up, one for every frame.
    let mut keys =
        format!("a=T,f=24,s={w},v={h},i={id},p=1,c={},r={},C=1,z={UNDER_EVERYTHING},", at.width, at.height);
    while let Some(chunk) = chunks.next() {
        let more = chunks.peek().is_some() as u8;
        // q=2 on every piece (later chunks may carry only m and, if wanted, q):
        // an answer from the terminal would arrive as keys typed at the explorer
        out.extend(format!("\x1b_G{keys}q=2,m={more};").bytes());
        out.extend(chunk);
        out.extend(b"\x1b\\");
        keys.clear();
    }
}

/// Take the picture `id` off the screen and out of the terminal's memory.
pub fn delete(out: &mut Vec<u8>, id: u32) {
    out.extend(format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\").bytes());
}
