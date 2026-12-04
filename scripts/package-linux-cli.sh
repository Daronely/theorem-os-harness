#!/usr/bin/env bash
set -euo pipefail

if (( $# < 1 || $# > 2 )); then
  printf 'Usage: %s OUTPUT_DIRECTORY [RELEASE_BINARY_DIRECTORY]\n' "$0" >&2
  exit 2
fi

repo=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
output=$(realpath -m -- "$1")
binaries=$(realpath -- "${2:-$repo/target/release}")
target="$(uname -m)-linux-gnu"
if [[ $(uname -s) != Linux || $target != x86_64-linux-gnu ]]; then
  printf 'The CLI package currently targets x86_64 Linux with glibc.\n' >&2
  exit 1
fi

revision=$(git -C "$repo" rev-parse HEAD)
source="https://github.com/HuggingMath/theorem-os/tree/$revision"
build="${revision:0:12}"
if [[ -n $(git -C "$repo" status --porcelain) ]]; then
  build+=-dirty
  source="Local source changes on top of $source"
fi
name="theorem-os-$target-$build"
archive="$name.tar.gz"
mkdir -p -- "$output"
stage=$(mktemp -d "$output/.theorem-os-package.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
package="$stage/$name"
install -d -- "$package/bin"
install -m 0755 -- "$binaries/theorem-os" "$binaries/theorem-os-agent" "$package/bin/"
install -m 0644 -- "$repo/LICENSE" "$package/LICENSE"
install -m 0644 -- "$repo/docs/linux-cli.md" "$package/README.md"
printf '%s\n' "$source" > "$package/SOURCE"

tar -C "$stage" -czf "$stage/$archive" -- "$name"
(cd "$stage" && sha256sum -- "$archive" > "$archive.sha256")
mv -- "$stage/$archive" "$stage/$archive.sha256" "$output/"
printf '%s\n' "$output/$archive"
