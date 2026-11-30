#!/bin/sh
# Delegates to scripts/make-app.sh which builds, signs, and installs Deutsch Trainer.app to /Applications.
set -eu
exec "$(dirname "$0")/../scripts/make-app.sh" "$@"
