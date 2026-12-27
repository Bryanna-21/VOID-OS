#!/usr/bin/env bash
# Every static check. Run before pushing; CI runs the same.
# The work is done by tools/xtask; this is the same as `cargo xtask check`.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export RUSTC_BOOTSTRAP=1
exec cargo xtask check
