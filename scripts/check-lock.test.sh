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
  echo "scripts/check-lock.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts"
sed "s|/tmp/orbe-check-|$work/check-|g" scripts/check-lock.sh >"$repo/scripts/check-lock.sh"
cp scripts/queue.sh scripts/site-port.sh "$repo/scripts/"
lock=$work/check-${UID:-$(id -u)}.lock

# A job notes its start and its environment, waits until told to stop, and notes its end.
cat >"$work/job" <<'EOF'
#!/usr/bin/env bash
touch "$W/start.$1"
echo "${CARGO_BUILD_JOBS:-}|${NEXTEST_TEST_THREADS:-}|${ORBE_VIEWER_PORT:-}|${ORBE_CHECK_LOCK_HELD:-}" >"$W/env.$1"
if command -v taskset >/dev/null 2>&1; then
  taskset -cp $$ | sed 's/.*: //' >"$W/cpus.$1"
fi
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

echo "scripts/check-lock.test.sh: ok"
