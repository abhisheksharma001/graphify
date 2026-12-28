#!/usr/bin/env bash
# Pack one built engine binary into a release archive, with its checksum.
#
#     scripts/package.sh x86_64-unknown-linux-gnu
#
# Reads   engine/target/<target>/release/graphify   (or the file named by $GRAPHIFY_BIN)
# Writes  dist/graphify-<version>-<target>.tar.gz   and the same name with .sha256
#
# It builds nothing and uploads nothing. Two refusals:
#
# - No dashboard, no archive. The engine embeds `ui/dist` at compile time, and a binary
#   compiled without it builds and runs and serves a page saying the UI was never built.
#   So the binary must contain the name of the script the built dashboard loads — which
#   also means it was compiled against *this* `ui/dist`, not an older one.
# - No binary, no archive, and no leftovers: a failed run leaves nothing in `dist/`.
#
# The archive holds the engine and the README. It does not hold the Python brain, which
# is installed separately; charts, sync, import and rules do not need it.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
target="${1:-}"
if [[ -z "$target" ]]; then
  echo "package: usage: scripts/package.sh <target-triple>" >&2
  exit 1
fi

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/engine/Cargo.toml" | head -n 1)"
bin="${GRAPHIFY_BIN:-$root/engine/target/$target/release/graphify}"
index="$root/ui/dist/index.html"
out="${GRAPHIFY_DIST:-$root/dist}"
name="graphify-$version-$target"

if [[ ! -f "$bin" ]]; then
  echo "package: no binary at $bin; build it first (cargo build --release --locked --target $target)" >&2
  exit 1
fi
if [[ ! -f "$index" ]]; then
  echo "package: ui/dist/index.html is missing, so the binary was compiled without the dashboard; run pnpm build, then rebuild the engine" >&2
  exit 1
fi

# The one script the built page loads, e.g. /assets/index-BX3kq0vD.js. Vite names it by
# content hash, so finding that name inside the binary is finding this build of the UI.
asset="$(grep -o '/assets/[A-Za-z0-9._-]*\.js' "$index" | head -n 1 || true)"
if [[ -z "$asset" ]]; then
  echo "package: ui/dist/index.html names no /assets/*.js script, so it is not a built dashboard" >&2
  exit 1
fi
if ! grep -q -a -F "$asset" "$bin"; then
  echo "package: the binary does not contain $asset, so it was not compiled against this ui/dist; rebuild the engine after pnpm build" >&2
  exit 1
fi

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name"
cp "$bin" "$stage/$name/graphify"
chmod 755 "$stage/$name/graphify"
cp "$root/README.md" "$stage/$name/README.md"

# Written beside the destination and moved into place, so a run that dies half way does
# not leave an archive that looks finished.
mkdir -p "$out"
tar -C "$stage" -czf "$stage/$name.tar.gz" "$name"
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$stage" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
else
  (cd "$stage" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
fi
mv "$stage/$name.tar.gz" "$stage/$name.tar.gz.sha256" "$out/"

echo "$out/$name.tar.gz"
