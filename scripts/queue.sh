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
# read it. A signal to this script reaches the command, and one that ends the command ends this
# script too, so Ctrl-C stops a loop around it as it would without the queue.
#
# While you edit, run only the tests of the change, by name. Before a push, run the tests of the
# crates you changed once. CI runs the whole suite and every browser suite.
#
# A check script takes the lock itself, so run it without this one. Inside this one it skips the
# classes already held, and a browser suite then keeps the build slot while it drives the
# browser. A check script that times speed exits 2 inside a default or light call, so run such a
# script on its own or with --quiet. Like the check scripts, it skips locking in CI or where
# flock is not installed. A build job runs unpinned where taskset is not installed or the machine
# has fewer CPUs than the slots need.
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
# While it waits for the lock, bash drops a SIGINT that did not end the small command it runs then.
trap 'trap - INT && kill -INT "$$"' INT
if [[ $class == build ]]; then
  check_lock "scripts/queue.sh" "queue.sh $*" build
else
  check_lock "scripts/queue.sh" "queue.sh --${browser:-$class} $*" "$class"
fi
if [[ -n $browser ]]; then
  check_lock_browser "scripts/queue.sh"
  set -- nice -n 10 -- "$@"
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

# The command runs beneath this script, so its exit code can be logged. bash's `wait` loses the code
# of a child that ends as a trapped signal comes, as on Ctrl-C. So a shell between the two, the
# keeper, ignores the signals, waits for the command and writes down how it ended. SIGKILL reaches
# both through setpriv where that is installed.
run=()
if setpriv --pdeathsig KILL true 2>/dev/null; then
  run=(setpriv --pdeathsig KILL --)
fi
signals=(HUP INT QUIT TERM USR1 USR2)
notes=${_check_lock_prefix}.jobs/.$$
rm -f "$notes.pid" "$notes.end"
# Its arguments are the notes' path, the signals and the command. Without the subshell's first line,
# a background child would ignore SIGINT. `jobs` says whether the command exited, which a code over
# 128 alone does not, and bash forgets it once the braces close.
# shellcheck disable=SC2016 # the keeper expands these
keep='notes=$1 signals=($2) script=${0##*/}
exec {script}<&-
(
  trap - INT QUIT
  echo "$BASHPID" >"$notes.pid"
  exec -- "${@:3}"
) <&0 &
trap "" "${signals[@]}"
{
  wait "$!"
  code=$?
  echo "$code" >"$notes.end"
  LC_ALL=C jobs %1 >>"$notes.end"
  exit "$code"
} 2>/dev/null'

# A signal to this script alone is passed on. One to the whole process group, such as Ctrl-C,
# reached the command already, and a second one makes many commands stop at once. A decoy in the
# group, which ends with this script, tells the two apart: it dies of a signal to the group. It
# ignores SIGQUIT, which would have it dump core, so Ctrl-\ does reach the command twice.
place_decoy() {
  exec 6> >(trap - INT && exec cat >/dev/null 4>&- 7>&- 9>&-)
  decoy=$!
}
# shellcheck disable=SC2329 # the traps call it
pass_on() {
  local status="" pid=""
  # A signal that is still to end the decoy shows as pending. This starts no process, so a signal
  # goes on at once on a busy machine too.
  { read -r -d '' status <"/proc/$decoy/status"; } 2>/dev/null || true
  if [[ $status =~ State:.Z|ShdPnd:.0*[1-9a-f] ]] || ! kill -0 "$decoy" 2>/dev/null; then
    place_decoy
    return 0
  fi
  # The command has its pid from the moment it can take a signal.
  until { read -r pid <"$notes.pid"; } 2>/dev/null; do
    kill -0 "$keeper" 2>/dev/null || return 0
  done
  kill -s "$1" "$pid" 2>/dev/null || true
}
place_decoy
# The keeper reads its script from a descriptor, since bash up to 5.2 keeps no `jobs` under `-c`. The
# turn at the browser ends with this script, not with a browser the command left.
(
  trap - INT QUIT
  exec 4>&- 6>&-
  exec "${run[@]}" "$BASH" <(echo "$keep") "$notes" "${signals[*]}" "${run[@]}" "$@"
) <&0 &
keeper=$!
for signal in "${signals[@]}"; do
  # shellcheck disable=SC2064 # each trap names its own signal
  trap "pass_on $signal" "$signal"
done
code=0
while kill -0 "$keeper" 2>/dev/null; do
  code=0
  wait "$keeper" 2>/dev/null || code=$?
done
trap '' "${signals[@]}"

# With no note, a signal ended the keeper before the command started, and `wait` told which.
ended=""
if [[ -s $notes.end ]]; then
  { read -r code && read -r ended; } <"$notes.end" || true
fi
rm -f "$notes.pid" "$notes.end"
if [[ -n ${_check_lock_class:-} ]]; then
  _check_lock_end "$code"
fi
if ((code > 128)) && [[ $ended != *" Exit $code "* ]] && trap - "$((code - 128))" 2>/dev/null; then
  ulimit -c 0
  kill -s "$((code - 128))" "$$"
fi
exit "$code"
