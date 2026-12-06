#!/bin/sh
set -eu

# The fixed comparator omits LEAN_NUM_THREADS from its Landrun allowlist.
# Set it only for Lake builds, leaving the exporter and kernels alone.
stage=options
for arg do
    case "$stage:$arg" in
        options:--) stage=command ;;
        command:lake) stage=lake ;;
        lake:build) set -- --env "LEAN_NUM_THREADS=$THEOREMOS_BUILD_THREADS" "$@"; break ;;
        command:*|lake:*) break ;;
    esac
done
exec /toolchains/elan/bin/landrun "$@"
