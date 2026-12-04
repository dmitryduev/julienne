# What a recipe means, operation by operation

This page is the contract between a recipe and its integer iteration counts. `src/render.rs`
implements it in Rust; `tools/referee.py` implements it again in numpy, from this page and nothing
else, and `tests/numpy_referee.rs` requires the two to agree on every pixel. All arithmetic is IEEE
754 double precision, each operation rounded separately (no fused multiply-add), in the order written.

## Recipe

```json
{"family": {"kind": "poly", "n": 2}, "c": [-0.8, 0.156],
 "center": [0, 0], "height": 2.4, "angle": 0, "max_iter": 300,
 "palette": "saffron-smoke", "glow": 0.5}
```

`family.kind` is one of `poly` (`n`), `rational` (`n`, `m`), `newton` (`n`), `phoenix` (`p`, a
complex number as `[re, im]`). `c` is the complex parameter. `angle` (degrees), `palette` and `glow`
are optional and do not affect counts when `angle` is 0. `n` is 2 to 8, `m` is 1 to 8, `max_iter`
is 1 to 100000.

Every decimal number in a recipe means the double nearest to it (round to nearest, ties to even),
which is what Python's `float` and Rust's `str::parse` give.

## Pixel to plane

For an image `W` pixels wide and `H` high, pixel `(i, j)` (column `i` from the left, row `j` from
the top, both from 0) is sampled at its centre:

```
step = height / H
u = ((i + 0.5) - W * 0.5) * step
v = (H * 0.5 - (j + 0.5)) * step
x = center[0] + (u * ca - v * sa)
y = center[1] + (u * sa + v * ca)
```

with `(ca, sa) = (1, 0)` for `angle = 0` (and exactly `(0, 1)`, `(-1, 0)`, `(0, -1)` for 90, 180,
270, the angle being taken modulo 360 first; any other angle uses the platform's cos and sin and is
outside this contract). The starting
point is `z_0 = x + iy`.

## Complex operations

A complex number is a pair `(a, b)`.

```
mul((a, b), (c, d)) = (a*c - b*d, a*d + b*c)
div((a, b), (c, d)) = ((a*c + b*d) / q, (b*c - a*d) / q)   with q = c*c + d*d
pow(z, k)           = z for k = 1; mul(pow(z, k - 1), z) for k > 1
norm2((a, b))       = a*a + b*b
```

Addition, subtraction and multiplication by a real act on each part.

## Escape families

`n_iter` is the number of times the map was applied before the orbit was first seen outside the
escape radius 256:

```
for k in 0, 1, ..., max_iter - 1:
    if not (norm2(z_k) <= 65536): return k        # so NaN counts as escaped
    z_{k+1} = f(z_k)
return max_iter
```

* `poly`: `f(z) = mul(pow(z, n - 1), z) + c`
* `rational`: `f(z) = mul(pow(z, n - 1), z) + div(c, pow(z, m))`
* `phoenix`: `z_{k+1} = (mul(z_k, z_k) + c) + mul(p, z_{k-1})`, with `z_{-1} = 0`

## Newton

```
for k in 0, 1, ..., max_iter - 1:
    w    = pow(z_k, n - 1)
    step = mul(c, div(mul(w, z_k) - (1, 0), n * w))     # n * w scales both parts
    z_{k+1} = z_k - step
    if norm2(step) < 1e-12: return k + 1
return max_iter
```

A count equal to `max_iter` always means "never resolved", for Newton too: an orbit that would
settle on the very last step allowed is not told from one that never settles.

## What is not in the contract

The smooth count, the distance estimate and the colours use `ln`, `sqrt`, `atan2` and `powf`,
which differ in the last bit between C libraries. They are deterministic on one machine (tested)
and not promised across machines. The integer counts above are.
