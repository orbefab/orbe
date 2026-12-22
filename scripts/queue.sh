#!/usr/bin/env bash
# Runs one command under the shared per-user check lock, in the class the command needs, so
# heavy work across worktrees takes turns. scripts/check-lock.sh says how the classes work.
#
# Usage: scripts/queue.sh [--light | --browser | --quiet] [--] <command> [args...]
#
# Put one heavy step in each call:
#
#   (default)  Compile, clippy, or run a test suite, such as `cargo build -p orbe` or
#              `cargo nextest run -p orbe-scene`. Two run at once, each in a build slot with
#              four cores of its own. The command and every process it starts run only on
#              those cores, whatever thread counts they set. Each gets CARGO_BUILD_JOBS=4 and
#              NEXTEST_TEST_THREADS=4 unless already set. `--build` names this class too.
#   --light    Run something already built: `orbe run`, `orbe test`, `orbe-run` or a dev server.
#              It runs beside builds and other light jobs, runs on every core, and gets a free
#              ORBE_VIEWER_PORT unless one is set.
#   --browser  Drive a browser with something already built, such as `pnpm exec playwright
#              test`. A light job that waits for any other browser suite, since the browser's
#              drawing fills every core, and that runs under `nice -n 10`.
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
# with their class, worktree, command and age. When it ends, it adds a line to the job log,
# ~/.cache/orbe/queue.log, with how long it waited and ran. scripts/check-lock.sh says how to
# read it. A SIGTERM or SIGHUP goes on to the command.
#
# While you edit, run only the tests of the change, by name. Before a push, run the tests of the
# crates you changed once. CI runs the whole suite and every browser suite.
#
# A check script takes the lock itself, so run it without this one. Inside this one it skips the
# classes already held, and a browser suite then keeps the build slot while it drives the
# browser. A check script that times speed exits 2 inside a default or light call, so run such a
# script on its own or with --quiet. Like the check scripts, it
# skips locking in CI or where flock is not installed. A build job runs unpinned where
# taskset is not installed or the machine has fewer CPUs than the slots need.
set -euo pipefail

usage() {
  echo "usage: scripts/queue.sh [--light | --browser | --quiet] [--] <command> [args...]"
}

if [[ $# -eq 1 && ($1 == -h || $1 == --help) ]]; then
  usage
  exit 0
fi

class=build
browser=""
case ${1:-} in
  --build | --light | --quiet)
    class=${1#--}
    shift
    ;;
  --browser)
    class=light
    browser=browser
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
  check_lock "scripts/queue.sh" "queue.sh --${browser:-$class} $*" "$class"
fi
if [[ -n $browser ]]; then
  check_lock_browser "scripts/queue.sh"
  set -- nice -n 10 "$@"
fi
if [[ $class == light && -z ${ORBE_VIEWER_PORT:-} ]] && command -v node >/dev/null 2>&1; then
  # shellcheck source=scripts/site-port.sh
  source scripts/site-port.sh
  ORBE_VIEWER_PORT=$(free_port)
  export ORBE_VIEWER_PORT
fi
cd "$caller"

# A nested call that took nothing, or a run without the lock, has nothing to log.
if [[ -z ${_check_lock_class:-} && -z ${_check_lock_browser:-} ]]; then
  exec -- "$@"
fi

# The command runs as a child, so its exit code can be logged. A signal to this script alone
# still ends it: SIGTERM and SIGHUP are passed on, SIGINT too unless a terminal already sent it
# to both, and SIGKILL reaches it through setpriv where that is installed.
child=""
signalled=""
# shellcheck disable=SC2329 # the traps call it
pass_on() {
  signalled=$1
  if [[ -n $child && ($1 != INT || ! -t 0) ]]; then
    kill -s "$1" "$child" 2>/dev/null || true
  fi
}
trap 'pass_on TERM' TERM
trap 'pass_on HUP' HUP
trap 'pass_on INT' INT
run=(exec --)
if setpriv --pdeathsig KILL true 2>/dev/null; then
  run=(exec setpriv --pdeathsig KILL --)
fi
# Without this, a background child would read /dev/null and ignore SIGINT.
(
  trap - TERM HUP INT QUIT
  # The turn at the browser ends with this script, not with a browser the command left.
  exec 4>&-
  "${run[@]}" "$@"
) <&0 &
child=$!
if [[ -n $signalled ]]; then
  pass_on "$signalled"
fi
while :; do
  signalled=""
  code=0
  wait "$child" || code=$?
  [[ -n $signalled ]] || break
done
exit "$code"
