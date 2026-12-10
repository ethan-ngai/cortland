#!/usr/bin/env bash
set -euo pipefail

binary="$1"
shift

# Cargo also invokes the runner for test executables and standalone tools.
if [[ "${binary##*/}" != cortland-desktop ]]; then
    exec "$binary" "$@"
fi

# Core Audio uses the bundle identifier for per-app spatial audio preferences.
build_dir="$(cd "$(dirname "$binary")" && pwd -P)"
bundle="$build_dir/Cortland.app"
executable="$bundle/Contents/MacOS/cortland-desktop"
metadata="$(cd "$(dirname "$0")/../apps/cortland-desktop/macos" && pwd -P)"
frameworks="$bundle/Contents/Frameworks"
resources="$bundle/Contents/Resources"
registration=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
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

bundle_is_current() {
    [[ -f "$bundle/Contents/_CodeSignature/CodeResources" &&
       -f "$executable" && ! "$binary" -nt "$executable" &&
       -f "$frameworks/$bridge" && ! "$bridge_source" -nt "$frameworks/$bridge" ]] &&
        cmp -s "$metadata/Info.plist" "$bundle/Contents/Info.plist" &&
        cmp -s "$metadata/Cortland.icns" "$resources/Cortland.icns" &&
        cmp -s "$metadata/Assets.car" "$resources/Assets.car" &&
        /usr/bin/codesign --verify --strict "$bundle" 2>/dev/null
}

lock="$build_dir/.cortland-bundle.lock"
attempts=0
until /usr/bin/shlock -p "$$" -f "$lock"; do
    if (( attempts >= 100 )); then
        echo "Timed out waiting for the Cortland app bundle." >&2
        exit 1
    fi
    attempts=$((attempts + 1))
    sleep 0.1
done
stage=""
cleanup() {
    if [[ -n "$stage" ]]; then
        if [[ -d "$stage/Previous.app" && ! -e "$bundle" ]]; then
            mv "$stage/Previous.app" "$bundle"
        fi
        rm -rf "$stage"
    fi
    rm -f "$lock"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

if ! bundle_is_current; then
    stage="$(mktemp -d "$build_dir/.cortland-bundle.XXXXXX")"
    prepared="$stage/Cortland.app"
    mkdir -p "$prepared/Contents/"{MacOS,Frameworks,Resources}
    cp "$metadata/Info.plist" "$prepared/Contents/Info.plist"
    cp "$metadata/"{Cortland.icns,Assets.car} "$prepared/Contents/Resources/"
    cp "$bridge_source" "$prepared/Contents/Frameworks/$bridge"
    cp "$binary" "$prepared/Contents/MacOS/cortland-desktop"

    # Seal the icon resources under the same code identity macOS sees in Info.plist.
    /usr/bin/codesign --force --sign - "$prepared"
    /usr/bin/codesign --verify --strict "$prepared"
    if [[ -d "$bundle" ]]; then
        mv "$bundle" "$stage/Previous.app"
    fi
    mv "$prepared" "$bundle"
fi
"$registration" -f "$bundle"
cleanup
trap - EXIT HUP INT TERM

exec "$executable" "$@"
