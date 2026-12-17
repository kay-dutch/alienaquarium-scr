#!/usr/bin/env bash
# The full gate run: what to pass before presenting a commit (after edgerunner's).
#
# Steps, in order, each timed; every step runs even after an earlier one fails, so one run
# reports everything that is broken:
#   fmt          cargo fmt --check
#   clippy       cargo clippy --workspace --all-targets -- -D warnings
#   clippy-win   the same for x86_64-pc-windows-msvc, from macOS (the Windows-only code;
#                GATES_WIN=0 skips it; on Windows the plain clippy step covers it)
#   tests        cargo test --workspace
#   doctests     cargo test --workspace --doc
set -uo pipefail
cd "$(dirname "$0")/.."
failed=()
step() {
  local name=$1
  shift
  local start=$SECONDS
  echo "== $name: $*"
  if "$@"; then
    echo "== $name ok ($((SECONDS - start)) s)"
  else
    echo "== $name FAILED ($((SECONDS - start)) s)"
    failed+=("$name")
  fi
}
step fmt cargo fmt --all --check
step clippy cargo clippy --workspace --all-targets -- -D warnings
if [ "$(uname -s)" = Darwin ] && [ "${GATES_WIN:-1}" != 0 ]; then
  step clippy-win cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
fi
step tests cargo test --workspace
step doctests cargo test --workspace --doc
if [ ${#failed[@]} -ne 0 ]; then
  echo "GATES FAILED: ${failed[*]}"
  exit 1
fi
echo "GATES OK"
