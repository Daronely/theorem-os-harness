#!/bin/sh
# Exercise the final worker image without external network or a provider key.
set -eu

if [ "$#" -ne 1 ]; then
  printf '%s\n' 'Usage: sh scripts/test-native-worker-image.sh IMAGE' >&2
  exit 2
fi
image=$1

run() {
  docker run --rm -i --pull=never --network=none --read-only --cap-drop=ALL \
    --security-opt=no-new-privileges \
    --tmpfs /tmp:rw,exec,nosuid,nodev,mode=1777 \
    --tmpfs /work:rw,nosuid,nodev,uid=10001,gid=10001,mode=0700 \
    --tmpfs /var/tmp:rw,exec,nosuid,nodev,uid=10001,gid=10001,mode=0700 \
    "$@"
}

run --entrypoint /bin/sh "$image" -ec '
  test "$(id -u)" = 10001
  for js in bun bunx node nodejs npm npx; do
    if command -v "$js"; then
      printf "Unexpected JavaScript runtime or launcher: %s\n" "$js" >&2
      exit 1
    fi
  done
  test "$(readlink -f "$(command -v theorem-os)")" = /opt/theorem-os/theorem-os
  lean --version
  lake --version
  for tool in bwrap cc curl git mksquashfs squashfuse fusermount3; do
    command -v "$tool" > /dev/null
  done
  test -s "$DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED"
  test -s "$DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SOURCE_SEED"
  catalog=/opt/theorem-os/resources/theorem-os-library/release/catalog.json
  test "$(readlink -f "$catalog")" = "$catalog"
  cmp /opt/theoremos-library/release/catalog.json "$catalog"
  git -C /opt/theoremos-mathlib/.lake/packages/mathlib rev-parse --verify HEAD
  "$THEOREMOS_CODEX_BACKEND_EXECUTABLE" --version
  test -x /opt/theoremos-codex-backend/codex-code-mode-host
'

printf '%s\n' 'theorem standardFixture : 1 + 1 = 2 := rfl' |
  run --workdir /tmp --entrypoint /usr/local/libexec/theoremos-web-check "$image" standard single
printf '%s\n' 'import Submission.Library.TheoremOS.Algebra.FiniteSums' \
  '#check TheoremOS.Algebra.FiniteSums.sum_forward_differences' |
  run --workdir /tmp --entrypoint /usr/local/libexec/theoremos-web-check "$image" mathlib single

# Malformed jobs deliberately exit 1 after producing a worker protocol message.
for mode in run-native formalize-native explain; do
  status=0
  response=$(printf '%s\n' '{}' | run "$image" standard "$mode") || status=$?
  test "$status" -eq 1
  case "$response" in
    *'"type":"error"'*|*'"type":"result"'*) ;;
    *) printf 'Unexpected %s response: %s\n' "$mode" "$response" >&2; exit 1 ;;
  esac
done
reject_compatibility() {
  status=0
  response=$(run "$image" standard "$@" 2>&1) || status=$?
  test "$status" -eq 2
  case "$response" in
    *'requires the Rust proof launcher'*) ;;
    *) printf 'Unexpected compatibility response: %s\n' "$response" >&2; exit 1 ;;
  esac
}

# The compatibility Docker supervisor can omit the mode argument.
reject_compatibility
reject_compatibility run
