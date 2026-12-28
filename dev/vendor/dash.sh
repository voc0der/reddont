#!/usr/bin/env bash
# Puts the files of the dash.js release that dev/vendor/package.json names into
# src/vendor, or with --check says whether they are the ones there. Renovate raises
# the version in package.json, and a test fails until this has run.
set -euo pipefail
cd "$(dirname "$0")/../.."

if [ "$#" -gt 1 ] || [ "${1:---check}" != --check ]; then
  echo "Usage: dev/vendor/dash.sh [--check]" >&2
  exit 1
fi

version="$(sed -n 's/^.*"dashjs": "\([0-9.]*\)".*$/\1/p' dev/vendor/package.json)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --proto '=https' --retry 3 \
  --output "$work/dash.tgz" "https://registry.npmjs.org/dashjs/-/dashjs-$version.tgz"

while read -r original copy; do
  tar -xzOf "$work/dash.tgz" "package/$original" > "$work/file"
  if [ "${1:-}" != --check ]; then
    cp "$work/file" "src/vendor/$copy"
  elif ! cmp "$work/file" "src/vendor/$copy"; then
    echo "src/vendor/$copy isn't dash.js $version's $original. Run dev/vendor/dash.sh." >&2
    exit 1
  fi
done <<'FILES'
dist/modern/umd/dash.all.min.js dash.all.min.js
dist/modern/umd/dash.all.min.js.LICENSE.txt dash.all.min.js.LICENSE.txt
LICENSE.md dash.LICENSE.md
FILES
echo "src/vendor holds dash.js $version."
