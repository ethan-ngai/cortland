#!/usr/bin/env bash
# Build a macOS host from the pinned Native Core sources and the Rust bridges.
# Keep it separate from the user's installed runtime and subscriber profiles.
set -euo pipefail
if [[ "$(uname -sm)" != "Darwin arm64" || $# -lt 1 || $# -gt 2 ]]; then
    echo "Usage on Apple Silicon: $0 <native-core-v0.2.0-source-dir> [debug|release]" >&2
    exit 2
fi
source_dir="$(cd "$1" && pwd -P)"
revision=f732912783bce13e49a4521af73cbe18356972ff
if [[ "$(git -C "$source_dir" rev-parse HEAD)" != "$revision" ]]; then
    echo "The macOS bridge expects apple-music-native-core v0.2.0." >&2
    exit 1
fi
cd "$(dirname "$0")/.."
profile="${2:-debug}"
case "$profile" in
    debug) cargo_profile=dev; config=Debug ;;
    release) cargo_profile=release; config=Release ;;
    *) echo "Choose debug or release." >&2; exit 2 ;;
esac
python3 "$source_dir/native/macos/bootstrap.py" --sources-only
target_dir="$(cargo metadata --locked --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
out="$target_dir/$profile"
build="$out/macos-runtime"
cargo build --locked -p cortland-macos-runtime --profile "$cargo_profile"
cmake -S crates/cortland-macos-runtime -B "$build" \
    -DCMAKE_BUILD_TYPE="$config" -DNATIVE_CORE="$source_dir" \
    -DCORTLAND_BRIDGE="$out/libcortland_macos_runtime.a"
cmake --build "$build" --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-6}" --config "$config"
ctest --test-dir "$build" -C "$config" --output-on-failure
stage="$(mktemp "$out/.cortland-macos-helper.XXXXXX")"
trap 'rm -f "$stage"' EXIT
cp "$build/native-helper" "$stage"
chmod 755 "$stage"
codesign --force --sign - --identifier com.cortland.native-helper "$stage"
codesign --verify --strict "$stage"
core="${CORTLAND_NATIVE_CORE_DIR:-$HOME/Library/Application Support/Cortland/NativeCore}"
if [[ -f "$core/runtime/wrapper-main" ]]; then
    crates/cortland-macos-runtime/smoke.sh "$stage" "$core/runtime"
fi
mv -f "$stage" "$out/cortland-macos-helper"
