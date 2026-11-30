#!/bin/bash
# The GC benchmark set, absolute or against a base; with `targets` first, the
# capture targets (#941). See docs/TEST_ORGANIZATION.md.
set -euo pipefail
if [ "${1:-}" = targets ]; then
    shift
    exec python3 "$(dirname "$0")/benchmarks.py" targets "$@"
fi
exec python3 "$(dirname "$0")/benchmarks.py" gc "$@"
