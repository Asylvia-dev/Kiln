#!/usr/bin/env bash
# Builds Kiln. Windows' 260-character path limit breaks builds in deep folders, so build output
# goes to a short temp path. The GNU toolchain's own tools go on PATH. Dependencies are locked:
# a few crates are pinned to versions that ship import libraries (see docs/DECISIONS.md).
set -e
export PATH="$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${TEMP:-/tmp}/kiln-target}"
cd "$(dirname "$0")"
cmd="$1"; shift || true
case "$cmd" in
  build|run|test|check) cargo "$cmd" --locked "$@" ;;
  *) cargo "$cmd" "$@" ;;
esac
