#!/usr/bin/env bash
set -euo pipefail

if (( $# != 2 )); then
  printf 'Usage: %s OUTPUT_DIRECTORY BACKEND_BUILD_DIRECTORY\n' "$0" >&2
  exit 2
fi

config=$(cd -- "$(dirname -- "$0")/codex-backend" && pwd -P)
output=$(realpath -m -- "$1")
build=$(realpath -- "$2")
target="$(uname -m)-linux-gnu"
if [[ $(uname -s) != Linux || $target != x86_64-linux-gnu ]]; then
  printf 'The Codex backend package targets x86_64 Linux with glibc.\n' >&2
  exit 1
fi

mkdir -p -- "$output"
stage=$(mktemp -d "$output/.theoremos-codex-backend.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
install -d -- "$stage/package/bin"
install -m 0755 -- "$build/bin/codex" "$build/bin/codex-code-mode-host" "$stage/package/bin/"
install -m 0644 -- "$config/LICENSE.codex" "$config/NOTICE.codex" \
  "$config/upstream.json" "$config/agent-control.patch" "$config/derived-lock.patch" "$stage/package/"

# Verify the staged bytes against the build record before publishing the archive.
build_id=$(/usr/bin/python3 - "$build/backend-build.json" "$stage/package" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

manifest = json.loads(Path(sys.argv[1]).read_text())
package = Path(sys.argv[2])
pin = json.loads((package / "upstream.json").read_text())

def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()

checks = {
    "schema": "theoremos.codex-backend-build.v1",
    "upstream": pin,
    "sourceRevision": pin["revision"],
    "cargoLockSha256": pin["derivedCargoLockSha256"],
    "lockPatchSha256": pin["lockPatchSha256"],
    "patchSha256": digest(package / pin["patch"]),
    "executableSha256": digest(package / "bin/codex"),
    "codeModeHostSha256": digest(package / "bin/codex-code-mode-host"),
}
for field, expected in checks.items():
    if manifest.get(field) != expected:
        raise SystemExit(f"Codex backend build record does not match {field}.")
if digest(package / pin["lockPatch"]) != pin["lockPatchSha256"]:
    raise SystemExit("Codex backend lock patch does not match the pinned checksum.")

record = {**checks, "builtAt": manifest["builtAt"], "rustc": manifest["rustc"],
          "cargo": manifest["cargo"], "sourcePatchSha256": manifest["sourcePatchSha256"],
          "submodulePinsSha256": manifest["submodulePinsSha256"],
          "executable": "bin/codex", "codeModeHost": "bin/codex-code-mode-host"}
(package / "backend-build.json").write_text(json.dumps(record, indent=2) + "\n")
print(f'{pin["tag"].removeprefix("rust-")}-{checks["patchSha256"][:12]}')
PY
)
name="theoremos-codex-backend-$target-$build_id"
archive="$name.tar.gz"
mv -- "$stage/package" "$stage/$name"
tar -C "$stage" -I 'gzip -1' -cf "$stage/$archive" -- "$name"
(cd "$stage" && sha256sum -- "$archive" > "$archive.sha256")
mv -- "$stage/$archive" "$stage/$archive.sha256" "$output/"
printf '%s\n' "$output/$archive"
