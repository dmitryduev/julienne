#!/usr/bin/env python3
"""Run the explorer in a pseudo-terminal, resize it, press a few keys, and check that it leaves
cleanly.

    python3 tools/pty_smoke.py [--mute] [--pictures] target/release/julienne explore --dry-run --half-blocks

Exit status 0 means: the explorer took over the screen, drew the map, redrew it for a window of
another size, quit on `q` with status 0, and gave the screen back.

The desktop is not in play. The script runs the explorer with JULIENNE_LOCK_DESKTOP set, under
which it can only say what it would do, and with a PATH that holds nothing but tools/stand-in,
whose `osascript` changes nothing and leaves a mark in the file JULIENNE_STAND_IN_MARK names, if
it names one; a mark is a failure. And it presses `w` only when the command line has --dry-run:
then it answers `y` and requires the explorer to say that this was a dry run, which is how the
tests know that --dry-run reaches the explorer. (`w` writes a wallpaper: give the command a small
--size and a scratch folder with -o.)

The script is the terminal, too, as far as it has to be. Asked for the size of a cell in pixels
(`CSI 16 t`, which the explorer asks with --kitty and not otherwise), it answers 10 x 20, which
is not what the window's size divided by its cells gives. With --kitty the first picture must
then be the map with the pixels of 39 x 21 such cells, and after the resize the explorer must
have asked again.

With --pictures the script expects pictures although the command line does not say --kitty: the
environment it is run in must then say that the terminal can show them (TERM_PROGRAM=ghostty).

With --mute the script is a terminal that does not answer. The explorer must then make do with
the window's size divided by its cells, and must not ask a second time: waiting for an answer
takes in whatever is typed meanwhile.
"""

import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time

ENTER_SCREEN, LEAVE_SCREEN = b"\x1b[?1049h", b"\x1b[?1049l"
# the explorer ends every frame it writes with the end of a synchronized update
FRAME_END = b"\x1b[?2026l"
# the only folder on the explorer's PATH: its `osascript` changes nothing
STAND_IN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "stand-in")
CELL_SIZE_ASKED, CELL_SIZE = b"\x1b[16t", b"\x1b[6;20;10t"
# a hang guard for the whole run and nothing else: no step here waits on a clock
DEADLINE = 180.0


def printed(output: bytes) -> bytes:
    """What a stretch of the explorer's output writes on the screen as text: pictures and
    control sequences taken out."""
    output = re.sub(rb"\x1b_G[^\x1b]*\x1b\\", b"", output)
    return re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b" ", output)


def main() -> int:
    argv = sys.argv[1:]
    flags = set()
    while argv and argv[0] in ("--mute", "--pictures"):
        flags.add(argv.pop(0))
    if not argv:
        print(__doc__)
        return 2
    mute = "--mute" in flags
    kitty = "--kitty" in argv or "--pictures" in flags
    pid, fd = pty.fork()
    if pid == 0:
        # the child: an 80 x 24 terminal, 8 x 16 pixels a cell if one divides, and a locked desktop
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 640, 384))
        os.environ["JULIENNE_LOCK_DESKTOP"] = "1"
        os.environ["PATH"] = STAND_IN
        os.execv(argv[0], argv)

    seen = bytearray()
    hung_up = False
    asked = 0
    start = time.monotonic()

    def read_until(done) -> bool:
        """Take the explorer's output until done(), the end of it, or the deadline."""
        nonlocal seen, hung_up, asked
        while not done() and not hung_up and time.monotonic() - start < DEADLINE:
            if select.select([fd], [], [], 1.0)[0]:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:  # Linux says EIO where macOS says end of file
                    chunk = b""
                # a question may straddle two reads: look from a little before the new bytes
                before = len(seen) - len(CELL_SIZE_ASKED) + 1
                seen += chunk
                hung_up = not chunk
                # a terminal answers what it is asked, once for each time it is asked
                for _ in range(seen.count(CELL_SIZE_ASKED, max(before, 0))):
                    asked += 1
                    if not mute:
                        os.write(fd, CELL_SIZE)
        return done()

    def settled(since: int) -> bool:
        """Two frames have ended since position `since` of the output: see where it is used."""
        return read_until(lambda: seen.count(FRAME_END, since) >= 2)

    def fail(why: str) -> int:
        print(f"pty smoke: {why}; the last output was {bytes(seen[-200:])!r}")
        try:
            os.kill(pid, 9)
        except ProcessLookupError:
            pass
        return 1

    # keys typed before raw mode is on would wait for a newline that never comes
    if not read_until(lambda: ENTER_SCREEN in seen and b"parameter plane" in seen):
        return fail("the explorer never drew its first frame")
    # the window grows to 100 x 30 cells; the legend moves to row 30, where nothing was before
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 800, 480))
    if not read_until(lambda: b"\x1b[30;2H" in seen):
        return fail("the explorer did not redraw for the new size of the window")
    if kitty and not mute and not read_until(lambda: asked >= 2):
        return fail("the explorer did not ask for the size of a cell again after the resize")
    # Two things about typing after a resize, both seen as a test that hung.
    # The explorer can see the new size of the window while it draws, before word of the resize
    # has reached it; keys that then arrive together with that word stay unread until the next
    # key comes, and after the last key none does. So: two frames on from the redraw, the word
    # has been taken, and only then is anything typed.
    # And a terminal that answers is asked for the size of a cell after every resize; a key that
    # has been typed and not yet taken is read as part of the answer, and lost. So: the window is
    # not resized until the key before has visibly done its work.
    if not settled(seen.find(b"\x1b[30;2H")):
        return fail("no frame after the redraw for the new size of the window")
    # `w` writes a wallpaper and asks; `y` is a yes; and with --dry-run the answer must be a dry
    # run. A terminal is sent only the cells that changed, so the answer is read off a whole
    # redraw, which a window of another size brings.
    extra = 0
    if "--dry-run" in argv:
        mark = len(seen)
        os.write(fd, b"w")
        # the question, and the end of the frame that shows it
        if not read_until(lambda: seen.find(b"y/n", mark) >= 0 and FRAME_END in seen[seen.find(b"y/n", mark) :]):
            return fail("`w` did not ask about the desktop")
        mark = len(seen)
        os.write(fd, b"y")
        # the question goes and some answer comes: words are written where the question was
        if not read_until(lambda: re.search(rb"[A-Za-z]{3}", printed(bytes(seen[mark:])))):
            return fail("`y` was not taken: the question about the desktop is still there")
        answers = (b"dry run", b"is locked", b"desktop set")
        while True:
            extra += 1
            mark = len(seen)
            cols = 100 + extra
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, cols, 8 * cols, 480))
            if not read_until(lambda: any(a in seen[mark:] for a in answers + (b"y/n",))):
                return fail("no answer about the desktop after `y`")
            if kitty and not mute and not read_until(lambda: asked >= 2 + extra):
                return fail("the explorer did not ask for the size of a cell again after the resize")
            if any(a in seen[mark:] for a in answers):
                break
        said = seen.find(b"dry run", mark)
        if said < 0:
            return fail("a yes under --dry-run was not a dry run")
        if not settled(said):
            return fail("no frame after the answer about the desktop")
    # move c, cycle the palette and the family, open and close the help, switch focus, zoom,
    # fill the screen with the Julia set and come back, look into the archive and come back, quit
    keys = [b"l", b"l", b"k", b"p", b"f", b"?", b"?", b"\t", b"+", b"z", b"z", b"b", b"l", b"\x1b", b"q"]
    for key in keys:
        os.write(fd, key)
    # read to the very end: a process cannot finish exiting while its terminal holds output
    # that nobody has read, so stopping at the first sign of a clean exit would deadlock
    if not read_until(lambda: hung_up):
        return fail("the explorer did not exit")
    if LEAVE_SCREEN not in seen:
        return fail("the explorer did not give the screen back")
    # how often the terminal was asked: never without pictures; at the start and after every
    # resize if it answers; once and never again if it does not
    wanted = (1 if mute else 2 + extra) if kitty else 0
    if asked != wanted:
        return fail(f"the size of a cell was asked for {asked} times, not {wanted}")
    if kitty:
        cells = b"s=312,v=336" if mute else b"s=390,v=420"
        if b"\x1b_Ga=T,f=24," + cells + b",i=1," not in seen:
            return fail("the first picture is not made for the cells the terminal has")
        if seen.count(b"\x1b_Ga=d,d=I,") < 3:
            return fail("the pictures were not taken away on the way out")
        if b"\x1b[?25l" not in seen[: seen.index(b"\x1b_G")]:
            return fail("the cursor was not hidden before the first picture")
        # a picture is many escape sequences, and they come one after another with nothing between
        for piece in re.finditer(rb"\x1b_G[^;\x1b]*m=1;[^\x1b]*\x1b\\", seen):
            if not seen.startswith(b"\x1b_G", piece.end()):
                return fail("something was written between two pieces of a picture")
    _, status = os.waitpid(pid, 0)
    if status != 0:
        return fail(f"wait status {status}")
    mark = os.environ.get("JULIENNE_STAND_IN_MARK")
    if mark and os.path.exists(mark):
        return fail(f"osascript was started: {open(mark).read().strip()}")
    print("pty smoke: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
