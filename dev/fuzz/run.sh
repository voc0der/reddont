#!/usr/bin/env bash
# Runs every fuzz test in tests/suite/fuzz/, each property for FUZZTIME (a duration
# such as 10s or 2m; default 10s), from fresh random seeds. A failure prints the
# smallest input proptest could shrink it to, with the FUZZ_SEED that finds it again:
# add the input to the property's examples with the fix, and it runs with the regular
# tests from then on.
set -euo pipefail
cd "$(dirname "$0")/../.."

export FUZZTIME="${FUZZTIME:-10s}"
echo "Fuzzing each property for $FUZZTIME."
exec cargo test --locked --test suite -- fuzz::
