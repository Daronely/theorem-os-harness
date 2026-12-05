#!/bin/sh
set -eu
version=0.2.130
destination=${1:?Usage: install-wasm-bindgen.sh BIN_DIRECTORY}
case "$(uname -m)" in
  x86_64) arch=x86_64; digest=9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f ;;
  aarch64) arch=aarch64; digest=99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d ;;
  *) printf '%s\n' 'Install wasm-bindgen 0.2.130 with Cargo on this architecture.' >&2; exit 1 ;;
esac
mkdir -p "$destination"
scratch=$(mktemp -d "$destination/.theoremos-wasm-bindgen.XXXXXX")
trap 'rm -rf "$scratch"' EXIT HUP INT TERM
asset=wasm-bindgen-$version-$arch-unknown-linux-musl
curl --fail --silent --show-error --location --retry 3 \
  "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$version/$asset.tar.gz" \
  --output "$scratch/tool.tar.gz"
printf '%s  %s\n' "$digest" "$scratch/tool.tar.gz" | sha256sum --check
tar -xzf "$scratch/tool.tar.gz" -C "$scratch" "$asset/wasm-bindgen"
install -m 0755 "$scratch/$asset/wasm-bindgen" "$destination/wasm-bindgen"
