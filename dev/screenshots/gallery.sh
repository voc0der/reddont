#!/usr/bin/env bash
set -euo pipefail

command -v cargo >/dev/null || { echo "Install Rust first." >&2; exit 1; }
command -v node >/dev/null || { echo "Install Node.js first." >&2; exit 1; }
cd "$(dirname "${BASH_SOURCE[0]}")"
if [ ! -f node_modules/.package-lock.json ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
  npm ci --no-audit --no-fund
fi
if [ -z "${CHROMIUM_PATH:-}" ]; then
  npx --no-install playwright install chromium
fi
exec node gallery.mjs "$@"
