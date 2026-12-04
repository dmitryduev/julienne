# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy"]
# ///
"""Independent referee for julienne: integer iteration counts, from docs/SPEC.md and nothing else.

Usage: uv run tools/referee.py <recipes.json> <W> <H>

Prints one JSON document: a list (one entry per recipe) of flat row-major lists of ints.

Real and imaginary parts are separate float64 arrays (never numpy complex, whose multiply may
fuse or reorder), and every arithmetic step is its own ufunc call: one correctly rounded IEEE
operation each, in the order the spec writes them.
"""

import json
import sys

import numpy as np

# Escaping orbits overflow to inf, inf - inf is NaN, and a rational map divides by zero at the
# origin. The spec counts NaN as escaped, so none of that is an error worth a warning.
np.seterr(all="ignore")

# (ca, sa) for the only angles inside the contract.
ANGLES = {0: (1.0, 0.0), 90: (0.0, 1.0), 180: (-1.0, 0.0), 270: (0.0, -1.0)}


def mul(a, b, c, d):
    return a * c - b * d, a * d + b * c


def div(a, b, c, d):
    q = c * c + d * d
    return (a * c + b * d) / q, (b * c - a * d) / q


def cpow(a, b, k):
    if k < 1:
        sys.exit(f"pow(z, {k}) is not defined by the spec (k must be >= 1)")
    pr, pi = a, b
    for _ in range(k - 1):
        pr, pi = mul(pr, pi, a, b)
    return pr, pi


def plane(recipe, W, H):
    """z_0 of every pixel, row-major, as (x, y)."""
    angle = recipe.get("angle", 0)
    if angle not in ANGLES:
        sys.exit(f"angle {angle} is outside the contract (0, 90, 180, 270 only)")
    ca, sa = ANGLES[angle]
    step = float(recipe["height"]) / H
    u = ((np.arange(W, dtype=np.float64) + 0.5) - W * 0.5) * step  # one per column
    v = ((H * 0.5 - (np.arange(H, dtype=np.float64) + 0.5)) * step)[:, None]  # one per row
    x = recipe["center"][0] + (u * ca - v * sa)
    y = recipe["center"][1] + (u * sa + v * ca)
    return x.ravel(), y.ravel()


def counts(recipe, W, H):
    fam, (cr, ci), max_iter = recipe["family"], recipe["c"], recipe["max_iter"]
    kind = fam["kind"]
    zr, zi = plane(recipe, W, H)
    out = np.full(zr.size, max_iter, dtype=np.int64)
    idx = np.arange(zr.size)  # pixels still iterating; z arrays are kept the same length

    if kind == "newton":
        n = fam["n"]
        for k in range(max_iter):
            wr, wi = cpow(zr, zi, n - 1)
            tr, ti = mul(wr, wi, zr, zi)
            # "- 1" subtracts the complex number (1, 0): the imaginary part is untouched.
            sr, si = mul(cr, ci, *div(tr - 1.0, ti, n * wr, n * wi))
            zr, zi = zr - sr, zi - si
            done = sr * sr + si * si < 1e-12
            out[idx[done]] = k + 1
            idx, zr, zi = idx[~done], zr[~done], zi[~done]
        return out

    pr, pi = np.zeros_like(zr), np.zeros_like(zi)  # z_{k-1}, read by phoenix only
    for k in range(max_iter):
        keep = zr * zr + zi * zi <= 65536.0  # False for NaN, so NaN escapes
        out[idx[~keep]] = k
        idx, zr, zi, pr, pi = idx[keep], zr[keep], zi[keep], pr[keep], pi[keep]
        if kind == "poly":
            ar, ai = mul(*cpow(zr, zi, fam["n"] - 1), zr, zi)
            nr, ni = ar + cr, ai + ci
        elif kind == "rational":
            ar, ai = mul(*cpow(zr, zi, fam["n"] - 1), zr, zi)
            br, bi = div(cr, ci, *cpow(zr, zi, fam["m"]))
            nr, ni = ar + br, ai + bi
        elif kind == "phoenix":
            ar, ai = mul(zr, zi, zr, zi)
            br, bi = mul(*fam["p"], pr, pi)
            nr, ni = (ar + cr) + br, (ai + ci) + bi
        else:
            sys.exit(f"unknown family kind {kind!r}")
        pr, pi, zr, zi = zr, zi, nr, ni
    return out


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    path, W, H = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    with open(path) as f:
        recipes = json.load(f)
    json.dump([counts(r, W, H).tolist() for r in recipes], sys.stdout)


if __name__ == "__main__":
    main()
