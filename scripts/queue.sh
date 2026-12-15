#!/usr/bin/env bash
# Runs one command under the shared per-user check lock, in the class the command needs, so
# heavy work across worktrees takes turns. scripts/check-lock.sh says how the classes work.
#
# Usage: scripts/queue.sh [--light | --quiet] [--] <command> [args...]
#
# Put one heavy step in each call:
#
#   (default)  Compile, clippy, or run a test suite, such as `cargo build -p orbe` or
#              `cargo nextest run -p orbe-scene`. Two run at once, each in a build slot with
#              four cores of its own. The command and every process it starts run only on
#              those cores, whatever thread counts they set. Each gets CARGO_BUILD_JOBS=4 and
#              NEXTEST_TEST_THREADS=4 unless already set. `--build` names this class too.
#   --light    Run something already built: `orbe run`, `orbe test`, `orbe-run`, a dev server,
#              or a browser check after its build. It runs beside builds and other light jobs,
#              runs on every core, and gets a free ORBE_VIEWER_PORT unless one is set.
#   --quiet    Anything that times speed. It waits for the running jobs, keeps new ones from
#              starting, and runs alone. Build what it times in an earlier call.
#
# A board or hardware session and a read-only command do not use this script.
#
# A leading `--` after the class is dropped, so a command whose name starts with a dash runs
# as itself. `-h` or `--help` alone prints the usage without taking the lock.
#
# The command runs in the caller's directory, so relative paths in its arguments keep
# working, and its exit code is the script's. A waiting run prints the jobs it waits for,
# with their class, worktree, command and age. A check script run inside it skips the
# classes it already holds; a check script that times speed exits 2 inside a default or
# light call, so run such a script on its own or with --quiet. Like the check scripts, it
# skips locking in CI or where flock is not installed. A build job runs unpinned where
# taskset is not installed or the machine has fewer CPUs than the slots need.
set -euo pipefail

usage() {
  echo "usage: scripts/queue.sh [--light | --quiet] [--] <command> [args...]"
}

if [[ $# -eq 1 && ($1 == -h || $1 == --help) ]]; then
  usage
  exit 0
fi

class=build
case ${1:-} in
  --build | --light | --quiet)
    class=${1#--}
    shift
    ;;
esac

if [[ ${1:-} == -- ]]; then
  shift
fi

if [[ $# -eq 0 ]]; then
  usage >&2
  exit 2
fi

root=$(cd "$(dirname "$0")/.." && pwd)
caller=$PWD
cd "$root"
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
if [[ $class == build ]]; then
  check_lock "scripts/queue.sh" "queue.sh $*" build
else
  check_lock "scripts/queue.sh" "queue.sh --$class $*" "$class"
fi
if [[ $class == light && -z ${ORBE_VIEWER_PORT:-} ]] && command -v node >/dev/null 2>&1; then
  # shellcheck source=scripts/site-port.sh
  source scripts/site-port.sh
  ORBE_VIEWER_PORT=$(free_port)
  export ORBE_VIEWER_PORT
fi
cd "$caller"

exec -- "$@"
