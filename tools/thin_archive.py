#!/usr/bin/env python3
"""Cut a hunt's archive down to a test fixture: the best frame of two cells in three.

    python3 tools/thin_archive.py out/archive.json tests/snapshots/archive.json

Enough frames to fill the browser's grid, few enough to read in a diff, and every third cell
left empty so the tests see what an empty tile looks like. After regenerating, the browser
snapshots change: `UPDATE_SNAPSHOTS=1 cargo test --release --test tui`.
"""

import json
import sys


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    archive = json.load(open(sys.argv[1]))
    best = {}
    for e in archive["elites"]:
        if e["cell"] not in best or e["score"] > best[e["cell"]]["score"]:
            best[e["cell"]] = e
    archive["elites"] = [best[c] for c in sorted(best) if c % 3 != 2]
    text = json.dumps(archive, separators=(",", ":"))
    # one frame per line
    open(sys.argv[2], "w").write(text.replace('{"recipe"', '\n{"recipe"') + "\n")
    print(f"{len(archive['elites'])} frames, {len(text)} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
