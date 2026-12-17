#!/usr/bin/env bash
# A long run with its memory sampled: the check that nothing grows over hours (a screensaver
# runs all night). Samples the process's memory every INTERVAL seconds (on macOS its
# footprint, which counts GPU memory, unified there; elsewhere resident memory) and prints,
# for each WINDOW samples, the floor (lowest) and the peak. A rising floor is a leak; a steady
# floor under a moving peak is allocation and release (sawtooth). Compare floors, not peaks.
#
#   scripts/soak.sh INTERVAL WINDOW -- <command...>
#   scripts/soak.sh 60 10 -- target/release/fluoddity-scr --test 3 --exit-after 28800
set -euo pipefail
interval=$1 window=$2
shift 2
[ "${1:-}" = "--" ] && shift
"$@" >/dev/null 2>&1 &
pid=$!
# Megabytes in use by the process, or nothing once it is gone.
mem_mb() {
  if [ "$(uname -s)" = Darwin ]; then
    footprint "$1" 2>/dev/null | awk '/phys_footprint:/ {
      v = $2; u = $3
      if (u == "KB") v /= 1024; else if (u == "GB") v *= 1024; else if (u == "B") v /= 1048576
      printf "%d\n", v; exit }'
  else
    ps -o rss= -p "$1" 2>/dev/null | awk '{ printf "%d\n", $1 / 1024 }'
  fi
}
trap 'kill $pid 2>/dev/null || true' INT TERM
echo "pid $pid: $*"
n=0 floor= peak= start=$SECONDS
while kill -0 $pid 2>/dev/null; do
  sleep "$interval"
  mb=$(mem_mb $pid) || break
  [ -z "$mb" ] && break
  if [ -z "$floor" ] || [ "$mb" -lt "$floor" ]; then floor=$mb; fi
  if [ -z "$peak" ] || [ "$mb" -gt "$peak" ]; then peak=$mb; fi
  n=$((n + 1))
  if [ "$n" -eq "$window" ]; then
    printf '%6d s  floor %5d MB  peak %5d MB\n' $((SECONDS - start)) "$floor" "$peak"
    n=0 floor= peak=
  fi
done
wait $pid
echo "exit status $?"
