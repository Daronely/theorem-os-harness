#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
native_sha=$(cat "$root/out/main/theoremos-process.sha256")
case "${2:-run}" in
  run) script=apps/web/worker.ts ;;
  explain|formalize)
    # Language roles compile in their own sandboxes; their scratch and the shared package image need the disk volume.
    if [ "$2" = formalize ]; then script=apps/web/formalizationWorker.ts; else script=apps/web/explanationWorker.ts; fi
    mkdir -p -m 0700 /var/tmp/explain-home /var/tmp/explain-tmp
    export HOME=/var/tmp/explain-home TMPDIR=/var/tmp/explain-tmp
    ;;
  *) exit 2 ;;
esac
profile=${1:-standard}
case "${2:-run}" in
  explain|formalize)
    role_sum=$(sha256sum /usr/local/bin/theorem-os)
    role_pin="__THEOREMOS_ROLE_LAUNCHER__:{\"file\":\"/usr/local/bin/theorem-os\",\"sha256\":\"${role_sum%% *}\"}"
    set -- --define "$role_pin" "$root/$script"
    ;;
  *) set -- "$root/$script" ;;
esac
set -- bun --define "__THEOREMOS_WORKER_PROCESS_SHA256__:\"$native_sha\"" "$@"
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
