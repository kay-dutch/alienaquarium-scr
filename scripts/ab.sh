#!/usr/bin/env bash
# Interleaved A/B of two fluoddity-scr binaries on the same bench (the edgerunner speed
# procedure): checks the load first, then runs A, B, A, B, ... and prints each run's minimum
# and median ms per frame. A real change moves minimums and medians together, three rounds
# of three; noise moves medians alone.
#
#   scripts/ab.sh BASE NEW [ROUNDS] -- <bench args, e.g. --bench 150 --preset Tangle --steps 10>
#
# Build BASE from HEAD before editing and copy it out of target/ (the next build overwrites it).
set -euo pipefail
a=$1 b=$2
shift 2
rounds=3
if [ "${1:-}" != "--" ]; then rounds=$1; shift; fi
[ "${1:-}" = "--" ] && shift
load=$(uptime | sed 's/.*load averages*: *//; s/,.*//; s/ .*//')
echo "load (1 min): $load"
awk -v l="$load" 'BEGIN { exit !(l > 4) }' && echo "WARNING: the machine is busy; these numbers are noise"
for i in $(seq 1 "$rounds"); do
  printf 'round %d  A %s\n' "$i" "$(FLUODDITY_LOG=info "$a" "$@" 2>&1 | sed -n 's/.*min_ms=\([0-9.]*\) median_ms=\([0-9.]*\).*/min \1 median \2/p')"
  printf 'round %d  B %s\n' "$i" "$(FLUODDITY_LOG=info "$b" "$@" 2>&1 | sed -n 's/.*min_ms=\([0-9.]*\) median_ms=\([0-9.]*\).*/min \1 median \2/p')"
done
