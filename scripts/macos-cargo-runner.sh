#!/usr/bin/env bash
set -euo pipefail

# CI and offline diagnostics can inspect the sealed app without registering
# a URL handler, installing to Applications or activating a desktop window.
package_only=0
if [[ "${1:-}" == --package-only ]]; then
    package_only=1
    shift
fi

binary="$1"
shift

# Cargo also invokes the runner for test executables and standalone tools.
if [[ "${binary##*/}" != cortland-desktop || "${1:-}" == --check-web-access ]]; then
    if (( package_only )); then exit 2; fi
    exec "$binary" "$@"
fi

# Core Audio uses the bundle identifier for per-app spatial audio preferences.
build_dir="$(cd "$(dirname "$binary")" && pwd -P)"
bundle_dir="$build_dir"
if (( ! package_only )) && [[ "${CORTLAND_INSTALL_MACOS_APP:-0}" == 1 ]]; then
    # Control Center's bundle-ID icon lookup expects an installed application.
    bundle_dir="$HOME/Applications"
    mkdir -p "$bundle_dir"
fi
bundle="$bundle_dir/Cortland.app"
executable="$bundle/Contents/MacOS/cortland-desktop"
metadata="$(cd "$(dirname "$0")/../apps/cortland-desktop/macos" && pwd -P)"
frameworks="$bundle/Contents/Frameworks"
resources="$bundle/Contents/Resources"
registration=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
bridge=libcortland_spatial.dylib
bridge_source=""
if otool -L "$binary" | grep -F "@rpath/$bridge " >/dev/null; then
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
fi

bridge_is_current() {
    if [[ -n "$bridge_source" ]]; then
        [[ -f "$frameworks/$bridge" && ! "$bridge_source" -nt "$frameworks/$bridge" ]]
    else
        [[ ! -e "$frameworks/$bridge" ]]
    fi
}

# Build input only. Never copy the installation root or any account state.
core="${CORTLAND_NATIVE_CORE_DIR:-$HOME/Library/Application Support/Cortland/NativeCore}"
helper="$bundle/Contents/Helpers/native-helper"
runtime="$resources/AppleMusic"
embed=0
sections="$(otool -l "$binary")"
if [[ "$sections" == *"sectname __cort_isolated"* ||
      "${CORTLAND_BUNDLE_NATIVE_CORE:-1}" == 0 || "${1:-}" == --token-session ]]; then
    # Verification builds must stay independent of local installations.
    embed=0
elif [[ -e "$core" || -n "${CORTLAND_NATIVE_CORE_DIR:-}" ]]; then
    if [[ ! -x "$core/native-helper" || ! -f "$core/runtime/wrapper-main" ||
          ! -f "$core/runtime/libandroidappmusic.so" ]]; then
        echo "Incomplete Native Core installation at $core" >&2
        exit 1
    fi
    payload=("$core/runtime/wrapper-main" "$core/runtime/"*.so)
    embed=1
fi

runtime_is_current() {
    if (( embed )); then
        local file
        local installed=("$runtime/"*)
        [[ ${#installed[@]} == ${#payload[@]} ]] && cmp -s "$core/native-helper" "$helper" || return 1
        for file in "${payload[@]}"; do
            cmp -s "$file" "$runtime/${file##*/}" || return 1
        done
    else
        [[ ! -e "$helper" && ! -e "$runtime" ]]
    fi
}

bundle_is_current() {
    runtime_is_current &&
    [[ -f "$bundle/Contents/_CodeSignature/CodeResources" &&
       -f "$executable" && ! "$binary" -nt "$executable" ]] &&
        bridge_is_current &&
        cmp -s "$metadata/Info.plist" "$bundle/Contents/Info.plist" &&
        cmp -s "$metadata/Cortland.icns" "$resources/Cortland.icns" &&
        cmp -s "$metadata/Assets.car" "$resources/Assets.car" &&
        /usr/bin/codesign --verify --strict "$bundle" 2>/dev/null
}

lock="$bundle_dir/.cortland-bundle.lock"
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

if [[ "$bundle_dir" != "$build_dir" && ( -e "$bundle" || -L "$bundle" ) ]]; then
    existing_id="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' \
        "$bundle/Contents/Info.plist" 2>/dev/null || true)"
    expected_id="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$metadata/Info.plist")"
    if [[ "$existing_id" != "$expected_id" || -L "$bundle" ]]; then
        echo "Cortland cannot install over $bundle." >&2
        exit 1
    fi
fi
if ! bundle_is_current; then
    stage="$(mktemp -d "$bundle_dir/.cortland-bundle.XXXXXX")"
    prepared="$stage/Cortland.app"
    mkdir -p "$prepared/Contents/"{MacOS,Frameworks,Resources}
    cp "$metadata/Info.plist" "$prepared/Contents/Info.plist"
    cp "$metadata/"{Cortland.icns,Assets.car} "$prepared/Contents/Resources/"
    if [[ -n "$bridge_source" ]]; then
        cp "$bridge_source" "$prepared/Contents/Frameworks/$bridge"
    fi
    cp "$binary" "$prepared/Contents/MacOS/cortland-desktop"

    if (( embed )); then
        mkdir -p "$prepared/Contents/Helpers"
        cp "$core/native-helper" "$prepared/Contents/Helpers/native-helper"
        mkdir -p "$prepared/Contents/Resources/AppleMusic"
        cp "${payload[@]}" "$prepared/Contents/Resources/AppleMusic/"
    fi

    # Seal the icon resources under the same code identity macOS sees in Info.plist.
    /usr/bin/codesign --force --sign - "$prepared"
    /usr/bin/codesign --verify --strict "$prepared"
    if [[ -d "$bundle" ]]; then
        mv "$bundle" "$stage/Previous.app"
    fi
    mv "$prepared" "$bundle"
fi
if (( package_only )); then
    printf '%s\n' "$executable"
    exit 0
fi
"$registration" -f "$bundle"
cleanup
trap - EXIT HUP INT TERM

exec "$executable" "$@"
