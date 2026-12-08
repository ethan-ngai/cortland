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
frameworks="$bundle/Contents/Frameworks"
bridge=libcortland_spatial.dylib
bridge_source=""
while IFS= read -r rpath; do
    if [[ "$rpath" = /* && -f "$rpath/$bridge" ]]; then
        bridge_source="$rpath/$bridge"
        break
    fi
done < <(otool -l "$binary" | awk '
    $1 == "cmd" { rpath = ($2 == "LC_RPATH") }
    rpath && $1 == "path" {
        sub(/^[[:space:]]*path /, "")
        sub(/ \(offset [0-9]+\)$/, "")
        print
    }
')
if [[ -z "$bridge_source" ]]; then
    echo "Could not locate Cortland’s built macOS audio bridge." >&2
    exit 1
fi

install_bundle_file() {
    local source="$1" destination="$2" staged
    if [[ -f "$destination" && ! "$source" -nt "$destination" ]]; then
        return
    fi
    # Replace mapped files atomically in case a previous build is running.
    staged="$(mktemp "$(dirname "$destination")/.cortland.XXXXXX")"
    if ! cp -p "$source" "$staged" || ! mv -f "$staged" "$destination"; then
        rm -f "$staged"
        return 1
    fi
}

mkdir -p "$(dirname "$executable")" "$frameworks"
cp "$metadata/Info.plist" "$bundle/Contents/Info.plist"
if [[ -f "$metadata/Cortland.icns" ]]; then
    mkdir -p "$bundle/Contents/Resources"
    cp "$metadata/Cortland.icns" "$bundle/Contents/Resources/Cortland.icns"
else
    rm -f "$bundle/Contents/Resources/Cortland.icns"
fi
install_bundle_file "$bridge_source" "$frameworks/$bridge"
install_bundle_file "$binary" "$executable"

exec "$executable" "$@"
