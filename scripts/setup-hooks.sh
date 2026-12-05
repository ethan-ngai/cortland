#!/usr/bin/env bash
set -euo pipefail

repo_root="$(git rev-parse --show-toplevel)"
chmod +x "$repo_root"/.githooks/*
git config core.hooksPath .githooks
echo "Configured git hooks from .githooks/"
