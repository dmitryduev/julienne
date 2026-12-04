# The fine print

Everything the front page left out. Numbers here come from `cargo test --release` unless a line
says otherwise.

## The maps

| family | map | parameter | every member turns into itself by |
|---|---|---|---|
| `poly` | z -> z^n + c, n = 2..8 | c | 1/n of a turn |
| `rational` | z -> z^n + c/z^m | c | 1/(n+m) of a turn |
| `newton` | z -> z - c (z^n - 1)/(n z^(n-1)) | c, the relaxation; 1 is the plain method | 1/n of a turn |
| `phoenix` | z_{k+1} = z_k^2 + c + p z_{k-1} | c (and p) | nothing |

The hunt uses n = 2..6 for `poly`, five (n, m) pairs for `rational`, n = 3..6 for `newton`.

What a recipe means, down to the order of the multiplications, is [SPEC.md](SPEC.md). The integer
iteration counts are part of that contract and are the same on every machine with IEEE doubles.
The smooth counts, the distance estimate and the colours use `ln`, `sqrt`, `atan2` and `powf`, so
they are the same from run to run and from one thread to sixteen on one machine (tested), and not
promised between C libraries.

## The field

The renderer never produces colour. Per sample it gives:

* `n`: how many times the map was applied before the orbit left the disc of radius 256 (or, for
  Newton, before a step shorter than 1e-6). `max_iter` means never.
* `mu`: `n` made continuous, `n + 1 - log(log|z| / log 256) / log(degree)`.
* `de`: the distance to the Julia set estimated from the orbit and its derivative,
  `|z| log|z| / |dz/dz0|`. For c = 0 this is `|z0| log|z0|` exactly, which is how it is tested.
  Newton has none. For phoenix it is a heuristic: the map is not a one-variable holomorphic map and
  nobody promised the formula would mean anything there. It draws a sensible line.
* `aux`: for Newton, which root.

## The kernel

`poly` goes through a batched kernel: eight orbits advance together, each lane doing exactly the
scalar kernel's operations in the scalar kernel's order, and a lane that finishes takes the next
pixel at once. The compiler turns each line into two-wide NEON (or SSE2) instructions; there are
no intrinsics and no `unsafe`. The results are bit-identical to the one-orbit-at-a-time kernel
(`tests/kernel.rs`: every degree, with and without the derivative). The other
families run one orbit at a time; nobody has tried batching them.

There is no GPU path. Metal has no doubles, the CPU does a 5K frame in 0.6 s for a polynomial
family and in a few seconds for the others, and a "pixel-exact GPU against CPU" check would have
been a lie.

## The score

### v0, the note

`v0 = fill + symmetry`, where `fill` is the share of pixels in the filled set and `symmetry` is the
mean, over the three symmetries a rectangle has (left-right mirror, up-down mirror, half turn), of
the share of pixels that agree with their image. Read literally, on purpose.

Why it picks a disc, and would on any grid: the filled Julia set of z^2 + c has logarithmic
capacity 1 whatever c is (it is what the basin of infinity of a monic polynomial leaves), and among
compact sets of capacity 1 the disc has the largest area, pi (Polya's inequality: area <= pi x
capacity^2). So `fill` is largest at c = 0, where `symmetry` is at its ceiling too. The experiment
(`julienne strip`, 1,681 values of c) agrees and puts numbers on the rest: 1,256 frames are blank,
every blank frame scores exactly 1, and 38 frames with a set in them score less than that.

### v1

`v1 = gate * (fill + symmetry)`: the same two terms, meaning something a little different, behind
gates.

* **fill**: the share of *positive pixels*, read as the pixels the picture lights: those the
  Julia set passes through. (The distance estimate puts the set within 0.75 pixel of the pixel
  centre; or the pixel is on the edge of the filled set; or, for Newton, a neighbouring pixel
  settles on a different root.) v0 counted the filled set, which is what a 2023 script painted
  white. julienne paints the filled set dark, and a lake of ink is not what anybody means by
  positive.
* **symmetry**: thirds. One for the left-right mirror, one for the up-down mirror, one for the half
  turn, each counted only if the shape (the set and its inside) correlates with its image at 0.8
  or better, and then at the value of the correlation. A correlation of 0.6 is an accident, not a
  symmetry, and earns nothing. (The bar is a cliff by design: a frame at 0.7999 gets nothing for
  that mirror and a frame at 0.8001 gets 0.27.) The half turn is discounted by how much of it the
  family gives away: a family whose built-in rotation has even order hands it to any frame centred
  on the origin, so the credit is `min(1, distance of the frame centre from the origin / a quarter
  of the frame height)`, and 1 for families with no such gift.
* **gate**: the product of six gates, all but the first with linear ramps at the edges:

  | gate | open | closed |
  |---|---|---|
  | not round | rotation order is not 0 | the frame looks the same all the way round |
  | fill | 10% to 20% | below 6%, above 30% |
  | filled set (the lake) | up to 15% | above 25% |
  | box dimension of the set | 1.45 to 1.80 | below 1.35, above 1.90 |
  | calm share of the frame | 25% to 70% | below 15%, above 80% |
  | uncut: share of the set within 3 pixels of the border | up to 2% | above 10% |

The box dimension is counted on the set as drawn (boxes of 2, 4, ... pixels up to a quarter of
the short side, least-squares slope). It is an estimator: within 0.05 on curves of known dimension
that span the frame, low for a figure that takes a small part of it. At the scoring size it reads
1.43 for Douady's rabbit and 1.25 for the basilica, where McMullen computed 1.3934 and 1.2683.
A pixel is *calm* when the tone (below) changes by less than 1/25 of its range across two pixels.
*Rotation order* is the largest k from 2 to 12 such that, going round the centre of the (blurred)
frame, at least 80% of the angular power sits in harmonics k, 2k, 3k, ... (up to the 60th); 1 if
there is no such k; 0 if the frame has no angular structure at all (a disc). A frame with no set
in it is not that: the far field of z² + c has two lobes and reads 2, and the fill gate shuts it.

Frames are scored at 256 x 166, the shape of a 3456 x 2234 screen.

What the gates say about famous sets, seen whole: the basilica (c = -1) and the dendrite (c = i)
do not pass, at dimensions 1.25 and 1.24 they are too plain; Douady's rabbit scrapes through with
the gate a tenth open (it lights 6.5% of the frame, just over the floor); c = -0.8 + 0.156i passes
at 0.88 (it leaves 71% of the frame calm, a shade too much). These are the reviewers' gates, not
laws. A crop of any of them is another matter.

What the gates do not catch: scattered single-pixel speckle on an otherwise flat frame. A
synthetic frame of that kind gets through at about half strength (there is an ignored test that
says so; the uncut gate does the halving, by accident). On real frames the
speckle came from one map, z^2 + c/z near the edge of its locus, and the hunt no longer proposes
that map; no measure tried at 256 x 166 told speckle from fine stripes.

### How v1 got here

By looking. Five rounds, three reviewers each time (AI agents reading contact sheets with
different briefs: someone choosing a wallpaper, a critic of fractal art, a colour designer), and
no round by a human yet.

1. *Before any review, on the first sheets.* Fill allowed up to 60% gave black lakes; discs with a
   speckled inside slipped through the dimension gate (hence "not round").
2. *Round 1, on the first full run:* "the score ranks backwards". Nine of its ten highest scores
   were culls: lobed silhouettes, lakes, a disc of noise. Counting the filled set as positive paid
   for lakes, and partial mirror correlations paid for any centred lump. So fill became the lit
   pixels, symmetries had to be real to count, the lake got its own gate, the dimension floor
   went from 1.25 to 1.45 (nothing below 1.43 had been kept) and calm got a ceiling. The palettes
   were redrawn darker with narrower halos, and z^2 + c/z was dropped.
3. *Round 2:* 36 of 62 frames tied at v1 = 0.200, fill at its cap and no symmetry, so among crops
   the score had no opinion; frames sliced their own subject; one set turned up in three cells,
   whole, cropped and recoloured; silhouettes with a thin rim still bought their way in with
   symmetry; pale lace glared. So: the uncut gate, whose long ramp also ranks crops that light the
   same share; a fill floor of 10%; the lake down to 15%; one frame per set; palette tops with
   their own hues and a weaker spark.
4. *Round 3* was for culling, and culled ten tiles. Then the score's own tests found a defect in
   the rotation order (below); with it fixed the same seed filed a different archive (a hunt is
   chaotic: one frame filed elsewhere early on, and little is the same by the end), so the culls
   pointed at tiles that were no longer there.
5. *Round 4* did it again: nine tiles culled, the same verdict. Then an independent review of the
   code found that filing a frame could make the archive worse (a newcomer could evict the best
   frame of another cell while sitting third in its own: 120 of 1,844 filings of a 30,000-frame
   hunt lowered the sum the hunt is after, and 56 emptied a cell), and that whole views of z^3 + c
   could be cut by their own frame. With both fixed the same seed fills 62 cells where it had
   filled 56, and the sheet was new again.
6. *Round 5*, on the sheet in the README. The reviewer choosing a wallpaper would keep 24 of the
   64, put up with 26 and throw out 14; the critic 27, 24 and 13; both called the set
   "acceptable, not good". The colour reviewer found the sheet "about right for a dark desktop"
   and wanted one tile gone for its colour. Six tiles were thrown out by both picture reviewers:
   10, 30, 34, 46, 50, 59 (a bare coastline over a lake, a second copy of a ring, a glowing orb
   dead centre, confetti). What they still hold against the score: among crops it has no opinion
   (23 tiles within 0.002 of 0.200: fill at its cap, no symmetry, uncut), so one motif, a thin
   dendrite, turns up eleven times; a whole set of z^n + c is a small centred figure with a dark
   middle and a halo, whatever n is; and the duplicate rule knows parameters, not motifs. The
   first two are what "positive pixels plus symmetries" asks for.

Three defects in the score were found by its own tests, not by looking: the half-turn credit was
a step (a camera nudged 1.7 pixels off the origin collected the whole symmetry); the rotation
order first read smooth 9-fold patterns as 10-fold and then read any frame brighter on one side
as 12-fold, which filed 29% of the crops that passed the gates as symmetric; and it gave patterns
finer than the harmonics it looked at an order of the pixel grid's choosing.

## The hunt

One candidate is one frame: a family, a parameter, a camera. Proposals:

* **A parameter at the edge.** Draw c at random; keep it if its critical orbit escapes late (after
  12 iterations or more), or stays for all 600 while a neighbour 0.02 away escapes. For phoenix
  the "critical point" 0 is a convention. Newton's method has no such edge to speak of (relaxed,
  it converges slowly nearly everywhere, so "late" would mean "any"): its parameter is drawn from
  the disc of radius 0.8 about 1, inside which the roots attract, and left at that.
* **A camera.** Half the time the whole set: look at it small, find the drawn pixels, turn the
  camera along their principal axis, fit with a margin of 8% to 30%. Half the time a crop: pick a point of the
  drawn set, zoom 2x to 32x, put the point somewhere off-centre, turn the camera anywhere.
* **A mutation** (40% of proposals once the archive has something): nudge an archived frame's
  parameter, or its camera.

The archive has 64 cells: 8 families x 4 bins of box dimension (edges 1.52, 1.60, 1.68, near the
quartiles of what a hunt files) x {free-form, symmetric}. A frame is *symmetric* when its rotation
order is 2 or more or a mirror correlation is 0.8 or more. Each cell keeps its best three. No two
frames anywhere in the archive may be the same picture, or of the same set: a newcomer that
duplicates an archived frame gets in only by beating it, and then the old one leaves. And filing
never lowers the sum over cells of the best score in each: a newcomer that would evict the best
frame of another cell for less than it adds to its own is refused.

The sheet shows the best frame of each cell. Where the hunt left a cell empty, the sheet shows a
stand-in: the frame of the same family that looks least like anything already on the sheet, in
the palette of the seat. The gallery says which tiles are stand-ins.

*The same set* means the same family and parameters within 0.05 (for phoenix, both of them). A
whole set and a crop of it are different pictures to any hash, and the same thing to anyone
looking at a sheet.

*The same picture* means a hash distance below 0.38. The hash is two 16 x 10 grids laid over the
bounding box of the figure: mean tone, and share of filled set. The distance is one minus (what two
hashes share) / (what either has), minimised over the four ways a rectangle fits on itself.

A run is a function of its seed and its number of candidates. Candidate `i` draws from its own
generator (splitmix64, seeded from the run's seed and `i`); batches of 512 are scored in parallel
and filed in order. Same seed, same archive, on one machine with any number of threads (tested).
Across C libraries the archive may differ: framing uses `sin` and `atan2`.

## Colour

* The position along the gradient (the *tone*) is the histogram-equalised smooth count (the rank
  of `mu` among the escaping pixels of a pilot frame about 400 pixels wide), raised to the power
  2.5 so that the far field stays dark and the halo narrow.
* Gradients are smooth curves (monotone cubics) through five or six stops in OKLab. Lightness
  rises along each and stops short of white; each top has its own hue.
* The distance estimate draws the set: within 0.12% of the frame height of the set the colour
  moves up to 35% of the way towards the palette's `spark`. This is what keeps a filament narrower
  than a pixel from turning into dots.
* Points that never escape get the palette's `ink`, a shade off the far field, so the inside of a
  set reads as a body and not as a hole in the picture.
* Samples are averaged in linear light, 2 x 2 per pixel by default, then dithered by half a level
  with fixed noise before rounding to 8 bits. Without the dither a dark gradient bands.

Each of these lines is held by `tests/colour.rs`, which works the expected colours out from the
palette table with its own copy of sRGB and of OKLab, and never compares a picture with itself.

The score never sees any of this. Palettes are seated on the sheet by position: the four quiet
ones on the two smoother dimension bins, the four hot ones on the rougher two, where filaments
keep hot colours thin.

## Would the tests notice?

A suite that passes says little about the suite. So 105 bugs were planted, one line each and one
at a time (a derivative without its factor n, a palette read as BGR, the half turn left out of
the duplicate rule, `A` going right), and the tests were run on each.

The first 47 went into the renderer, the colour code, recipes, the score and the explorer's kitty
output, against the suite as it stood. 19 were caught. 8 were caught by nothing. 20 were caught
only by the explorer's snapshot digests, which are compared on the platform that wrote them and
nowhere else: on Linux, which is where CI runs, wallpapers twice as bright and palettes with red
and blue exchanged would have gone through green. (Judged on a Mac with the digests switched off
as Linux has them, not by a run on Linux.) `tests/colour.rs` and the last tests of `tests/render.rs` and
`tests/recipe.rs` were written for those 28. All 47 now fail a test that runs everywhere.

The other 58 went into the search, the export, the explorer and the command line, after tests had
been drafted for the gaps a reading of the code predicted. 50 were caught at once and 7 after the
tests written for them. One is not caught: the explorer's benchmark could stop redrawing the map on every
frame and nothing would say so, which means the README's frames per second for the explorer rest
on reading `tui::bench`, not on a test.

Two more were specified and could not be planted, the code they named having changed. And the
lines that carry the dry-run flag to `set_wallpaper` were left alone on purpose: the test that
would catch a bug there was the test that would then change the desktop of whoever ran it. (Every
one of these runs had a do-nothing `osascript` first on the PATH. It was never called.)

Then the repository went to three checkers who share no code with whoever wrote it, and they
planted 41 bugs of their own. 8 got through:

* culling a stand-in did nothing, and the gallery captioned stand-ins the wrong way round;
* the late-escape count, the zoom of a crop and the margin of a whole view could each be changed,
  and each changes what a seed files;
* `julienne strip` could print its columns in the wrong order and a row of `julienne bench` could
  measure the wrong kernel, because no test ran either command;
* and the one left alone above: with the dry-run flag dropped in the explorer every test passed,
  and the test run started `osascript` four times. (The checker had put a stub in its way.)

Seven of the eight now fail a test. The eighth is disclosed and not fixed: no test runs `julienne
bench`, so which kernel each printed row measures, the sample count of the 5K line and the divisor
of the hunt rate rest on reading that arm of `src/main.rs`.

The last one is closed where it starts. The desktop is locked: `export::DESKTOP_LOCKED` is on
from the start in every process, and under it `set_wallpaper` refuses everything but a dry run.
One line unlocks it, in the `main` of the `julienne` program, and not even that when
`JULIENNE_LOCK_DESKTOP` is in its environment, which is how the tests run the program. A dropped
flag is now a failed test and not a new wallpaper, so those lines could be planted after all:
four more bugs, two where the command line carries the flag and two in the lock itself. Each
fails a test. The stub on the PATH was started by none of them; the bug that makes the binary
ignore the lock started the one stub that its own test puts in the way, which is what that stub
is for.

A fourth checker then went at the lock with 12 bugs more, and at the other fixes, and found what
their first version had left open:

* The lock was a line that each test file had to remember. With that line deleted from one of
  them and the flag dropped in the explorer, the suite passed and `osascript` was started four
  times. The lock is now on by default and the tests have no such line to lose.
* Nothing held the hand-over of `--dry-run` from the command line to the explorer: with it
  inverted, every test passed. The test that runs the explorer in a pseudo-terminal now presses
  `w`, answers `y`, and requires the explorer to say that this was a dry run.
* The hunt's numbers were held as constants and not where they are used: a crop zoom of 64x
  written at the place of use passed. A test now reads the late-escape count, the zoom of a crop
  and the margin of a whole view off what the proposals hand back.

Each of these fails a test now. The second found a bug of the other kind on the way, in the
program and not in the tests: the new test hung, one run in two. The explorer can see a new
window size while it draws, before word of the resize reaches it, and keys that arrive together
with that word stay unread until the next key comes (crossterm hands over the resize and drops
the wake-up for the keys). The test now waits a frame before it types; the explorer is as it was,
and the README lists it under Limits.

A fifth check went at the lock as it then stood, with 15 edits one at a time. Nine failed a test
with nothing started. What the others showed:

* The lock is a check in `set_wallpaper` and covers no other route. One edit that made the
  explorer start the command itself passed all 163 tests and started `osascript` nine times.
  Two things answer it. A unit test reads the source and fails if a line it does not know could start
  a process; it is a unit test so that a plain `cargo test` runs it first, and stops there. And
  the tests that come near a desktop (the explorer's, the pseudo-terminal's, the command line's)
  run with a stand-in first on their `PATH`: `tools/stand-in/osascript` changes nothing and leaves
  a mark, and a mark fails the test. With that edit planted again, four tests fail, what was
  started is the stand-in, and the stub behind it on the `PATH` was not started.
* Nothing in the explorer's tests held that their own process was locked: an unlock in
  `App::new`, an unlock in the test helper, and a lock that holds only once each passed. The two
  tests that press `y` now look at the lock first, and the refused call is made twice.
* The unlock in `main` was held in one direction only. A lock for the value `1` alone passed; the
  test now runs with `1` and with the variable empty. Deleting the unlock still passes, and that
  is left so: no test runs the program with the desktop unlocked, because such a test would sit
  one `PATH` line from the real `osascript`. That the program can set a wallpaper at all rests
  on a checker's run by hand against a stub, which was started once. No test holds the dry run
  that `explore --svg` forces in `main` either: with it off every test passes, because a picture
  of the explorer drops `w` before the explorer sees it, so no test can be made to depend on it.
* Without `python3` the pseudo-terminal test skipped itself and passed, and it is the only test
  that holds the explorer's `--dry-run`. `JULIENNE_REQUIRE_PTY`, set in CI, makes that skip a
  failure. Nothing holds that its script presses `w`, though: with `if "--dry-run" in argv:` in
  `tools/pty_smoke.py` made `if False:`, all 175 tests pass. And the two phrases of uv's that the
  numpy referee takes for a skip are held by hand only.

What is still open is combinations. The fifth check had one of four edits (the test helper
unlocking, the flag dropped, both lines that lock the pseudo-terminal's explorer deleted) that
passed all 163 tests with nine calls. Planted again, it fails three tests, and what it starts is
the stand-in. None is known that passes now, or that gets past the stand-in; one that also took
the stand-in off the `PATH` would.

So "104 of 105" is a statement about 105 bugs chosen by whoever wrote the tests. Someone else's 41
found 8 more, a fourth check found 3 after that, a fifth found more again, and there is no reason
to think another list would find none.
