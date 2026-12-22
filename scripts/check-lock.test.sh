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
# Three parts run beside those, each with lock files of its own, and alone as
# `scripts/check-lock.test.sh turns`, `log_lines` or `browsers`. The first proves whose turn a
# free slot is when two worktrees wait. The second proves the job log, for jobs that end, fail and
# are killed. The third proves that one browser suite runs at a time, beside builds and light jobs.
# Each job is a short wait on a file in place of real work. The test takes its own lock files,
# so it never waits behind a real job.
set -euo pipefail
cd "$(dirname "$0")/.."
unset CI ORBE_CHECK_LOCK_HELD CARGO_BUILD_JOBS NEXTEST_TEST_THREADS ORBE_VIEWER_PORT ORBE_CHECK_BUILD_SLOTS

work=$(mktemp -d)
repo=$work/repo
export W=$work
pids=()
cleanup() {
  touch "$work/stop.all"
  local pid
  for pid in "${pids[@]}"; do
    wait "$pid" 2>/dev/null || true
  done
  rm -rf "$work"
}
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
export XDG_CACHE_HOME=$work/cache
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
}

# An older script holds .lock exclusively, as scripts/check-lock.sh did before the classes.
start_old() {
  local name=$1
  # shellcheck disable=SC2016 # the inner script expands its own arguments
  flock -x "$lock" bash -c '
    printf "%s (old script) since now\n" "$1" >"${2%.lock}.holder"
    exec "$W/job" "$1"' _ "$name" "$lock" 2>"$work/err.$name" &
  pids+=($!)
}

started() { wait_for "$work/start.$1" || fail "$1 did not start"; }
stop() {
  touch "$work/stop.$1"
  wait_for "$work/end.$1" || fail "$1 did not end"
}
# waiting NAME [TEXT]: NAME has not started. With TEXT, once NAME printed it, which a job
# prints as it starts to wait, and a moment after. Without, after a second and a half, longer
# than the second a waiting job sleeps between tries.
waiting() {
  if [[ $# -gt 1 ]]; then
    local _
    for _ in $(seq 200); do
      grep -q -- "$2" "$work/err.$1" 2>/dev/null && break
      sleep 0.05
    done
    sleep 0.3
  else
    sleep 1.5
  fi
  [[ ! -e $work/start.$1 ]] || fail "$1 started, but it should wait"
}
said() { grep -q -- "$2" "$work/err.$1" || fail "$1 did not print '$2': $(cat "$work/err.$1")"; }
wait_for() {
  local _
  for _ in $(seq 100); do
    [[ -e $1 ]] && return 0
    sleep 0.1
  done
  return 1
}

turns() {
  local a=$work/a b=$work/b stuck
  worktree "$a" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=2/"
  worktree "$b" "s/^_check_lock_turn_s=.*/_check_lock_turn_s=2/"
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
  stuck=$!
  waiting a4 "build: waiting for a free build slot"
  kill -STOP "$stuck"
  repo=$b start b4
  waiting b4 "build: waiting for a free build slot"
  stop b2
  started b4
  said b4 "build: letting a job of another worktree"
  kill -CONT "$stuck"
  stop b3
  started a4
  stop a4
  stop b4
  # The line of a job says how long it waited and which worktree it was of.
  wait_for_line $'\tbuild\t'"$a"$'\t[1-9][0-9]*\t[0-9]+\t0\tqueue.sh .*/job a3$'
}

# wait_for_line REGEX: a line of the log matches within a few seconds.
wait_for_line() {
  local _
  for _ in $(seq 50); do
    grep -Eqs -- "$1" "$log" && return 0
    sleep 0.1
  done
  fail "no log line matches '$1': $(cat "$log" 2>&1)"
}

log_lines() {
  local a=$work/a pid code n
  worktree "$a"
  # A build job that runs unpinned says so, which the other tests read.
  exec 3>&2 2>"$work/err.log_lines"
  # The exit code is the command's, and it reads the caller's input.
  code=0
  # shellcheck disable=SC2016 # the command expands its own variable
  "$a/scripts/queue.sh" bash -c 'read -r line; [[ $line == input ]] && exit 3' <<<input || code=$?
  [[ $code -eq 3 ]] || fail "a command that exits 3 made queue.sh exit $code"
  wait_for_line $'^[0-9]{4}-[0-9-]+T[0-9:]+[+-][0-9]{4}\tbuild\t'"$a"$'\t[0-9]+\t[0-9]+\t3\tqueue.sh bash -c '
  # A SIGTERM to queue.sh alone ends the command, and the code says so.
  repo=$a start t1 --light
  pid=$!
  started t1
  kill -TERM "$pid"
  code=0
  wait "$pid" || code=$?
  [[ $code -eq 143 ]] || fail "a job ended by SIGTERM exited $code, not 143"
  wait_for_line $'\tlight\t'"$a"$'\t[0-9]+\t[0-9]+\t143\tqueue.sh --light .*/job t1$'
  # A killed job writes nothing. The next job logs it.
  repo=$a start k1
  pid=$!
  started k1
  { kill -KILL "$pid" && wait "$pid"; } 2>/dev/null || true
  "$a/scripts/queue.sh" --light true
  wait_for_line $'\tbuild\t'"$a"$'\t[0-9]+\t-\tkilled\tqueue.sh .*/job k1$'
  # A script that sources the lock logs its exit code and runs its cleanup. One that SIGTERM ends
  # while a command runs reads `killed`.
  cat >"$work/script" <<'EOS'
#!/usr/bin/env bash
set -euo pipefail
cd "$1"
source scripts/check-lock.sh
check_lock script "script $2" build
check_lock_on_exit touch "$W/cleaned.$2"
check_lock_release_slot
[[ -z ${ORBE_VIEWER_PORT:-} ]]
check_lock script "script $2" build
[[ -n ${ORBE_VIEWER_PORT:-} ]]
check_lock_release_slot
touch "$W/start.$2"
"${@:3}"
EOS
  code=0
  bash "$work/script" "$a" s1 bash -c 'exit 4' || code=$?
  [[ $code -eq 4 && -e $work/cleaned.s1 ]] || fail "a script that failed exited $code: $(ls "$work")"
  wait_for_line $'\tbuild\t'"$a"$'\t[0-9]+\t[0-9]+\t4\tscript s1$'
  bash "$work/script" "$a" s2 sleep 3 &
  pid=$!
  started s2
  sleep 0.3
  { kill -TERM "$pid" && wait "$pid"; } 2>/dev/null || true
  [[ -e $work/cleaned.s2 ]] || fail "a script that SIGTERM ended did not clean up"
  wait_for_line $'\tkilled\tscript s2$'
  [[ $(grep -c $'\tscript s1$' "$log") == 1 ]] || fail "a script that took two slots has more than one line"
  # Jobs that end together each add a whole line.
  for n in $(seq 12); do
    "$a/scripts/queue.sh" --light true "together $n" &
    pids+=($!)
  done
  for n in $(seq 12); do
    wait_for_line "true together $n\$"
  done
  [[ $(awk -F '\t' 'NF != 7' "$log" | wc -l) == 0 ]] || fail "a log line has not 7 fields: $(cat "$log")"
  # The file keeps its last lines, and a log that cannot be written stops nothing.
  sed -i -e 's/^_check_lock_log_bytes=.*/_check_lock_log_bytes=500/' \
    -e 's/^_check_lock_log_lines=.*/_check_lock_log_lines=5/' "$a/scripts/check-lock.sh"
  "$a/scripts/queue.sh" --light true last
  [[ $(wc -l <"$log") == 6 && $(tail -n 1 "$log") == *"true last" ]] || fail "the log was not shortened: $(cat "$log")"
  exec 2>&3 3>&-
  XDG_CACHE_HOME=/dev/null "$a/scripts/queue.sh" --light true 2>"$work/err.nolog" ||
    fail "a job failed without its log"
  [[ ! -s $work/err.nolog ]] || fail "a job without its log said: $(cat "$work/err.nolog")"
}

browsers() {
  local a=$work/a b=$work/b code
  worktree "$a"
  worktree "$b"
  # One suite runs, at a lower priority. Builds and light jobs run beside it.
  repo=$a start s1 --browser
  started s1
  [[ $(cat "$work/nice.s1") == 10 ]] || fail "a browser suite ran at nice $(cat "$work/nice.s1"), not 10"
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
  stop b1
  stop b2
  stop l1
  repo=$b start q1 --quiet
  waiting q1 "quiet: no new job starts now"
  stop s1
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
  stop s3
  code=0
  "$a/scripts/queue.sh" --browser "$a/scripts/queue.sh" true 2>"$work/err.inside" || code=$?
  [[ $code -eq 2 ]] || fail "a build inside a browser job exited $code, not 2"
  said inside "inside a queue.sh --browser job"
}

# With a part's name, this run is that part. Without one, it starts both beside the rest.
case ${1:-} in
  turns | log_lines | browsers)
    "$1"
    exit 0
    ;;
esac
parts=()
for part in turns log_lines browsers; do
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
mkdir "$bin"
IFS=: read -ra path_dirs <<<"$PATH"
for dir in "${path_dirs[@]}"; do
  if [[ -d $dir && $dir == /* ]]; then
    cp -sn "$dir"/* "$bin/" 2>/dev/null || true
  fi
done
rm -f "$bin/taskset"
PATH=$bin "$repo/scripts/queue.sh" true 2>"$work/err.no-taskset" ||
  fail "a build job without taskset failed: $(cat "$work/err.no-taskset")"
said no-taskset "build slot 1 runs unpinned, since taskset is not installed"
[[ $(grep -c "runs unpinned" "$work/err.no-taskset") == 1 ]] ||
  fail "a build job without taskset said more than once that it runs unpinned"

for pid in "${parts[@]}"; do
  wait "$pid"
done

echo "scripts/check-lock.test.sh: ok"
