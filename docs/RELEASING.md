# Releasing

A release is a tag, and CI does the rest. How it is done is written once, for every tool that is
released this way: [the runbook in the tap](https://github.com/dmitryduev/homebrew-tap#releasing).
It covers the tag, release candidates, what to do once when a tool goes public, the five files
that are the same in every tool, why dist stays at 0.32.0, and how to rehearse.

What follows is what is julienne's own.

## What a release holds

`julienne-<target>.tar.gz` for each of six targets, with a `.sha256` beside it;
`julienne-installer.sh`; `julienne.rb`, the Homebrew formula; `sha256.sum`; and
`dist-manifest.json`, dist's own account of the release. Sixteen files (fifteen when
`dist-manifest.json` did not make it, which the runbook says has happened and harms nothing).

The checksums are inside the installer too, and it checks the archive it has downloaded against
them. On a machine without `sha256sum` it skips the check, says so, and installs all the same.

`docs/install.sh` is what the short address in the README serves. It is in no release: it fetches
the installer of whichever release is the latest when it runs.

## What is shipped

The `dist` profile in `Cargo.toml`: the release profile with thin LTO, and with no debug
information. (The release profile keeps line tables, for profiling a build of one's own.) Symbol
names stay in, so a backtrace in a bug report still names functions. The program is 2.7 to
3.2 MB, by target.

The compiler is whatever stable Rust the runner has; `rust-version` in `Cargo.toml` is the oldest
that will do.

## Before a tag

Three things in the README are written by hand and read by no test: the version in the address
of a particular release's installer, the number of tests, and the Rust version, which is
`rust-version` in `Cargo.toml` and the toolchain `ci.yml` installs. Check all three.
