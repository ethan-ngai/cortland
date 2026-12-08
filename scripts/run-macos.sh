#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
    echo "This launcher requires macOS." >&2
    exit 1
fi

cd "$(dirname "$0")/.."
exec cargo run --release -p cortland-desktop -- "$@"
