#!/usr/bin/env bash
# Stage the public proof kit and bind it to this checkout before compiling it.
set -euo pipefail

if [[ $# != 1 || -z ${1:-} ]]; then
  echo "Usage: bash examples/dimitrov/prepare.sh NEW_DIRECTORY" >&2
  exit 2
fi
repo=$(cd -- "$(dirname -- "$0")/../.." && pwd -P)
mkdir -- "$1"
cd -- "$1"

zip=theoremos-dimitrov-proof-kit-20261108.zip
release=https://github.com/HuggingMath/TheoremOS/releases/download/v0.1.0-preview.1
curl -fsSL "$release/$zip" -o "$zip"
printf '%s  %s\n' e9a5c76781d7806f7a0b71538bb11f6f0bf5455cbae32b47c9cb0ceb652e8526 "$zip" | sha256sum -c -
unzip -q "$zip"
cd theoremos-dimitrov-proof-kit
upstream=https://raw.githubusercontent.com/leanprover/lean-eval/38361be884302c7edce1908c4aef8296eb2cb27e
curl -fsSL "$upstream/generated/dimitrov/Challenge.lean" | cmp - Challenge.lean
for file in Submission.lean Submission/Helpers.lean lean-toolchain lakefile.toml lake-manifest.json verification.json; do
  cmp "$repo/accepted/dimitrov/$file" "$file"
done
python3 verify.py --check-files
printf 'Matched the upstream statement and archived proof. Prepared kit: %s\n' "$PWD"
