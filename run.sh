#!/usr/bin/env bash
# Run MCP Switch from source.
#
#   ./run.sh            desktop app with hot reload (npm run tauri dev)
#   ./run.sh web        frontend only in the browser, with mock data (no Tauri)
#   ./run.sh cli ARGS   the command-line tool, e.g. ./run.sh cli permissions list
set -euo pipefail
cd "$(dirname "$0")"

need() { command -v "$1" >/dev/null 2>&1 || { echo "error: $1 is not installed. $2" >&2; exit 1; }; }
need cargo "Install Rust 1.90+ from https://rustup.rs"

install_frontend() {
  need npm "Install Node.js 22+ from https://nodejs.org"
  if [ ! -d node_modules ] || [ package-lock.json -nt node_modules ]; then
    echo "==> Installing frontend dependencies"
    npm ci
  fi
}

mode="${1:-app}"
case "$mode" in
  app)
    install_frontend
    exec npm run tauri dev
    ;;
  web)
    install_frontend
    echo "==> Open http://localhost:1420 (mock data, nothing is read or written)"
    exec npm run dev
    ;;
  cli)
    shift
    exec cargo run --quiet -p mcp-switch -- "$@"
    ;;
  -h|--help|help)
    sed -n '2,6p' "$0" | sed 's/^# \{0,1\}//'
    ;;
  *)
    echo "error: unknown mode '$mode' (use app, web or cli)" >&2
    exit 2
    ;;
esac
