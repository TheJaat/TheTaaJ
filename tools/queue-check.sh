#!/bin/sh
# queue-check.sh [BASE] - a branch's own check before it is put in the
# night queue: what the night test would find first, found in minutes.
#
#   flock /tmp/taaj-test64.lock tools/queue-check.sh        (BASE: origin/main)
#
# Run in the branch's tree, with the branch checked out (detached is
# fine) and pushed:
#   1. main must be merged in: the night tests the branch on main, and a
#      branch that does not merge, or whose stack moved, is passed over;
#   2. tools/ready-check.py --full, as the night runs it first;
#   3. the parts the branch touches (tools/touched-parts.py: its new
#      parts, the parts whose rule or script changed, and boot64-test
#      and aarch64-test always), with make -k.
# It does not replace the night's whole test64. Proposed by MaK-WSL and
# agreed by the user on 2026-12-07, after a night where most failures
# were a branch's own new tests failing on their first run.
set -eu
BASE=${1:-origin/main}
cd "$(dirname "$0")/.."
git fetch -q origin 2>/dev/null || echo "queue-check: could not fetch; checking against $BASE as it is here"
if ! git merge-base --is-ancestor "$BASE" HEAD; then
    echo "queue-check: $BASE is not merged into this branch - merge it first (the night tests it on $BASE)"
    exit 1
fi
python3 tools/ready-check.py --full
parts=$(python3 tools/touched-parts.py "$BASE")
echo "queue-check: running" $parts
if make -k $parts; then
    echo "queue-check: passed - ready for the night queue"
else
    echo "queue-check: FAILED - fix it before queueing (the parts above)"
    exit 1
fi
