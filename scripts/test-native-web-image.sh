#!/bin/sh
# Verify the installed listener and its packaged assets with an isolated data root.
set -eu

if [ "$#" -ne 1 ]; then
  printf '%s\n' 'Usage: sh scripts/test-native-web-image.sh IMAGE' >&2
  exit 2
fi

docker run --rm --pull=never --network=none --read-only --cap-drop=ALL \
  --security-opt=no-new-privileges --tmpfs /tmp:rw,noexec,nosuid,nodev,mode=1777 \
  --entrypoint /bin/sh "$1" -ec '
    for executable in bun bunx node nodejs npm npx; do
      if command -v "$executable"; then
        printf "Unexpected JavaScript runtime or launcher: %s\n" "$executable" >&2
        exit 1
      fi
    done
    test -x "$THEOREMOS_WEB_DOCKER_HOST"
    command -v docker >/dev/null

    export TMPDIR=/tmp THEOREMOS_WEB_DATA_ROOT=/tmp/test-data THEOREMOS_WEB_AUTH=none
    export THEOREMOS_WEB_PUBLIC_URL=http://127.0.0.1:8787
    theoremos-web &
    pid=$!
    trap "kill $pid 2>/dev/null || true; wait $pid" EXIT
    base=$THEOREMOS_WEB_PUBLIC_URL
    for attempt in 1 2 3 4 5 6 7 8 9 10; do
      if curl -fs "$base/healthz" > /tmp/health; then
        break
      fi
      kill -0 "$pid"
      sleep 1
    done
    grep -q "\"ok\":true" /tmp/health
    curl -fs "$base/login.html" > /tmp/login
    grep -qi "TheoremOS" /tmp/login
    curl -fs "$base/guide.html?lang=en" | grep -q "<h1>Guide</h1>"
    curl -fsI "$base/browser/workbench_bg.wasm" | grep -qi "^content-type: application/wasm"
    curl -fs "$base/terms.html?lang=en" | grep -q "<h1>Terms of Use</h1>"
    curl -fs "$base/privacy.html?lang=zh" | grep -q "<h1>隐私说明</h1>"
    curl -fs "$base/api/research/overview" | grep -q "\"projects\":\[\]"
    curl -fs -c /tmp/session "$base/api/session" | grep -q "\"sample\":{"
    curl -fs -b /tmp/session "$base/api/team-profiles" | grep -q "\"id\":\"D001\""
    curl -fs "$base/api/research/library/installed" | grep -q "\"catalogDigest\""
    curl -fs "$base/classics/archive.html" > /tmp/classics-zh
    curl -fs "$base/classics/en/archive.html" > /tmp/classics-en
    grep -q "经典题库" /tmp/classics-zh
    grep -q "Classic problems" /tmp/classics-en
    curl -fs "$base/classics/data/index.json" > /tmp/classics-index
    grep -q "theoremos.public-archive.v1" /tmp/classics-index
  '
