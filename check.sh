#!/usr/bin/env bash
# Checks the project: format, warnings, tests, version and secrets. The tests use no real device or server.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
grep -qF "## [$version]" CHANGELOG.md || { echo "$version is missing from CHANGELOG.md"; exit 1; }
[[ -z $(git ls-files -- gateway.toml '*.env') ]] || { echo "Git has a settings file with passwords"; exit 1; }
cargo fmt --check
cargo clippy --quiet --locked --all-targets -- -D warnings
cargo test --quiet --locked
echo "All good."
