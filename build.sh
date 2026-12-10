#!/usr/bin/env bash
# Build release versions of MCP Switch.
#
#   ./build.sh            desktop app bundle and the CLI
#   ./build.sh app        desktop app bundle only (.app/.dmg, .msi/.exe, .deb/.AppImage)
#   ./build.sh cli        CLI binary only
#   ./build.sh check      run the same checks as CI, then build everything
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

checks() {
  install_frontend
  echo "==> Checks"
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  npm run lint
  npm test
}

build_cli() {
  echo "==> Building CLI"
  cargo build --release -p mcp-switch
  echo "CLI: $(pwd)/target/release/mcp-switch"
}

build_app() {
  install_frontend
  echo "==> Building desktop app"
  npm run tauri build
  echo "Bundles: $(pwd)/target/release/bundle"
}

case "${1:-all}" in
  all)   build_app; build_cli ;;
  app)   build_app ;;
  cli)   build_cli ;;
  check) checks; build_app; build_cli ;;
  -h|--help|help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//' ;;
  *) echo "error: unknown target '$1' (use all, app, cli or check)" >&2; exit 2 ;;
esac
