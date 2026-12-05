#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
profile=${1:-standard}
mode=${2:-run}
case "$mode" in
  run|run-native) ;;
  explain|formalize-native)
    # Language roles compile in their own sandboxes; their scratch and the shared package image need the disk volume.
    mkdir -p -m 0700 /var/tmp/explain-home /var/tmp/explain-tmp
    export HOME=/var/tmp/explain-home TMPDIR=/var/tmp/explain-tmp
    ;;
  *) exit 2 ;;
esac
case "$mode" in
  explain)
    cd "$root"
    set -- /usr/local/bin/theorem-os __web-explanation-worker
    ;;
  formalize-native)
    cd "$root"
    set -- /usr/local/bin/theorem-os __web-formalization-worker
    ;;
  run)
    if [ "${THEOREMOS_WORKER_NATIVE_ONLY:-}" = 1 ]; then
      printf '%s\n' 'This worker image requires the Rust proof launcher (run-native).' >&2
      exit 2
    fi
    native_sha=$(cat "$root/out/main/theoremos-process.sha256")
    set -- bun --define "__THEOREMOS_WORKER_PROCESS_SHA256__:\"$native_sha\"" "$root/apps/web/worker.ts"
    ;;
  run-native)
    cd "$root"
    mkdir -p -m 0700 "$HOME"
    export DEEPSCIENTIST_MATH_CODEX_EXECUTABLE="$THEOREMOS_CODEX_BACKEND_EXECUTABLE"
    set -- /usr/local/bin/theorem-os __web-proof-worker
    ;;
esac
case "$profile" in
  mathlib)
    # FUSE mounts need a capability scoped to this new user namespace only.
    exec bwrap --unshare-user --uid 0 --gid 0 --cap-add CAP_SYS_ADMIN --cap-add CAP_SETFCAP \
      --bind / / --dev-bind /dev /dev --proc /proc --die-with-parent \
      -- "$@"
    ;;
  standard) exec "$@" ;;
  *) exit 2 ;;
esac
