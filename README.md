# julienne

Julia sets, cut fine. It renders them, hunts for good ones, files what it finds in an archive of 64
kinds, presses wallpapers, and has a terminal explorer in which the Mandelbrot set is a map and the
Julia set under your cursor redraws as you move.

![The archive of one hunt: 64 frames, a family per row](docs/img/sheet.jpg)

*One run of `julienne hunt`: 100,000 frames looked at in two and a half minutes on a laptop, the
best of each kind kept. Rows are families (z² + c at the top, then z³ to z⁶, a rational family,
Newton's method, phoenix); columns run from smoother sets to rougher ones (a kind the hunt found
nothing for shows a stand-in from its row). Nobody picked these by hand, which you can probably
tell from some of them.*

In October 2022 I wrote myself a note: parametrise some simple functions, run sweeps, optimise for
beauty; define beauty as the number of positive pixels plus the symmetries in the image. This is
that note, four years late, with the unflattering discovery about my definition of beauty left in.

What you get:

- **A hunt.** Parameters from the edge of each family's connectedness locus, cameras that frame
  the whole set or hang a crop off it, and a score. The archive keeps up to three of each of 64
  kinds (the run above found 62 of them), never the same picture twice (mirror images included)
  and never two pictures of one set. It is a function of its seed: same seed, same archive.
- **Wallpapers.** 3456 x 2234 unless you say otherwise; 5120 x 2880 with four samples per pixel
  takes 0.6 s for a polynomial set and 4.1 s for the slowest frame in the archive. Eight
  palettes that start dark and stop short of white, because the picture is going to sit behind a
  terminal. Every picture is a JSON recipe of a couple of hundred bytes, and the recipe renders to
  the same bytes every time.
- **An explorer.** Left, the parameter plane; right, the Julia set of the point under the cursor,
  live. Fly into any frame of the archive, change the palette, save the recipe, export the
  wallpaper. Half-blocks in any terminal; real pixels, at full resolution, in Ghostty and kitty.
- **Checked.** The renderer against theorems (502,652 pixels of a disc, none wrong), against a
  numpy implementation written from the spec alone (249,600 pixels, 0 disagreements), and against
  itself (the fast kernel and the plain one agree to the bit). The scores against shapes with
  known answers. [What is tested, and what is not](#how-i-know-it-is-right).
- **Beauty not checked.** There is no test for it. Five rounds of reviewers were asked instead,
  and they were AI agents; two of the three ended on "acceptable, not good" for the sheet above.
  That part is yours.

## What my score picks

![What the note's score likes best](docs/img/v0-strip.jpg)

*Left to right: the six frames my 2022 score likes best out of 1,681 whole views of z² + c; a blank
frame; and c = −0.8 + 0.156i, the one Julia set I am on record as liking (it is hard-coded in a
script of mine from 2023).*

| rank of 1,681 | c | positive pixels | symmetry | score |
|---|---|---|---|---|
| 1 | 0 | 0.3019 | 1.0000 | 1.3019 |
| 2 to 6 | ∓0.0625, ∓0.125, −0.1875 | 0.2955 to 0.3007 | 1.0000 | 1.2955 to 1.3007 |
| 388, shared by 1,256 frames | every blank frame | 0 | 1.0000 | 1.0000 |
| 1,672, were it one of them | −0.8 + 0.156i | 0.0222 | 0.9737 | 0.9959 |

Read literally, "positive pixels plus symmetries" is maximised by a disc, and not by accident:
every filled Julia set of z² + c has capacity 1, no set of capacity 1 has more area than the disc,
and the disc has every symmetry going. Three frames in four are blank, a blank frame is perfectly
symmetric, and so my favourite set comes 1,672nd, behind every one of them. (It gets there on 942
pixels that had not finished leaving after 300 iterations. Give it 3,000 and it ties with nothing
at all.)

So the score that does the hunting, v1, keeps both terms and puts them behind gates:

    v1 = gate x (fill + symmetry)

- **fill** is the share of pixels the picture lights: the ones the set passes through.
- **symmetry** is a third for each of left-right mirror, up-down mirror and half turn, counted
  only when it is really there, and not counted when the family hands it out for free (every
  z² + c is its own half turn; no credit for showing up).
- **gate** shuts on frames that are blank, round, mostly lake, mostly empty, sliced by their own
  border, too smooth (box dimension under 1.45) or too rough (over 1.80).

The gates do most of the work, which is the honest summary of the experiment: my two terms make
tie-breakers, and among crops not even that. [The formula in full, and what five rounds of review
did to it](docs/DETAILS.md#the-score).

## Install

    curl -LsSf https://dmitryduev.github.io/julienne/install.sh | sh

One program, `julienne`, lands in `~/.local/bin`: macOS or Linux, Intel or ARM, no Rust needed.
(If you have set `XDG_BIN_HOME` or `XDG_CONFIG_HOME`, read them for `~/.local/bin` and for the
receipt's `~/.config` below.) The address runs the installer of the latest release. A particular
release has its own:

    curl -LsSf https://github.com/dmitryduev/julienne/releases/download/v0.1.0/julienne-installer.sh | sh

What else the installer writes, all of it:

- `~/.config/julienne/julienne-receipt.json`, a note of what it installed and where.
- If `~/.local/bin` is already on your PATH, nothing more.
- If it is not, the installer puts it there the way uv's installer does, and shares the files
  with it: `~/.local/bin/env` and `env.fish` (written if they are not there), the line
  `. "$HOME/.local/bin/env"` in `.profile` and in whichever of `.bashrc`, `.bash_profile`,
  `.bash_login` and `.zshrc` (or `.zshenv`) you have, and `~/.config/fish/conf.d/julienne.env.fish`.
  With no `.profile` or no `.zshrc` it makes one. `JULIENNE_NO_MODIFY_PATH=1` in front of `sh`
  keeps it from doing any of this.

With Homebrew:

    brew install dmitryduev/tap/julienne

To update, `julienne update` (`julienne update --check` only looks). It replaces a copy that the
installer put there, with `curl` and `sh`, and leaves your PATH and your shell's files alone. Any
other copy it leaves alone and says so: Homebrew's is updated by `brew upgrade julienne`. This is
the only thing julienne ever asks of the network, and it asks only when you type it. Nothing
checks for updates on its own, and nothing else in the program can reach a network at all.

To uninstall, delete `~/.local/bin/julienne`, `~/.config/julienne` and, if it is there,
`~/.config/fish/conf.d/julienne.env.fish`. (Installed with `XDG_BIN_HOME` or `XDG_CONFIG_HOME`
set, the first two are under those instead; `install_prefix` in the receipt names the program's
folder.) Leave `~/.local/bin/env`, `env.fish` and the line `. "$HOME/.local/bin/env"` in your
shell start-up files: uv and every tool installed this way share them, and a start-up file that
reads a deleted `env` stops there.

With Homebrew, `brew uninstall julienne`.

From source, with Rust 1.92 or later:

    cargo install --locked --git https://github.com/dmitryduev/julienne

Developed on macOS, tested on Linux in CI. Putting a picture on the desktop is macOS only
(`set-wallpaper`, and `w` in the explorer); everything else is the same on both.

## Run

    julienne hunt              # 100,000 frames into out/archive.json, and out/sheet.png to look at
    julienne wallpapers        # out/wallpapers/*.png at 3456 x 2234 (half a gigabyte), and out/gallery.html
    julienne explore           # the explorer; b browses the archive

    julienne hunt --seed 7 --candidates 20000 -o out7     # another archive, sooner, somewhere else
    julienne render out/wallpapers/07-z2.json --size 5120x2880 -o big.png
    julienne render '{"family":{"kind":"poly","n":2},"c":[-0.8,0.156],"center":[0,0],"height":2.6,"max_iter":300}'
    julienne score out/wallpapers/07-z2.json       # the terms, and how far each gate is open
    julienne cull 12 40                            # throw tiles out by number; understudies move up
    julienne strip                                 # the experiment above
    julienne set-wallpaper 7 --dry-run             # print the command that would change the desktop
    julienne bench                                 # the numbers below, on your machine

`julienne set-wallpaper 7` without `--dry-run` renders tile 7 and runs that command (macOS; the
first time, macOS asks whether your terminal may control System Events). It sets the picture on
every display. There is no way back in it: it does not remember the picture you had, so note that
one first; System Settings > Wallpaper puts it back. It prints the same line with and without
`--dry-run`.

`render`, `wallpapers`, `strip` and `set-wallpaper` write over files of the same name without
asking, `julienne.png` in the current folder included. `hunt` is the one that refuses: an archive
may have been culled by hand.

A few of the frames, at a third of their size:

| | | |
|---|---|---|
| ![z^2 + c](docs/img/tile-08.jpg) | ![z^3 + c](docs/img/tile-15.jpg) | ![z^4 + c](docs/img/tile-24.jpg) |
| ![Newton's method for z^4 = 1](docs/img/tile-53.jpg) | ![Newton's method for z^6 = 1](docs/img/tile-55.jpg) | ![phoenix](docs/img/tile-63.jpg) |

Those six are tiles 8, 15, 24, 53, 55 and 63 of the sheet at the top, which both picture reviewers
of the last round kept. The same round wanted six tiles gone (10, 30, 34, 46, 50, 59: a bare
coastline over a lake, a second copy of a ring, a glowing orb dead centre, confetti). They are
still in the picture at the top, so that you see what the score lets through; `julienne cull 10 30
34 46 50 59` after the hunt above removes them, if your archive is the one pictured (it is on one
machine; across C libraries it may differ in places, see [Limits](#limits)).

## The explorer

![The explorer: the Mandelbrot set with a cursor, and the Julia set under it](docs/img/explorer.svg)

*`julienne explore`, as an SVG of the terminal cells in half-block mode, which is what any terminal
gets. The cursor is on c = −0.8 + 0.156i.*

| | |
|---|---|
| arrows, `h j k l`, or the mouse | move c on the map; the Julia set follows (Shift: bigger steps) |
| `Tab` | which panel `+` `-` and `W A S D` zoom and pan |
| `[` `]` | turn the Julia set |
| `z` | the Julia set alone, full screen |
| `f` `p` `i` | next family, palette, iteration budget (capitals go back) |
| `a`, space | send c round a loop (the circle of radius 0.7885 for z² + c), pause |
| `b` | the archive; `Enter` flies into a tile |
| `s` `e` | save the recipe, export the wallpaper |
| `w` | export, then ask before touching the desktop |
| `r` `?` `q` | both views home, help, quit |

![The explorer after flying into a frame of the archive: Newton's method for z^4 = 1](docs/img/explorer-tile.svg)

*`b`, pick a tile, `Enter`: the camera flies in and the map becomes that family's parameter plane.
Here, Newton's method for z⁴ = 1 with a relaxation of 0.319 − 0.376i.*

In Ghostty and kitty the explorer draws real pixels through the kitty graphics protocol without
being asked (`--half-blocks` brings the cells back, `--kitty` insists elsewhere). What moves is
drawn at once with up to 400,000 pixels a panel, and every pixel of the window follows from a
worker thread a moment later. The archive browser becomes a sheet of real thumbnails, and `z`
gives the Julia set the whole window but two rows of text: on a 3456 x 2234 screen that is very
nearly the wallpaper, before you export it.

## The maths is one line

    z = z*z + c

z and c are complex numbers. Pick a c, take every pixel as a starting z, and run that line over
and over. Either z shoots off to infinity or it does not. The pixels that stay make a shape, and
its outline is the Julia set for that c. The colours are how long the others took to leave. That
is every picture on this page. (The other families use a different line. Same idea.)

A different c gives a different shape, and there is a cheap way to tell which kind you will get:
start at z = 0. If it stays, the shape is in one piece. If it leaves, the shape is dust. The
Mandelbrot set is simply all the c for which it stays, which makes it a map of all the Julia
sets. That is the explorer: the map on the left, the Julia set under your cursor on the right.
The good ones sit near the edge of the map, so that is where the hunt looks.

What I like is how little goes in and how much comes out. And the same thing keeps turning up in
places that are not wallpapers:

- **Solving equations.** Newton's method is the standard way a computer finds the roots of an
  equation. Ask which starting guess ends up at which root and you get one of these pictures
  (the Newton row of the sheet). Arthur Cayley asked in 1879, sorted out the case of two roots,
  and gave up on three.
- **Chaos.** Slide c to the left along the real axis and the behaviour repeats every step, then
  every 2, then 4, then 8, each stage shorter than the last by a factor that settles at 4.669,
  and then it goes chaotic. The same 4.669 comes out of quite different equations. It was found
  in 1975 on a pocket calculator, and the same cascade was later seen in a small box of heated
  liquid helium.
- **A problem nobody has solved.** Whether the Mandelbrot set is "locally connected" has been
  open since the 1980s. It is a question about that one line of code.
- **Training neural networks.** Plot which settings make training settle down and which make it
  blow up, and the border between them is a fractal too
  ([the paper](https://arxiv.org/abs/2402.06184)). Same game: repeat a step, see if it runs away.

None of this is why I built it. I did it, as a now extinct internet species used to say, for the
lulz.

## How fast

On an Apple M4 Max (12 performance cores, 4 efficiency cores), `julienne bench --repeats 7`, the
fastest run of each:

| pixel-iterations per second | one thread | 16 threads |
|---|---|---|
| one orbit at a time | 484 million | 5.1 billion |
| eight in lockstep | 1,179 million | 11.0 billion |
| one at a time, with the derivative | 384 million | 4.2 billion |
| eight in lockstep, with the derivative | 974 million | 8.7 billion |

| | |
|---|---|
| 5120 x 2880, four samples per pixel | 0.60 s (the rabbit); 4.1 s (the slowest frame of the archive above, a Newton map, which has no fast kernel) |
| the hunt | 687 frames a second: 100,000 in two and a half minutes |
| the explorer, cursor moving, both panels redrawn every frame | 694 frames a second at 80 x 24 and 212 at 200 x 60 in half-blocks; 47 in pixels, 200 x 60 cells in a 3456 x 2234 window |

The first table is z² + c on Douady's rabbit at 1600 x 1034 with 1,000 iterations. "Eight in
lockstep" is the same arithmetic done on eight orbits at once so that the compiler can use vector
instructions; it gives the same bits, 2.4 to 2.5 times as fast on one thread. There is no GPU
path: Metal has no doubles, and the CPU is not what you will be waiting for.

When, and how busy the machine was: the tables are a run made shortly before 10:42 UTC on
2026-12-01, and its load was not written down. A second run at 13:58 UTC that day, started at a
one-minute load average of 2.9, came within 8% of every figure it prints (the furthest: 9.3
billion where the table says 8.7); [its output is kept](docs/bench-2026-12-01.txt). It does not print the 4.1 s: that one comes from the speed
test named below, which renders that frame, and was measured once.

## How I know it is right

`cargo test --release` runs 175 tests in a minute or two. It needs `uv` for the numpy referee,
and `uv` asks PyPI for numpy, on every run unless `UV_OFFLINE=1` tells it to use its cache. It
needs `python3` to run the explorer in a pseudo-terminal. Without `uv`, without `python3`, or
with PyPI out of reach, the one test that needs it is skipped, and still reported as ok. (That
is for a `uv` that already has a Python 3.10 or later: one that has none and cannot fetch one
fails the referee.) The ones that carry weight:

| what | how | result |
|---|---|---|
| For c = 0 the filled set is the unit disc | every pixel of a 1000 x 1000 frame against the disc, z^2 to z^6 | 502,652 pixels inside, none wrong; area π to 6 parts in a million |
| z^n + c turns into itself by 1/n | even n: the half turn, pixel by pixel; any n: 20,000 random points | even n bit-identical; otherwise at most 6 points of 20,000 disagree (z^6, rounding next to the set) |
| It mirrors when c^(n-1) is real | z^2 - 1.1 row against row, z^3 + 0.6i column against column | bit-identical |
| c = -2 is the segment from -2 to 2 | 4,001 points on it, 100,298 points at least 0.01 off it | none on it leaves in 2,000 iterations; every one off it leaves within 11 |
| The set is connected exactly when the critical orbit stays | count the pieces of {pixels that last k iterations} | one piece at every level for c = 0, -1, the rabbit, i; for c = 1, 0.3, 0.5 + 0.5i exactly 2^(k - n) pieces once k passes the count n at which the critical orbit left |
| The distance estimate | c = 0, where it is r ln r exactly and the true distance is r - 1 | r ln r to 6 parts in 10^8; within 4.9% of the truth inside a tenth of the circle |
| Rust against numpy | an implementation written from [the spec](docs/SPEC.md) alone, 15 recipes, every family | 249,600 pixels, 0 disagreements on the iteration count |
| The fast kernel against the plain one | every degree, with and without the derivative | 2,041,830 pixels, bit-identical |
| Colour | the painter against the palette table, with sRGB and OKLab written out a second time; a picture against its own samples, one of each family | every stop of every palette comes back within 0.51 of a level of 255; every byte within one level of the mean of its samples in linear light, and biased by less than 0.002 of a level |
| A recipe is a recipe | 20,000 recipes through JSON and back; one recipe twice, and on one thread | the same doubles; the same bytes |
| Rotation order | rosettes of 2 to 12 petals | each reads its own number |
| Box dimension | Koch curve, Sierpinski carpet, a line; the rabbit and the basilica against McMullen's values | 1.241 (1.262), 1.869 (1.893), 0.989 (1); 1.431 (1.3934), 1.246 (1.2683) |
| The hunt finds what is planted | a score with one peak, 8,192 candidates, median of five seeds | 0.0015 from the peak; blind proposals 0.105 |
| The hunt beats blind proposals | the real score, 2,048 candidates each, medians of five seeds | 50 cells filled against 20; summed best scores 8.71 against 1.79 |
| The archive | 4,096 candidates: 55 cells, 121 frames; and 1,000 made-up frames full of twins | every frame re-scores to what the archive says, sits inside every gate, and no two are the same picture or the same set; no filing ever lowers the sum of the cells' best scores |
| A whole view holds the whole set | 180 whole views of z^2, z^3, z^5 + c | none touches its own border |
| The explorer | the screen at 80 x 24, 120 x 40 and 200 x 60; the Julia panel against the renderer; the kitty byte stream parsed back; `w` | snapshots match; pixels equal; bytes decode to the picture; the desktop is touched only after `y` |
| The tests themselves | 105 bugs planted by the agent that wrote the tests, one line each and one at a time, and the suite run on each; then 41 more by three independent checkers | 104 of the 105 caught, and 33 of the 41. Seven of those eight now fail a test; the eighth, a row of `julienne bench` measuring the wrong kernel, is disclosed and not tested. A fourth and a fifth check, of the fixes, found gaps more each time; each is closed or stated since ([the story](docs/DETAILS.md#would-the-tests-notice)) |

Speed is measured, not tested in CI: `cargo test --release --test speed -- --ignored --nocapture`
holds the numbers above to within a quarter on the machine named, and prints them.

[The fine print](docs/DETAILS.md): what a recipe means operation by operation
([SPEC.md](docs/SPEC.md)), the score in full, how the hunt proposes and files, how the colour works.

## Prior art

- [rsfrac](https://github.com/SkwalExe/rsfrac) is a terminal fractal explorer in Rust with a GPU
  and arbitrary precision, neither of which julienne has. It explores by hand. julienne adds the
  hunt, the archive, the wallpaper press and the map linked to its Julia set. No code is shared:
  rsfrac is GPL-3.0, and julienne was written without opening its source.
- A map with a live Julia set is old: Fractint's space bar toggled between the two in 1989, and
  XaoS has a fast Julia preview under the mouse.
- Searching fractals for looks by evolution goes back at least to D. Ashlock and B. Jamieson,
  "Evolutionary computation to search Mandelbrot sets for aesthetic images", *Journal of Mathematics
  and the Arts* 1(3), 147-158 (2007). Their fitness was a mask of wanted behaviour drawn by a
  person, which is one way of admitting what this repository found out the hard way.
- My symmetry term is close to the one in E. den Heijer, "Evolving Art using Measures for Symmetry,
  Compositional Balance and Liveliness", IJCCI 2012.
- Keeping a diverse archive instead of one winner is quality-diversity search; for art, see
  J. McCormack and C. Cruz Gambardella, "Quality-diversity for aesthetic evolution", EvoMUSART 2022
  ([arXiv:2202.01961](https://arxiv.org/abs/2202.01961)).
- [FractalArt](https://hackage.haskell.org/package/FractalArt) generates a wallpaper and sets it.

## Limits

- **Beauty.** Stated above and worth repeating: the pictures were judged by AI reviewers reading
  contact sheets, five rounds, and by no human yet. In the last round the one choosing a wallpaper
  would keep 24 of the 64 outright and the critic 27. What they still hold against the score:
  among crops it has no opinion (23 tiles score within 0.002 of 0.200), so one motif, a thin
  dendrite, turns up eleven times; and a whole set of z^n + c is a small centred figure with a
  dark middle and a halo, whatever n is.
- **The explorer has not been seen in a terminal by whoever wrote it.** Its screens are tested as
  cells and its kitty output as bytes, checked against the protocol and against Ghostty's source;
  nobody has yet watched it move. The same goes for `set-wallpaper` without `--dry-run`: the
  command is tested, the desktop was never touched, and no test runs the program with the desktop
  unlocked. (What keeps the tests off it: the one function that starts `osascript` refuses under
  a lock, which is on in every process but the `julienne` program's own, and in that one too when
  `JULIENNE_LOCK_DESKTOP` is set, which is how the tests run it. The lock covers that function
  and no other route. So a test reads the source and fails if a fourth line starts a process (two
  of the three are `julienne update`'s, and name `curl` and `sh`), and the tests that come near a desktop
  find only a stand-in `osascript` on their `PATH`.)
- **A key typed in the instant the window is resized can wait for the next key.** When word of a
  resize and keys arrive together, the terminal library hands over the resize and leaves the keys
  unread until more input comes. A test found it by hanging; nothing is lost, only late.
- **Depth.** The rows of a 3456 x 2234 frame stop being different doubles below a frame height of
  5 x 10^-13; the explorer stops zooming at 10^-11. No perturbation, no arbitrary precision.
- **One archive per C library.** Iteration counts are the same on every machine; the hunt also
  uses `sin` and `atan2` to frame, so the same seed may file different frames on Linux and macOS.
- **Phoenix** is not a one-variable holomorphic map: its "critical orbit" and its distance
  estimate are conventions that draw sensible pictures, not theorems.
- **Speckle.** A frame of scattered single pixels gets through the gates at about half strength.
  The map that produced such frames is no longer proposed; nothing detects them.
- Written in one night by an AI coding agent (Claude) at my request, tests and all, which is why
  the page above is mostly about how it was checked.

## Licence

MIT. No one else's code, data files or fonts are built into the program, only the crates it
depends on, Rust's standard library and, in the two musl builds, musl libc: each is offered under
MIT or Apache-2.0 but foldhash, which is Zlib, and their notices are in their sources, not in the
release archives.
