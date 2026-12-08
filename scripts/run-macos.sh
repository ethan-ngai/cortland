#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
    echo "This launcher requires macOS." >&2
    exit 1
fi

cd "$(dirname "$0")/.."
target_dir="$(cargo metadata --format-version 1 --no-deps | plutil -extract target_directory raw -o - -)"
if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
    target_dir="$target_dir/$CARGO_BUILD_TARGET"
fi

cargo build --release -p cortland-desktop

# Core Audio uses the bundle identifier for per-app spatial audio preferences.
bundle="$target_dir/release/Cortland.app"
executable="$bundle/Contents/MacOS/cortland-desktop"
binary="$target_dir/release/cortland-desktop"
metadata="apps/cortland-desktop/macos"
mkdir -p "$(dirname "$executable")"
cp "$metadata/Info.plist" "$bundle/Contents/Info.plist"
if [[ -f "$metadata/Cortland.icns" ]]; then
    mkdir -p "$bundle/Contents/Resources"
    cp "$metadata/Cortland.icns" "$bundle/Contents/Resources/Cortland.icns"
else
    rm -f "$bundle/Contents/Resources/Cortland.icns"
fi
if [[ ! -x "$executable" || "$binary" -nt "$executable" ]]; then
    # Replace the executable atomically in case a previous build is still running.
    staged="$(mktemp "$bundle/Contents/MacOS/.cortland.XXXXXX")"
    trap 'rm -f "$staged"' EXIT
    cp -p "$binary" "$staged"
    mv -f "$staged" "$executable"
    trap - EXIT
fi

exec "$executable" "$@"
