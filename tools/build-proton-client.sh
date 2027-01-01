#!/usr/bin/env bash
# Build the guest libraries used by Proton games.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${CARGO_TARGET_DIR:-target}"
cargo build --release --locked -p steamclient --lib \
    --target x86_64-pc-windows-gnu --target i686-pc-windows-gnu
mkdir -p "$out/release"
install -m644 "$out/x86_64-pc-windows-gnu/release/steamclient.dll" "$out/release/steamclient64.dll"
install -m644 "$out/i686-pc-windows-gnu/release/steamclient.dll" "$out/release/steamclient32.dll"
