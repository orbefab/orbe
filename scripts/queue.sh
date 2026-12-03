#!/usr/bin/env bash
# Runs one command under the shared per-user check lock, so a heavy command such as
# `cargo build` or `cargo nextest run -p <crate>` waits its turn behind the check scripts
# and other queued commands.
#
# Usage: scripts/queue.sh <command> [args...]
#
# The command runs in the caller's directory, so relative paths in its arguments keep
# working, and its exit code is the script's. The holder file names the command, so a
# waiting run prints what it waits for. A check script run inside it, such as
# `scripts/queue.sh scripts/run-hashes.sh`, sees the lock as held and skips it.
# Like the check scripts, it skips locking in CI, on nested calls, or where flock is not
# installed. scripts/check-lock.sh says how the lock works.
set -euo pipefail

usage() {
  echo "usage: scripts/queue.sh <command> [args...]" >&2
  exit 2
}

if [[ $# -eq 0 ]]; then
  usage
fi

root=$(cd "$(dirname "$0")/.." && pwd)
caller=$PWD
cd "$root"
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/queue.sh" "queue.sh $*"
cd "$caller"

exec "$@"
