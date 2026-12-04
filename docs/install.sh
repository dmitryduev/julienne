#!/bin/sh
# What `curl -LsSf https://dmitryduev.github.io/<tool>/install.sh | sh` runs: it fetches the
# installer of the tool's latest release and runs it. Arguments (`sh -s -- --help`) and environment
# variables go through to that installer, and its exit status comes back.
# Everything is inside main, called on the last line and in braces, so a copy cut short on the way
# never runs half, or without its arguments.
main() {
    tool=julienne
    url=https://github.com/dmitryduev/$tool/releases/latest/download/$tool-installer.sh
    script=$(curl --proto '=https' --tlsv1.2 -fsSL "$url") || script=
    [ -n "$script" ] || { echo "$tool: could not download $url" >&2; exit 1; }
    printf '%s\n' "$script" | sh -s -- "$@"
}
{ main "$@"; }
