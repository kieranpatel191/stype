#!/usr/bin/env bash
set -euo pipefail

APP="${1:?usage: check-macos-app-launch-smoke.sh /path/to/Stype.app}"
SECONDS_TO_WAIT="${2:-3}"
EXECUTABLE="$APP/Contents/MacOS/Stype"
if [ ! -x "$EXECUTABLE" ]; then
  EXECUTABLE="$APP/Contents/MacOS/openless"
fi
if [ ! -x "$EXECUTABLE" ]; then
  echo "No executable found in $APP" >&2
  exit 1
fi

OUT="$(mktemp -t stype-launch-smoke.XXXXXX.out)"
ERR="$(mktemp -t stype-launch-smoke.XXXXXX.err)"
cleanup() {
  rm -f "$OUT" "$ERR"
}
trap cleanup EXIT

"$EXECUTABLE" >"$OUT" 2>"$ERR" &
pid=$!
sleep "$SECONDS_TO_WAIT"
if kill -0 "$pid" 2>/dev/null; then
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  exit 0
fi

status=0
wait "$pid" || status=$?
echo "App exited during launch smoke with status $status" >&2
if [ -s "$OUT" ]; then
  echo "--- stdout ---" >&2
  sed -n '1,120p' "$OUT" >&2
fi
if [ -s "$ERR" ]; then
  echo "--- stderr ---" >&2
  sed -n '1,160p' "$ERR" >&2
fi
exit 1
