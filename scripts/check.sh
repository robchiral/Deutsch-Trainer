#!/bin/sh
# Everything to run before a commit, in parallel: tests, clippy (warnings fail) and the SwiftUI build.
# Each job has its own build folder, so they neither wait for each other nor touch the app build.
set -u

cd "$(dirname "$0")/.."
. scripts/swift-sdk.sh
LOGS=$(mktemp -d)
trap 'rm -rf "$LOGS"' EXIT

cargo test --target-dir target/devin >"$LOGS/test" 2>&1 & TEST=$!
cargo clippy --all-targets --target-dir target/clippy -- -D warnings >"$LOGS/clippy" 2>&1 & CLIPPY=$!
swift build --package-path macos --scratch-path target/swift-check >"$LOGS/swift" 2>&1 & SWIFT=$!

FAILED=0
report() {
  if wait "$2"; then
    echo "ok      $1"
  else
    echo "FAILED  $1"
    tail -n 60 "$LOGS/$1"
    FAILED=1
  fi
}
report test "$TEST"
report clippy "$CLIPPY"
report swift "$SWIFT"
grep -h "^test result" "$LOGS/test"
exit $FAILED
