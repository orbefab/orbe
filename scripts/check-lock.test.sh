#!/usr/bin/env bash
# Proves the job classes of scripts/check-lock.sh through scripts/queue.sh: two build jobs run
# together and a third waits for a slot; light jobs run beside builds; a quiet job waits for the
# running jobs, keeps new ones of every class from starting, then runs alone; a quiet job waits
# for a script from before the classes, which holds the whole lock, and new jobs do not start
# while such a script waits; build jobs get CARGO_BUILD_JOBS and NEXTEST_TEST_THREADS of 4
# unless set, and a viewer port per slot; the two build slots run on disjoint blocks of four
# CPUs and a light job on all of them, or each build job runs unpinned and says so where
# taskset is missing or the machine has too few CPUs; a script that frees its slot gets its
# CPUs back; a nested call skips what it holds, and a quiet call inside a build job exits 2.
# Six parts run beside those, each with lock files of its own, and alone as
# `scripts/check-lock.test.sh turns`, `log_lines`, `browsers`, `signals`, `leftovers` or `settings`. The first
# proves whose turn a free slot is when two worktrees wait. The second proves the job log, for jobs
# that end, fail and are killed. The third proves that one browser suite runs at a time, beside
# builds and light jobs. The fourth proves that a signal ends a job that waits, and that Ctrl-C ends a
# loop around queue.sh. The fifth proves that what a killed job leaves holds nobody up once its pid
# is reused. The sixth proves the cores and the memory limit a computer sets.
# Each job is a short wait on a file in place of real work. The test takes its own lock files,
# so it never waits behind a real job.
set -euo pipefail
cd "$(dirname "$0")/.."
unset CI ORBE_CHECK_LOCK_HELD CARGO_BUILD_JOBS NEXTEST_TEST_THREADS ORBE_VIEWER_PORT ORBE_CHECK_BUILD_SLOTS
unset ORBE_CHECK_SLOT_CORES ORBE_CHECK_SLOT_MEMORY

work=$(mktemp -d)
repo=$work/repo
export W=$work
pids=()
declare -A pid_of=()
# soon COMMAND...: tries COMMAND until it succeeds, for up to two minutes. A busy machine then makes
# this test slower, and only something that never happens fails it.
soon() {
  local end=$((SECONDS + 120))
  until "$@"; do
    ((SECONDS < end)) || return 1
    sleep 0.05
  done
}
cleanup() {
  touch "$work/stop.all"
  local pid
  for pid in "${pids[@]}"; do
    kill -CONT "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  # The watchers of the last jobs write here for a moment more.
  soon no_records || true
  rm -rf "$work" 2>/dev/null || { sleep 1 && rm -rf "$work"; }
}
no_records() { ! compgen -G "$work/check-*.queue/*" >/dev/null; }
trap cleanup EXIT

fail() {
  { echo "scripts/check-lock.test.sh: $*" >&3; } 2>/dev/null || echo "scripts/check-lock.test.sh: $*" >&2
  exit 1
}

# worktree DIR [SED]: a folder with the scripts, on this part's own lock files.
worktree() {
  mkdir -p "$1/scripts"
  sed -e "s|/tmp/orbe-check-|$work/check-|g" -e "${2:-}" scripts/check-lock.sh >"$1/scripts/check-lock.sh"
  cp scripts/queue.sh scripts/site-port.sh "$1/scripts/"
}
worktree "$repo"
export XDG_CACHE_HOME=$work/cache XDG_CONFIG_HOME=$work/config
log=$XDG_CACHE_HOME/orbe/queue.log
lock=$work/check-${UID:-$(id -u)}.lock

# A job notes its environment, then its start, waits until told to stop, and notes its end.
cat >"$work/job" <<'EOF'
#!/usr/bin/env bash
echo "${CARGO_BUILD_JOBS:-}|${NEXTEST_TEST_THREADS:-}|${ORBE_VIEWER_PORT:-}|${ORBE_CHECK_LOCK_HELD:-}" >"$W/env.$1"
if command -v taskset >/dev/null 2>&1; then
  taskset -cp $$ | sed 's/.*: //' >"$W/cpus.$1"
fi
nice >"$W/nice.$1"
touch "$W/start.$1"
until [[ -e $W/stop.$1 || -e $W/stop.all ]]; do sleep 0.05; done
touch "$W/end.$1"
EOF
chmod +x "$work/job"

# start NAME [queue.sh flags]: runs the job NAME through queue.sh in the background.
start() {
  local name=$1
  shift
  "$repo/scripts/queue.sh" "$@" "$work/job" "$name" 2>"$work/err.$name" &
  pids+=($!)
  pid_of[$name]=$!
}

# An older script holds .lock exclusively, as scripts/check-lock.sh did before the classes.
start_old() {
  local name=$1
  # shellcheck disable=SC2016 # the inner script expands its own arguments
  flock -x "$lock" bash -c '
    printf "%s (old script) since now\n" "$1" >"${2%.lock}.holder"
    exec "$W/job" "$1"' _ "$name" "$lock" 2>"$work/err.$name" &
  pids+=($!)
  pid_of[$name]=$!
}

started() { wait_for "$work/start.$1" || fail "$1 did not start"; }
# stop NAME: ends the job and waits until its process is gone, and its lock with it.
stop() {
  touch "$work/stop.$1"
  wait_for "$work/end.$1" || fail "$1 did not end"
  [[ -z ${pid_of[$1]:-} ]] || wait "${pid_of[$1]}" || true
}
# freeze NAME WHAT: stops the process of NAME once its record says that it waits for WHAT.
freeze() {
  soon grep -qs $'\t'"waiting for $2"$'\t' "${lock%.lock}.queue/${pid_of[$1]}".* || fail "$1 is not in line for a $2"
  kill -STOP "${pid_of[$1]}"
}
# waiting NAME [TEXT]: NAME has not started. With TEXT, once NAME printed it, which a job
# prints as it starts to wait, and a moment after. Without, after a second and a half, longer
# than the second a waiting job sleeps between tries.
waiting() {
  if [[ $# -gt 1 ]]; then
    soon grep -qs -- "$2" "$work/err.$1" || fail "$1 did not print '$2': $(cat "$work/err.$1")"
    sleep 0.3
  else
    sleep 1.5
  fi
  [[ ! -e $work/start.$1 ]] || fail "$1 started, but it should wait"
}
said() { grep -q -- "$2" "$work/err.$1" || fail "$1 did not print '$2': $(cat "$work/err.$1")"; }
wait_for() { soon test -e "$1"; }
gone() { ! kill -0 "$1" 2>/dev/null; }

turns() {
  local a=$work/a b=$work/b
  # Long, so that a job that is slow to take its turn keeps it.
  worktree "$a" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=120/"
  worktree "$b" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=120/"
  # With nobody waiting, one worktree takes both slots.
  repo=$a start a1
  started a1
  repo=$a start a2
  started a2
  # a3 asked first, but its worktree holds a slot and b's holds none.
  repo=$a start a3
  waiting a3 "build: waiting for a free build slot"
  repo=$b start b1
  waiting b1 " a: queue.sh"
  stop a2
  started b1
  waiting a3
  # Nobody else waits now, so a3 is its worktree's second.
  stop b1
  started a3
  # Within one worktree, the job that asked first goes first.
  repo=$b start b2
  waiting b2 "build: waiting for a free build slot"
  repo=$b start b3
  waiting b3 "build: waiting for a free build slot"
  stop a1
  started b2
  waiting b3
  stop a3
  started b3
  # A stopped job that is first in turn holds nobody up for ever, and runs once it can.
  repo=$a start a4
  waiting a4 "build: waiting for a free build slot"
  freeze a4 "build slot"
  # A new file, so no job reads a half-written one.
  sed -i "s/^_check_lock_turn_s=.*/_check_lock_turn_s=2/" "$b/scripts/check-lock.sh"
  repo=$b start b4
  waiting b4 "build: waiting for a free build slot"
  stop b2
  started b4
  said b4 "build: letting a job of another worktree"
  kill -CONT "${pid_of[a4]}"
  stop b3
  started a4
  stop a4
  stop b4
  # Two that asked in one second go in the order of their pids, also from 9999 to 10000.
  asks_first 9999 10000 || fail "pid 10000 goes before 9999, which asked first"
  ! asks_first 10000 9999 || fail "pid 10000 goes before 9999, which asked first"
  # The line of a job says how long it waited and which worktree it was of.
  wait_for_line $'\tbuild\t'"$a"$'\t[1-9][0-9]*\t[0-9]+\tqueue.sh .*/job a3$'
}

# asks_first PID OTHER: PID goes before OTHER, a job of the same worktree that asked in the same second.
# The record is written by hand, since a test cannot choose a pid.
asks_first() {
  local ties=$work/ties.$1
  mkdir -p "$ties.queue"
  printf '%s\twaiting for build slot\t5\t5\t0\tbuild\there\tjob\n' "$1" >"$ties.queue/$1.1"
  # shellcheck disable=SC2016 # the inner script expands its own variables
  bash -uc 'source scripts/check-lock.sh
    _check_lock_gone() { return 1; }
    _check_lock_prefix=$0 _check_lock_nslots=1 _check_lock_worktree=here _check_lock_since=5
    _check_lock_record=$0.queue/$1.1
    _check_lock_ahead "build slot"' "$ties" "$2"
}

# wait_for_line REGEX: a line of the log matches soon.
wait_for_line() {
  soon grep -Eqs -- "$1" "$log" || fail "no log line matches '$1': $(cat "$log" 2>&1)"
}

# watcher PID: prints the pid of the process that logs the job PID.
watcher() { cut -f 1 "${lock%.lock}.queue/$1".* | head -n 1; }

# lean PID: the watcher of the job PID holds only /dev/null and the job's record. It closes the rest
# as it starts, which can be after the job has.
lean() {
  got=$(find "/proc/$(watcher "$1")/fd" -type l -printf '%l\n' | sort)
  [[ $(uniq <<<"$got") == "$(printf '%s\n' /dev/null "$(echo "${lock%.lock}.queue/$1".*)" | sort)" &&
    $(grep -c queue <<<"$got") == 1 ]]
}

log_lines() {
  local a=$work/a pid code n got seen
  worktree "$a"
  worktree "$work/nofd" "s|/dev/fd|$work/none|g"
  # A build job that runs unpinned says so, which the other tests read.
  exec 3>&2 2>"$work/err.log_lines"
  # The exit code is the command's, and it reads the caller's input.
  code=0
  # shellcheck disable=SC2016 # the command expands its own variable
  "$a/scripts/queue.sh" bash -c 'read -r line; [[ $line == input ]] && exit 3' <<<input || code=$?
  [[ $code -eq 3 ]] || fail "a command that exits 3 made queue.sh exit $code"
  wait_for_line $'^[0-9]{4}-[0-9-]+T[0-9:]+[+-][0-9]{4}\tbuild\t'"$a"$'\t[0-9]+\t[0-9]+\tqueue.sh bash -c '
  # A job that SIGKILL ended has its line too. Its watcher keeps nothing of the caller's open, and of the
  # job's record only what it opened to read, also where there is no /dev/fd.
  for n in nofd a; do
    repo=$work/$n start "k1$n"
    pid=$!
    started "k1$n"
    if [[ -d /proc/$$/fd ]]; then
      soon lean "$pid" || fail "the watcher holds: $got"
    fi
  done
  { kill -KILL "$pid" && wait "$pid"; } 2>/dev/null || true
  wait_for_line $'\tbuild\t'"$a"$'\t[0-9]+\t[0-9]+\tqueue.sh .*/job k1a$'
  # When its watcher was killed first, a later job writes the line.
  repo=$a start k2
  pid=$!
  started k2
  seen=$(watcher "$pid")
  kill -KILL "$seen"
  { kill -KILL "$pid" && wait "$pid"; } 2>/dev/null || true
  soon gone "$seen" || fail "a killed watcher is still there"
  "$a/scripts/queue.sh" --light true
  wait_for_line $'\tbuild\t'"$a"$'\t[0-9]+\t-\tqueue.sh .*/job k2$'
  # A script keeps its own trap on EXIT, its `wait` does not wait for the watcher, and a slot it takes
  # again adds no line. The part before check_lock_release has a line of its own.
  cat >"$work/script" <<'EOS'
#!/usr/bin/env bash
set -euo pipefail
cd "$1"
source scripts/check-lock.sh
trap 'touch "$W/cleaned"' EXIT
check_lock script "script one" build
check_lock_release_slot
[[ -z ${ORBE_VIEWER_PORT:-} ]]
check_lock script "script one" build
[[ -n ${ORBE_VIEWER_PORT:-} ]]
wait
check_lock_release
check_lock script "script two" light
# A server that lives on does not hold the line up.
sleep 600 </dev/null >/dev/null 2>&1 4>&- 7>&- 9>&- &
echo "$!" >"$W/server"
exit 4
EOS
  code=0
  timeout 120 bash "$work/script" "$a" || code=$?
  [[ $code -eq 4 && -e $work/cleaned ]] || fail "a script that exits 4 exited $code: $(ls "$work")"
  wait_for_line $'\tlight\t'"$a"$'\t[0-9]+\t[0-9]+\tscript two$'
  kill "$(cat "$work/server")"
  [[ $(grep -c $'\tbuild\t.*\tscript one$' "$log") == 1 ]] || fail "a script that took two slots has not one line"
  # Jobs that end together each add a whole line.
  for n in $(seq 12); do
    "$a/scripts/queue.sh" --light true "together $n" &
    pids+=($!)
  done
  for n in $(seq 12); do
    wait_for_line "true together $n\$"
  done
  [[ $(awk -F '\t' 'NF != 6' "$log" | wc -l) == 0 ]] || fail "a log line has not 6 fields: $(cat "$log")"
  # The file keeps its last lines, and a log that cannot be written stops nothing.
  sed -i -e 's/^_check_lock_log_bytes=.*/_check_lock_log_bytes=500/' \
    -e 's/^_check_lock_log_lines=.*/_check_lock_log_lines=5/' "$a/scripts/check-lock.sh"
  "$a/scripts/queue.sh" --light true last
  wait_for_line "true last\$"
  [[ $(wc -l <"$log") == 6 ]] || fail "the log was not shortened: $(cat "$log")"
  exec 2>&3 3>&-
  XDG_CACHE_HOME=/dev/null "$a/scripts/queue.sh" --light true 2>"$work/err.nolog" ||
    fail "a job failed without its log"
  [[ ! -s $work/err.nolog ]] || fail "a job without its log said: $(cat "$work/err.nolog")"
  # Without a home there is no log, and none goes to the root folder.
  got=$(cd "$a" && env -u HOME -u XDG_CACHE_HOME bash -xc 'source scripts/check-lock.sh
    check_lock home "home" light
    check_lock_release' 2>&1) || fail "a job without a home failed: $got"
  [[ $got != *"mkdir -p /"*orbe$'\n'* ]] || fail "a job without a home logs to the root folder"
}

browsers() {
  local a=$work/a b=$work/b code pid
  worktree "$a" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=120/"
  worktree "$b" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=3/"
  # One suite runs, at a lower priority. Builds and light jobs run beside it.
  repo=$a start s1 --browser
  started s1
  [[ $(cat "$work/nice.s1") == 10 ]] || fail "a browser suite ran at nice $(cat "$work/nice.s1"), not 10"
  # A leading `--` lets a command's name start with a dash.
  mkdir "$work/bin"
  printf '#!/bin/sh\nexit 6\n' >"$work/bin/-dash"
  chmod +x "$work/bin/-dash"
  code=0
  PATH=$work/bin:$PATH ORBE_CHECK_BROWSER_HELD=1 "$a/scripts/queue.sh" --browser -- -dash || code=$?
  [[ $code -eq 6 ]] || fail "--browser -- -dash exited $code, not 6"
  repo=$a start b1
  repo=$b start b2
  repo=$b start l1 --light
  started b1
  started b2
  started l1
  [[ $(cat "$work/nice.b1") == 0 ]] || fail "a build ran at nice $(cat "$work/nice.b1"), not 0"
  # A suite of another worktree waits for it. A quiet job waits for the one that runs, not for
  # those in line.
  repo=$b start s2 --browser
  waiting s2 "light: waiting for the browser suite ahead of it"
  said s2 "browser .* a: queue.sh --browser"
  # One inside a light job waits too, and holds off the quiet job, which holds off s2.
  code=0
  "$b/scripts/queue.sh" --light "$b/scripts/queue.sh" --browser bash -c 'exit 5' 2>"$work/err.light" &
  pid=$!
  waiting light "light: waiting for the browser suite ahead of it"
  stop b1
  stop b2
  stop l1
  repo=$b start q1 --quiet
  waiting q1 "quiet: no new job starts now"
  waiting s2 "light: waiting for a quiet job"
  stop s1
  # The one inside the light job took its turn, and its exit code came through.
  wait "$pid" || code=$?
  [[ $code -eq 5 ]] || fail "a browser suite inside a light job exited $code, not 5: $(cat "$work/err.light")"
  started q1
  waiting s2
  stop q1
  started s2
  stop s2
  # A script lets the turn go when it takes a slot again. A build inside `--browser` exits 2.
  cat >"$work/script" <<'EOS'
#!/usr/bin/env bash
set -euo pipefail
cd "$1"
source scripts/check-lock.sh
check_lock script "script" build
check_lock_browser script
"$1/scripts/queue.sh" --browser true
touch "$W/start.site"
until [[ -e $W/go ]]; do sleep 0.05; done
check_lock script "script" build
"$W/job" rebuild
EOS
  bash "$work/script" "$a" 2>"$work/err.site" &
  pids+=($!)
  started site
  repo=$b start s3 --browser
  waiting s3 "light: waiting for the browser suite ahead of it"
  touch "$work/go"
  started rebuild
  started s3
  stop rebuild
  # The suite that asked first goes first, before one that asks when no suite runs. A stopped one loses
  # its turn, and runs once it can.
  repo=$b start s4 --browser
  waiting s4 "light: waiting for the browser suite ahead of it"
  freeze s4 browser
  stop s3
  repo=$a start s5 --browser
  waiting s5 "light: waiting for the browser suite ahead of it"
  kill -CONT "${pid_of[s4]}"
  started s4
  waiting s5
  freeze s5 browser
  sed -i "s/^_check_lock_turn_s=.*/_check_lock_turn_s=3/" "$a/scripts/check-lock.sh"
  repo=$a start s6 --browser
  waiting s6 "light: waiting for the browser suite ahead of it"
  stop s4
  started s6
  kill -CONT "${pid_of[s5]}"
  stop s6
  started s5
  stop s5
  code=0
  "$a/scripts/queue.sh" --browser "$a/scripts/queue.sh" true 2>"$work/err.inside" || code=$?
  [[ $code -eq 2 ]] || fail "a build inside a browser job exited $code, not 2"
  said inside "inside a queue.sh --browser job"
}

# ended_by COMMAND...: runs COMMAND in a process group of its own, as a terminal would, and prints
# how it ended, `signal N` or `exit N`. Once the file $READY exists, and has $SAYS in it if that is
# set, it sends SIGNAL to the group, or to the one process with ALONE set.
ended_by() {
  python3 - "$@" <<'EOS'
import os, signal, subprocess, sys, time

# The job would keep a signal ignored that its caller ignores, as `nohup` does.
for name in "INT", "TERM", "HUP":
    signal.signal(signal.Signals["SIG" + name], signal.SIG_DFL)
job = subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, start_new_session=True)
ready, says = os.environ["READY"], os.environ.get("SAYS", "")
until = time.time() + 120
while not (os.path.exists(ready) and says in open(ready).read()) and time.time() < until:
    time.sleep(0.02)
time.sleep(0.3)
send = os.kill if os.environ.get("ALONE") else os.killpg
send(job.pid, signal.Signals["SIG" + os.environ["SIGNAL"]])
try:
    code = job.wait(120)
except subprocess.TimeoutExpired:
    os.killpg(job.pid, signal.SIGKILL)
    sys.exit(print("hung"))
print(f"signal {-code}" if code < 0 else f"exit {code}")
EOS
}

signals() {
  local a=$work/a q got name
  if ! command -v python3 >/dev/null 2>&1; then
    echo "scripts/check-lock.test.sh: python3 is not installed, so the signals part did not run" >&2
    return 0
  fi
  worktree "$a"
  q=$a/scripts/queue.sh
  # It holds whatever the caller of this test ignores.
  trap '' INT TERM HUP
  # Ctrl-C ends a loop around it, and the watcher, which is in the same group, still adds the line.
  # shellcheck disable=SC2016 # the loop expands its own variables
  got=$(SIGNAL=INT READY=$work/ready ended_by bash -c 'for i in 1 2; do
      "$0" --light bash -c '\''echo x >>"$READY"; exec sleep 30'\''
    done' "$q")
  [[ $got == "signal 2" && $(wc -l <"$work/ready") == 1 ]] ||
    fail "Ctrl-C in a loop around queue.sh: $got, $(wc -l <"$work/ready") runs"
  wait_for_line $'\tqueue.sh --light bash -c echo x '
  # A signal to a job that still waits, for a slot or for a quiet job, ends it, and its command never
  # runs.
  repo=$a start h1
  repo=$a start h2
  started h1
  started h2
  for name in "INT 2" "TERM 15" "HUP 1"; do
    got=$(SIGNAL=${name% *} READY=$work/err.line SAYS="waiting for a free" ALONE=1 ended_by "$q" touch "$work/ran" 2>"$work/err.line")
    [[ $got == "signal ${name#* }" ]] || fail "a job in line that got SIG${name% *} ended by $got"
  done
  wait_for_line $'\tbuild\t'"$a"$'\t[0-9]+\t0\tqueue.sh touch '
  stop h1
  stop h2
  repo=$a start h3 --quiet
  started h3
  for name in "INT 2" "TERM 15" "HUP 1"; do
    got=$(SIGNAL=${name% *} READY=$work/err.line SAYS="waiting for a job that holds" ALONE=1 ended_by "$q" --light touch "$work/ran" 2>"$work/err.line")
    [[ $got == "signal ${name#* }" ]] || fail "a job behind a quiet one that got SIG${name% *} ended by $got"
  done
  stop h3
  [[ ! -e $work/ran ]] || fail "a job that a signal ended while it waited ran its command"
}

leftovers() {
  local a=$work/a b=$work/b p=${lock%.lock} other gone stuck line n=0
  worktree "$a" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=2/"
  worktree "$b" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=2/"
  sleep 600 &
  other=$!
  true &
  gone=$!
  wait "$gone"
  mkdir -p "$p.jobs" "$p.queue"
  # A build job and a waiting one were killed long ago with their watchers, and a process that is not
  # a job has the pid.
  repo=$a start a1
  started a1
  printf 'build slot 2\t1\tb: old job\n' >"$p.jobs/$other"
  printf '%s\tbuild slot 2\t1\t1\t0\tbuild\t%s\told job\n' "$gone" "$b" >"$p.queue/$other.job"
  printf '%s\twaiting for build slot\t1\t1\t0\tbuild\t%s\told wait\n' "$gone" "$b" >"$p.queue/$other.wait"
  timeout 120 "$a/scripts/queue.sh" true 2>"$work/err.a2" || fail "a killed job's files kept a build out"
  if grep -q "letting a job" "$work/err.a2"; then
    fail "a build let a killed job go first: $(cat "$work/err.a2")"
  fi
  [[ -z $(ls "$p.jobs/$other" "$p.queue/$other".* 2>/dev/null) ]] || fail "a killed job's files stayed"
  wait_for_line $'\tbuild\t'"$b"$'\t0\t-\told job$'
  wait_for_line $'\tbuild\t'"$b"$'\t-\t-\told wait$'
  # Another process has the watcher's pid too, a script from before the records left the same, and a
  # stopped job waits ahead.
  repo=$a start a3
  started a3
  repo=$b start b1
  stuck=$!
  waiting b1 "build: waiting for a free build slot"
  freeze b1 "build slot"
  printf '%s\twaiting for build slot\t1\t1\t0\tbuild\t%s\told wait\n' "$other" "$b" >"$p.queue/$other.wait"
  printf 'build slot 2\t1\told script\n' >"$p.jobs/$other"
  stop a3
  repo=$a start a4
  started a4
  stop a4
  # A waiting job that is killed leaves a line too.
  { kill -KILL "$stuck" && wait "$stuck"; } 2>/dev/null || true
  wait_for_line $'\tbuild\t'"$b"$'\t[0-9]+\t0\tqueue.sh .*/job b1$'
  { kill "$other" && wait "$other"; } 2>/dev/null || true
  stop a1
  # A broken record goes, with no line, and ends no other job.
  for line in "waiting\tbad\t1\t0\tbuild\t$a\tbroken" "light\t1\t08\t0\tlight\t$a\tbroken" "light\t1\t1\t0\tlight\tbroken" ""; do
    n=$((n + 1))
    printf '%s\t%b\n' "$gone" "$line" >"$p.queue/$gone.$n"
  done
  "$a/scripts/queue.sh" --light true || fail "a broken record ended a job"
  [[ -z $(ls "$p.queue/$gone".* 2>/dev/null) ]] || fail "a broken record stayed"
  if grep -E $'broken|\t\t' "$log"; then
    fail "a broken record has a log line"
  fi
  # A server that a dead job left keeps the record locked. With the watcher killed, the next job still
  # counts the job as gone.
  # shellcheck disable=SC2016 # the command expands its own variables
  "$a/scripts/queue.sh" bash -c 'sleep 600 </dev/null >/dev/null 2>&1 4>&- 7>&- 9>&- &
    echo "$!" >"$W/server"
    cut -f 1 "$0/$$".* >"$W/watcher"
    kill -KILL "$(cat "$W/watcher")"' "$p.queue" 2>/dev/null
  soon gone "$(cat "$work/watcher")" || fail "a killed watcher is still there"
  "$a/scripts/queue.sh" --light true
  wait_for_line $'\t-\tqueue.sh bash -c sleep 600 '
  kill "$(cat "$work/server")" || fail "the server did not outlive its job"
  # A job goes on when its record's folder is removed.
  # shellcheck disable=SC2016 # the inner script expands its own variables
  (cd "$a" && bash -euc 'source scripts/check-lock.sh
    check_lock script "script" build
    rm -rf "$0.queue" "$0.jobs"
    check_lock_browser script
    check_lock script "script" build' "$p" 2>"$work/err.removed") ||
    fail "a job ended when its record's folder was removed: $(cat "$work/err.removed")"
}

# without TOOL DIR: fills DIR with every command on the PATH but TOOL.
without() {
  local dir
  local -a path_dirs
  mkdir "$2"
  IFS=: read -ra path_dirs <<<"$PATH"
  for dir in "${path_dirs[@]}"; do
    if [[ -d $dir && $dir == /* ]]; then
      cp -sn "$dir"/* "$2/" 2>/dev/null || true
    fi
  done
  rm -f "$2/$1"
}

settings() {
  local a=$work/a conf=$XDG_CONFIG_HOME/orbe/queue.conf q code got name limit
  # It grows to 150 MB, so a limit that does not hold costs little.
  local -a big=(bash -c 'head -c 150000000 /dev/zero | tail -c 150000000 >/dev/null; echo survived')
  worktree "$a"
  q=$a/scripts/queue.sh
  mkdir -p "${conf%/*}"

  # The file sets the cores of a slot, and the environment goes before it.
  echo ORBE_CHECK_SLOT_CORES=1 >"$conf"
  repo=$a start c1
  started c1
  [[ $(cat "$work/env.c1") == "1|1|"* ]] || fail "a slot of one core ran with '$(cat "$work/env.c1")'"
  if command -v taskset >/dev/null 2>&1 && [[ $(nproc) -ge 2 ]]; then
    [[ $(cat "$work/cpus.c1") =~ ^[0-9]+$ ]] || fail "a slot of one core ran on CPUs '$(cat "$work/cpus.c1")'"
  fi
  stop c1
  # shellcheck disable=SC2016 # the job expands its own variables
  got=$(ORBE_CHECK_SLOT_CORES=5000 "$q" bash -c 'echo "$CARGO_BUILD_JOBS|$NEXTEST_TEST_THREADS"' 2>"$work/err.many")
  [[ $got == "5000|5000" ]] || fail "a slot of 5000 cores ran with '$got'"
  said many "build slot 1 runs unpinned"
  code=0
  ORBE_CHECK_SLOT_CORES=two "$q" true 2>"$work/err.two" || code=$?
  [[ $code -eq 2 ]] || fail "a wrong number of cores exited $code, not 2"

  # Without systemd-run, a limit changes nothing.
  echo ORBE_CHECK_SLOT_MEMORY=60M >"$conf"
  without systemd-run "$work/none"
  got=$(PATH=$work/none "$q" "${big[@]}" 2>"$work/err.none") || fail "a job without systemd-run failed"
  [[ $got == survived ]] || fail "a job without systemd-run printed '$got'"
  if grep -q memory "$work/err.none"; then
    fail "a job without systemd-run said: $(cat "$work/err.none")"
  fi
  # Where systemd-run cannot set the limit, the job runs and says so.
  printf '#!/bin/sh\nexit 1\n' >"$work/none/systemd-run"
  chmod +x "$work/none/systemd-run"
  PATH=$work/none "$q" true 2>"$work/err.refused" || fail "a job whose limit could not be set failed"
  said refused "runs without its memory limit, since systemd-run could not set 60M"

  "$q" true 2>"$work/err.probe"
  if grep -q "without its memory limit" "$work/err.probe" || ! command -v systemd-run >/dev/null 2>&1; then
    echo "scripts/check-lock.test.sh: systemd-run cannot set a memory limit here, so its tests did not run" >&2
    return 0
  fi
  # Over the limit, the whole job ends, and the last line says why.
  code=0
  got=$("$q" "${big[@]}" 2>"$work/err.over") || code=$?
  [[ $code -eq 137 && -z $got ]] || fail "a job over its limit exited $code and printed '$got'"
  [[ $(grep -vc "runs unpinned" "$work/err.over") == 1 ]] || fail "a job over its limit said: $(cat "$work/err.over")"
  said over "the memory limit of 60M stopped this build job"
  # An empty value turns the limit off, and a light job has none.
  got=$(ORBE_CHECK_SLOT_MEMORY='' "$q" "${big[@]}" 2>/dev/null) || true
  [[ $got == survived ]] || fail "a job with its limit turned off printed '$got'"
  got=$("$q" --light "${big[@]}" 2>/dev/null) || true
  [[ $got == survived ]] || fail "a light job printed '$got'"

  # Under it, the command has its input, folder, arguments, CPUs, slice and exit code as without.
  mkdir "$work/folder"
  # shellcheck disable=SC2016 # the job expands its own variables
  name='read -r line; echo "$line|$PWD|$1|$(taskset -cp $$ 2>/dev/null | sed "s/.*: //")"; sed "s|/[^/]*$||" /proc/self/cgroup; exit 3'
  for limit in "" 60M; do
    code=0
    # shellcheck disable=SC2016 # the argument must arrive as it is
    (cd "$work/folder" && ORBE_CHECK_SLOT_MEMORY=$limit "$q" bash -c "$name" _ '$HOME ${HOME} %h' <<<input) \
      >"$work/out.$limit" 2>"$work/err.under" || code=$?
    [[ $code -eq 3 ]] || fail "a job under the limit '$limit' that exits 3 exited $code"
    if grep -v "runs unpinned" "$work/err.under"; then
      fail "a job under the limit '$limit' said that"
    fi
  done
  [[ $(cat /proc/self/cgroup) != */session-*.scope* ]] || sed -i '2,$d' "$work/out." "$work/out.60M"
  cmp "$work/out." "$work/out.60M" || fail "the limit changed the job: $(cat "$work/out." "$work/out.60M")"
  code=0
  "$q" "$work/missing" 2>/dev/null || code=$?
  [[ $code -eq 127 ]] || fail "a missing command under a limit exited $code, not 127"
  # A SIGKILL the job sends itself is not the limit's.
  code=0
  # shellcheck disable=SC2016 # the job expands its own variable
  "$q" bash -c 'kill -KILL $$' 2>"$work/err.killed" || code=$?
  [[ $code -eq 137 ]] || fail "a job that killed itself exited $code, not 137"
  if grep -q "memory limit" "$work/err.killed"; then
    fail "a job that killed itself said: $(cat "$work/err.killed")"
  fi

  if ! command -v python3 >/dev/null 2>&1; then
    return 0
  fi
  # Ctrl-C ends a loop around it, a command that handles Ctrl-C exits as it likes, and a signal to
  # queue.sh alone ends its command.
  # shellcheck disable=SC2016 # the loop expands its own variables
  got=$(SIGNAL=INT READY=$work/ready ended_by bash -c 'for i in 1 2; do
      "$0" bash -c '\''echo x >>"$READY"; exec sleep 30'\''
    done' "$q" 2>/dev/null)
  [[ $got == "signal 2" && $(wc -l <"$work/ready") == 1 ]] || fail "Ctrl-C in a loop under a limit: $got"
  # shellcheck disable=SC2016 # the job expands its own variables
  got=$(SIGNAL=INT READY=$work/ready2 ended_by "$q" bash -c 'trap "exit 5" INT
    touch "$READY"; while :; do sleep 0.1; done' 2>/dev/null)
  [[ $got == "exit 5" ]] || fail "a job under a limit that handles Ctrl-C ended by $got"
  for name in TERM HUP KILL; do
    # shellcheck disable=SC2016 # the job expands its own variables
    SIGNAL=$name READY=$work/ready.$name ALONE=1 ended_by "$q" bash -c 'trap "touch $READY.gone; exit" TERM
      touch "$READY"; while :; do sleep 0.1; done' >/dev/null 2>&1
    wait_for "$work/ready.$name.gone" || fail "SIG$name to queue.sh under a limit left its command running"
  done
}

# With a part's name, this run is that part. Without one, it starts all of them beside the rest.
parts=()
case ${1:-} in
  turns | log_lines | browsers | signals | leftovers | settings)
    "$1"
    exit 0
    ;;
esac
for part in turns log_lines browsers signals leftovers settings; do
  scripts/check-lock.test.sh "$part" &
  parts+=($!)
  pids+=($!)
done

# Two build jobs run together, and a third waits for a slot and names the two it waits for.
start b1
start b2
started b1
started b2
start b3
waiting b3 "build: waiting for a free build slot"
said b3 "build: waiting for a free build slot"
said b3 "build slot 1"
said b3 "build slot 2"

# Light jobs run beside the builds.
start l1 --light
start l2 --light
started l1
started l2

# Each slot has its own viewer port, and builds get 4 cargo jobs and 4 test threads.
IFS='|' read -r jobs threads port1 held <"$work/env.b1"
[[ $jobs == 4 && $threads == 4 && $held == build ]] || fail "b1 ran with '$(cat "$work/env.b1")'"
IFS='|' read -r _ _ port2 _ <"$work/env.b2"
[[ $port1 =~ ^41[78]4$ && $port2 =~ ^41[78]4$ && $port1 != "$port2" ]] ||
  fail "the two slots got ports $port1 and $port2, not 4174 and 4184"
if command -v node >/dev/null 2>&1; then
  IFS='|' read -r jobs _ lport held <"$work/env.l1"
  [[ -z $jobs && $held == light ]] || fail "l1 ran with '$(cat "$work/env.l1")'"
  [[ $lport =~ ^[0-9]+$ && $lport != 4174 && $lport != 4184 ]] || fail "a light job got viewer port '$lport'"
fi

# The two slots run on disjoint blocks of four of the CPUs the test may use, and a light job
# runs on all of them. Without taskset or eight CPUs, each build job says once that it runs
# unpinned.
# cpus LIST: prints each CPU of a list such as 0-3,8, one a line.
cpus() {
  local part
  for part in ${1//,/ }; do
    seq "${part%-*}" "${part#*-}"
  done
}
cpu_count() { cpus "$1" | wc -l; }
all_cpus=""
if command -v taskset >/dev/null 2>&1; then
  all_cpus=$(taskset -cp $$ | sed 's/.*: //')
fi
if [[ -n $all_cpus && $(cpu_count "$all_cpus") -ge 8 ]]; then
  cpus1=$(cat "$work/cpus.b1")
  cpus2=$(cat "$work/cpus.b2")
  [[ $(cpu_count "$cpus1") == 4 && $(cpu_count "$cpus2") == 4 ]] ||
    fail "the build slots ran on CPUs '$cpus1' and '$cpus2', not four each"
  [[ $({ cpus "$cpus1"; cpus "$cpus2"; } | sort -u | wc -l) == 8 ]] ||
    fail "the build slots share CPUs: '$cpus1' and '$cpus2'"
  [[ $(cat "$work/cpus.l1") == "$all_cpus" ]] || fail "a light job ran on CPUs '$(cat "$work/cpus.l1")', not '$all_cpus'"
  if grep -q "runs unpinned" "$work/err.b1"; then
    fail "b1 ran pinned but said: $(cat "$work/err.b1")"
  fi
else
  said b1 "build slot [12] runs unpinned"
  [[ $(grep -c "runs unpinned" "$work/err.b1") == 1 ]] || fail "b1 said more than once that it runs unpinned"
fi

stop b1
started b3

# A quiet job waits for the running jobs and keeps new ones of every class out.
start q1 --quiet
waiting q1 "quiet: no new job starts now"
said q1 "quiet: no new job starts now"
start b4
start l3 --light
waiting b4 "build: waiting for a quiet job"
waiting l3 "light: waiting for a quiet job"
said b4 "build: waiting for a quiet job"
said l3 "light: waiting for a quiet job"
stop b2
stop b3
stop l1
waiting q1
stop l2
started q1
# It runs alone.
waiting b4
waiting l3
stop q1
started b4
started l3
stop b4
stop l3

# A build job with CARGO_BUILD_JOBS set keeps it.
CARGO_BUILD_JOBS=7 start b5
started b5
IFS='|' read -r jobs threads _ <"$work/env.b5"
[[ $jobs == 7 && $threads == 4 ]] || fail "CARGO_BUILD_JOBS=7 ran with '$(cat "$work/env.b5")'"

# A nested build call inside a build job does not wait for a slot, and a quiet call exits 2.
start b6
started b6
set +e
ORBE_CHECK_LOCK_HELD=build "$repo/scripts/queue.sh" true 2>/dev/null
code_build=$?
ORBE_CHECK_LOCK_HELD=build "$repo/scripts/queue.sh" --quiet true 2>"$work/err.nested"
code_quiet=$?
set -e
[[ $code_build -eq 0 ]] || fail "a nested build call exited $code_build"
[[ $code_quiet -eq 2 ]] || fail "a quiet call inside a build job exited $code_quiet, not 2"
said nested "inside a build job"
stop b5
stop b6

# A quiet job waits for an older script that holds the whole lock, and names it.
start_old o1
started o1
start q2 --quiet
waiting q2 "o1 (old script)"
said q2 "o1 (old script)"
stop o1
started q2
stop q2

# A script from before the classes that waits for the lock goes before new jobs, so a stream
# of light and build jobs cannot keep it out.
start l4 --light
started l4
start_old o2
if [[ -r /proc/locks ]]; then
  soon grep -Eq -- "-> FLOCK .*:$(stat -c %i "$lock") " /proc/locks || fail "o2 does not wait for the lock"
fi
waiting o2
start l5 --light
start b7
waiting l5 "letting a script from before the job classes"
waiting b7 "letting a script from before the job classes"
said l5 "letting a script from before the job classes"
said b7 "letting a script from before the job classes"
stop l4
started o2
waiting l5
stop o2
started l5
started b7
stop l5
stop b7

# A script that frees its build slot runs on as a light job on the CPUs it had before.
if [[ -n $all_cpus && $(cpu_count "$all_cpus") -ge 8 ]]; then
  # shellcheck disable=SC2016 # the inner script expands its own variables
  (cd "$repo" && bash -c '
    source scripts/check-lock.sh
    check_lock release release build
    taskset -cp $BASHPID | sed "s/.*: //" >"$W/cpus.held"
    check_lock_release_slot
    taskset -cp $BASHPID | sed "s/.*: //" >"$W/cpus.freed"')
  [[ $(cpu_count "$(cat "$work/cpus.held")") == 4 ]] || fail "a build script ran on CPUs '$(cat "$work/cpus.held")'"
  [[ $(cat "$work/cpus.freed") == "$all_cpus" ]] ||
    fail "a script that freed its slot ran on CPUs '$(cat "$work/cpus.freed")', not '$all_cpus'"
fi

# Without taskset a build job runs unpinned and says so once.
bin=$work/no-taskset
without taskset "$bin"
PATH=$bin "$repo/scripts/queue.sh" true 2>"$work/err.no-taskset" ||
  fail "a build job without taskset failed: $(cat "$work/err.no-taskset")"
said no-taskset "build slot 1 runs unpinned, since taskset is not installed"
[[ $(grep -c "runs unpinned" "$work/err.no-taskset") == 1 ]] ||
  fail "a build job without taskset said more than once that it runs unpinned"

for pid in "${parts[@]}"; do
  wait "$pid"
done

echo "scripts/check-lock.test.sh: ok"
