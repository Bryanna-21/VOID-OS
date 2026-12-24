#!/usr/bin/env bash
# Run a CI step; if it fails, repeat the end of its output as an error annotation, which
# shows on the run's summary page without signing in to read the full log.
# Usage: scripts/ci-run.sh "title" command...
set -uo pipefail
title="$1"; shift
log="$(mktemp)"
"$@" 2>&1 | tee "$log"
status="${PIPESTATUS[0]}"
if [[ $status != 0 ]]; then
  # Annotation text is one line: escape %, CR and LF as GitHub expects.
  text="$(grep -v '^[[:space:]]*$' "$log" | tail -n 30 | sed 's/%/%25/g; s/\r//g' | awk '{printf "%s%%0A", $0}')"
  echo "::error title=$title (exit $status)::$text"
fi
exit "$status"
