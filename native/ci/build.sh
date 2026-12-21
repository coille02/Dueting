#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test "$(uname -m)" = arm64
sw_vers
xcodebuild -version
rustup toolchain install stable --profile minimal --no-self-update
export RUSTUP_TOOLCHAIN=stable
rustc -V
unset CARGO_TARGET_DIR
mkdir -p out native/.cached-asr
asr=native/.cached-asr/dueting-asr
if [[ ! -x "$asr" || "$("$asr" --koasr-modes </dev/null 2>/dev/null || true)" != "clean verbatim" ]]; then
  if ! xcrun -sdk macosx metal -v || ! xcrun -f metallib; then
    xcodebuild -downloadComponent MetalToolchain
  fi
  xcrun -sdk macosx metal -v
  cargo build --locked --release --manifest-path native/asr/Cargo.toml
  cp native/asr/target/release/dueting-asr "$asr"
fi
lipo "$asr" -verify_arch arm64
otool -L "$asr"
if [[ ! -f native/Cargo.toml ]]; then
  shasum -a 256 "$asr" > out/ASR-preflight.txt
  exit 0
fi
bash native/ci/package.sh
