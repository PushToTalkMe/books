#!/bin/sh
# Folio: installs every tool the app and its build need, each in its latest version, and writes .env (macOS, Linux).
#   ./install.sh                 everything: build, android, kindle
#   ./install.sh android         only the JDK, Android SDK, NDK and Rust's Android targets
#   ./install.sh --check         only report what is there
# Arguments go to scripts/install.mjs.
set -e
cd "$(dirname "$0")"
if ! command -v node >/dev/null 2>&1; then
  echo "Node.js is not installed: install Node.js LTS (https://nodejs.org, or your package manager) and run ./install.sh again."
  exit 1
fi
exec node scripts/install.mjs "$@"
