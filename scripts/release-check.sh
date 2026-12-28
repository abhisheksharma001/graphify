#!/usr/bin/env bash
# Is this tag a release of what is in the tree?
#
#     scripts/release-check.sh v0.1.0
#
# A release is built from a tag, and the binary reports the version in
# `engine/Cargo.toml`. If the two disagree, the archive is named for one version and
# answers `graphify version` with another. This refuses that before anything is built.
# It reads two files and writes nothing.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tag="${1:-}"

if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]]; then
  echo "release-check: '$tag' is not a release tag; expected vMAJOR.MINOR.PATCH" >&2
  exit 1
fi

# The first `version = "…"` in the manifest is the package's own; dependencies come later.
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/engine/Cargo.toml" | head -n 1)"
if [[ -z "$version" ]]; then
  echo "release-check: no version found in engine/Cargo.toml" >&2
  exit 1
fi

if [[ "$tag" != "v$version" ]]; then
  echo "release-check: tag $tag does not match engine/Cargo.toml, which says $version (expected v$version)" >&2
  exit 1
fi

# The lockfile carries the package's version too, and `cargo build --locked` fails on a
# mismatch — after the UI has been built and several minutes spent. Say so here instead.
locked="$(awk '/^name = "graphify"$/ { getline; print; exit }' "$root/engine/Cargo.lock" | sed -n 's/^version = "\(.*\)"$/\1/p')"
if [[ "$locked" != "$version" ]]; then
  echo "release-check: engine/Cargo.lock has graphify at '$locked', not $version; run cargo build once and commit the lockfile" >&2
  exit 1
fi

echo "$version"
