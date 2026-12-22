#!/usr/bin/env bash
# Shared turn-taking lock for heavy local work, in three classes, shared by every worktree of
# one user:
#
#   build  Compiles and test suites. Two run at once, each in its own slot. Each slot owns a
#          block of four cores, and its job and every process the job starts run only on them,
#          so a job that starts more work than that cannot take the machine. Slot 1 runs on the
#          first four CPUs the job may use and slot 2 on the next four, and the rest stay free.
#          Each job gets CARGO_BUILD_JOBS=4 and NEXTEST_TEST_THREADS=4 unless the caller set
#          them, and ORBE_VIEWER_PORT 4174 in slot 1 or 4184 in slot 2 unless the caller set it,
#          so two viewer suites can serve at once. It waits only for a slot and for quiet jobs.
#          Where taskset(1) is not installed, or the job may use fewer CPUs than the slots
#          need, it runs unpinned and says so once.
#   light  A run of something already built, such as `orbe run`, `orbe test`, `orbe-run` or a
#          dev server. Any number run at once, beside builds. It waits only for quiet jobs. One
#          that drives a browser also waits for the browser suite ahead of it.
#   quiet  Anything that times speed. It closes a gate so no new job of any class starts, waits
#          for the running ones to finish, then runs alone, with every core.
#
# Board and hardware sessions and read-only commands take no lock.
#
# A browser suite is a light job, because Chromium's software drawing threads choose their own
# CPUs and leave a slot's. They would fill every core, so one suite drives a browser at a time
# and the others wait. A suite's script builds in a slot, then calls check_lock_browser, which
# frees the slot and waits for that turn, and runs the browser under `nice -n 10`. It lets the
# turn go before it takes a slot again. `scripts/queue.sh --browser` is the same for any other
# command that drives one. `nice` ranks a suite only against its own session's processes. On
# Linux the kernel shares the CPUs between sessions first.
#
# Waiting build jobs take turns. When a slot is free, the job whose worktree holds the fewest
# slots goes first, and among those the one that has waited longest. So a worktree gets a second
# slot only while no job of another worktree waits. A job that is let ahead and does not take the
# free slot within 10 s, such as a stopped one, loses its turn, so no job waits for ever.
#
# Each job adds one line to ${XDG_CACHE_HOME:-~/.cache}/orbe/queue.log when it ends, with tabs
# between its fields. With neither variable set it adds none:
#
#   end time, class, worktree, seconds waited, seconds run, exit code, command
#
# The class is the one the job took first, so a browser suite is a build job. The exit code reads
# `killed` for a job a signal ended before it could give one. A job that SIGKILL ended cannot write
# its line, so a later job does once all it started is gone, with `-` for the seconds nobody
# counted. One that SIGKILL ended while it waited for anything but a build slot leaves no line.
# bash before 5.2 cannot tell a script that ended well from one a signal ended, so there the code
# of both reads `-`. Past 2 MB the file keeps its last 5,000 lines. To read the last jobs, and the
# longest waits:
#
#   tail -n 20 ~/.cache/orbe/queue.log | column -t -s $'\t'
#   sort -t $'\t' -k 4,4nr ~/.cache/orbe/queue.log | head -n 20 | column -t -s $'\t'
#
# Sourced by every script that builds Rust or wasm, drives a browser or times the engine and
# that people start on their own: scripts/check.sh, check-speed.sh, check-wasm.sh,
# check-site.sh, check-viewer-e2e.sh, check-block.sh, check-headed.sh, check-engines.sh,
# wasm.sh, site.sh, compare-throughput.sh, run-hashes.sh, main-baseline.sh, compare-runs.sh,
# release-build.sh, diff-esp32s3.sh, packages/engine/scripts/wasi-check.sh,
# packages/scene/scripts/wasi-check.sh and packages/render/scripts/wasi-check.sh.
# scripts/queue.sh takes it for any other command.
#
# It uses flock(1) on files named /tmp/orbe-check-<uid>.*. Every job holds `.lock` on FD 9,
# shared for light and build and exclusive for quiet. A build job also holds `.slot1` or
# `.slot2` on FD 7, and pins the process that took it with `taskset -p`, so all it starts
# later runs on the slot's cores. The one browser suite holds `.browser` on FD 4. A light or
# build job takes `.gate` shared on its way in, and a quiet job takes it exclusively while it
# waits, so new jobs queue behind it. Child processes inherit these and keep the lock until they
# all exit, so a command that can leave a server or a browser behind runs with
# `4>&- 7>&- 9>&-`. Each job writes its class, start time, command and worktree to
# `.jobs/<pid>`, and a waiting job prints those of the running ones. A job that waits for a slot
# writes the same to `.waiting/<pid>`, with when it asked, and removes it once it has one. Scripts
# from before `.waiting` and `.browser` wait for neither, so they run beside these.
#
# Only a held lock proves that a job lives, since another process can have the pid of a killed one.
# So each job holds `.jobs/.<pid>`, on a descriptor bash picks, and its files count for nothing once
# that lock is free. A slot is taken while its own lock is held, whatever the files say.
#
# Scripts from before the classes take `.lock` exclusively and write `.holder`. They still run
# alone: they wait for every job of every class, and no job starts while one runs. A light or
# build job also waits to start while one of them waits for `.lock`, so a stream of shared
# holders cannot keep it out. That check reads /proc/locks, so it works on Linux only.
#
# A nested call, seen through ORBE_CHECK_LOCK_HELD, skips the lock when its class is no higher
# than the one held (light, then build, then quiet). A build call inside a light job takes a
# build slot. A quiet call inside a light or build job exits 2, since it would wait for its own
# job to end. So does a build call inside `queue.sh --browser`, whose slot could be held by a job
# that waits for the browser. Skips locking in CI or where flock is not installed.
#
# The log line comes from an EXIT trap, so a script that sources this sets its own cleanup with
# check_lock_on_exit in place of `trap ... EXIT`, and does not end in `exec`.

# Call from the repo root after validating arguments:
#   check_lock <script> <label> [light|build|quiet]
# The class defaults to build.
check_lock() {
  local script=$1 label=$2 class=${3:-build}
  case $class in
    light | build | quiet) ;;
    *)
      echo "${script}: check_lock: unknown class ${class}" >&2
      exit 2
      ;;
  esac

  if [[ -n ${CI:-} ]]; then
    return 0
  fi

  _check_lock_prefix="/tmp/orbe-check-${UID:-$(id -u)}"
  _check_lock_said=""
  label=$(printf '%s' "$label" | tr -s '\n\t ' '   ' | cut -c 1-160)
  _check_lock_label=$label

  local held=${ORBE_CHECK_LOCK_HELD:-}
  if [[ -n $held ]]; then
    # A script from before the classes sets 1, and it held the whole lock.
    case $held in
      light | build | quiet) ;;
      *) held=quiet ;;
    esac
    if (($(_check_lock_rank "$class") <= $(_check_lock_rank "$held"))); then
      return 0
    fi
    if [[ $class == quiet ]]; then
      echo "${script}: times speed, so it runs alone as a quiet job, but it was started inside a ${held} job and would wait for that job to end. Run it on its own, or the whole command with scripts/queue.sh --quiet." >&2
      exit 2
    fi
    if [[ -n ${ORBE_CHECK_BROWSER_HELD:-} && -z ${_check_lock_browser:-} ]]; then
      echo "${script}: it builds, but it was started inside a queue.sh --browser job, which could wait for ever for a build slot. Run it on its own, or pass it --no-build." >&2
      exit 2
    fi
    _check_lock_browser_done
    _check_lock_slots || exit 2
    _check_lock_ask "$class"
    until _check_lock_take_turn "$script"; do
      sleep 1
    done
    _check_lock_got
    _check_lock_build_env "$script"
    _check_lock_note "build slot ${_check_lock_slot}" "$label"
    export ORBE_CHECK_LOCK_HELD=build
    return 0
  fi

  if ! command -v flock >/dev/null 2>&1; then
    echo "${script}: flock is not installed; running without the check lock" >&2
    export ORBE_CHECK_LOCK_HELD=quiet
    return 0
  fi

  if ! { exec 9>>"${_check_lock_prefix}.lock"; } 2>/dev/null; then
    echo "${script}: cannot open check lock ${_check_lock_prefix}.lock; remove it and re-run" >&2
    exit 1
  fi

  if [[ $class == build ]]; then
    _check_lock_slots || exit 2
  fi
  _check_lock_ask "$class"
  case $class in
    light)
      _check_lock_enter "$script" light
      _check_lock_got
      _check_lock_note light "$label"
      ;;
    build)
      while :; do
        _check_lock_enter "$script" build
        if _check_lock_take_turn "$script"; then
          break
        fi
        flock -u 9
        sleep 1
      done
      _check_lock_got
      _check_lock_build_env "$script"
      _check_lock_note "build slot ${_check_lock_slot}" "$label"
      ;;
    quiet)
      exec 6>>"${_check_lock_prefix}.gate"
      if ! flock -n -x 6; then
        _check_lock_say gate "$script" "quiet: waiting for the quiet job ahead of it, or for jobs passing the gate. Running:"
        flock -x 6
      fi
      if ! flock -n -x 9; then
        _check_lock_say quiet "$script" "quiet: no new job starts now; waiting for the running ones to finish:"
        flock -x 9
      fi
      exec 6>&-
      _check_lock_got
      _check_lock_note quiet "$label"
      ;;
  esac
  _check_lock_owner=1
  local tmp="${_check_lock_prefix}.holder.$$"
  printf '%s (%s) [%s] since %s\n' "$PWD" "$label" "$class" "$(date '+%Y-%m-%d %H:%M:%S %Z')" >"$tmp"
  mv -f "$tmp" "${_check_lock_prefix}.holder"
  export ORBE_CHECK_LOCK_HELD=$class
}

# After its compile, a script that took the build class runs on as a light job, on the CPUs
# it had before, and frees its slot for another build. It does nothing when the slot is not
# this script's.
check_lock_release_slot() {
  if [[ -z ${_check_lock_slot:-} ]]; then
    return 0
  fi
  if [[ -n ${_check_lock_cpus_before:-} ]]; then
    taskset -cp "$_check_lock_cpus_before" "$BASHPID" >/dev/null 2>&1 || true
    _check_lock_cpus_before=""
  fi
  exec 7>&-
  _check_lock_slot=""
  if [[ -n ${_check_lock_set_port:-} ]]; then
    unset ORBE_VIEWER_PORT
    _check_lock_set_port=""
  fi
  export ORBE_CHECK_LOCK_HELD=light
  if [[ -n ${_check_lock_owner:-} ]]; then
    _check_lock_note light "${_check_lock_label}"
  else
    rm -f "${_check_lock_prefix}.jobs/${BASHPID}"
  fi
}

# check_lock_browser <script>: frees this script's build slot and waits until no other suite drives
# a browser. The turn lasts until the script ends or takes a slot again. A suite inside a quiet
# job has the machine to itself and takes no turn.
check_lock_browser() {
  local script=$1
  check_lock_release_slot
  if [[ -n ${CI:-} || -n ${ORBE_CHECK_BROWSER_HELD:-} ]]; then
    return 0
  fi
  case ${ORBE_CHECK_LOCK_HELD:-} in
    light | build) ;;
    *) return 0 ;;
  esac
  if [[ -n ${_check_lock_class:-} ]]; then
    _check_lock_ask "$_check_lock_class"
  fi
  exec 4>>"${_check_lock_prefix}.browser"
  if ! flock -n -x 4; then
    # A quiet job need not wait for the suites in line, only for the one that runs.
    if [[ -n ${_check_lock_owner:-} ]]; then
      rm -f "${_check_lock_prefix}.jobs/${BASHPID}"
      flock -u 9
    fi
    _check_lock_say browser "$script" "light: waiting for the browser suite ahead of it. Running:"
    flock -x 4
    if [[ -n ${_check_lock_owner:-} ]]; then
      _check_lock_enter "$script" light
    fi
  fi
  if [[ -n ${_check_lock_class:-} ]]; then
    _check_lock_got
    _check_lock_note browser "$_check_lock_label"
  fi
  _check_lock_browser=1
  export ORBE_CHECK_BROWSER_HELD=1
}

_check_lock_browser_done() {
  if [[ -n ${_check_lock_browser:-} ]]; then
    exec 4>&-
    _check_lock_browser=""
    unset ORBE_CHECK_BROWSER_HELD
  fi
}

# Lets go of what this script took, so it can take another class, such as quiet after a build.
# It does nothing to a lock an outer job holds. The log gets a line for the part that ends here,
# and another for what the script takes next.
check_lock_release() {
  check_lock_release_slot
  _check_lock_browser_done
  if [[ -z ${_check_lock_owner:-} ]]; then
    return 0
  fi
  _check_lock_end 0
  exec 9>&-
  _check_lock_owner=""
  unset ORBE_CHECK_LOCK_HELD
}

# check_lock_on_exit <command> [args...] runs the command when this shell exits, as a trap on EXIT
# would, and keeps the job's log line. A second call replaces the command.
check_lock_on_exit() {
  _check_lock_cleanup=("$@")
  _check_lock_cleanup_pid=$BASHPID
  trap '_check_lock_exit $?' EXIT
}

# Starts the clock on a wait for class $1, and has this shell log its job when it exits. A
# script that takes a slot again is still one job, of the class it took first.
_check_lock_ask() {
  local alive="${_check_lock_prefix}.jobs/.${BASHPID}"
  if [[ ${_check_lock_alive:-} != "$alive" ]]; then
    mkdir -p "${_check_lock_prefix}.jobs" "${_check_lock_prefix}.waiting"
    # Before it holds the lock, so what a killed job with this pid left goes too.
    _check_lock_jobs >/dev/null
    exec {_check_lock_fd}>"$alive"
    flock "$_check_lock_fd"
    _check_lock_alive=$alive
  fi
  _check_lock_asked=$(date +%s)
  _check_lock_queued=""
  if [[ -z ${_check_lock_class:-} ]]; then
    _check_lock_class=$1
    _check_lock_start=$_check_lock_asked
    _check_lock_waited=0
    _check_lock_worktree=$(pwd -P)
  fi
  trap '_check_lock_exit $?' EXIT
}

# Stops that clock.
_check_lock_got() {
  _check_lock_waited=$((_check_lock_waited + $(date +%s) - _check_lock_asked))
  _check_lock_asked=""
  rm -f "${_check_lock_prefix}.waiting/${BASHPID}"
}

_check_lock_exit() {
  local code=$1
  set +e
  if [[ -n ${_check_lock_class:-} ]]; then
    # When a signal ends bash, $? is still that of the command before. From 5.2 on, a further signal
    # then kills it on the spot, and otherwise only once the running builtin is done. So in a copy
    # of this shell, `kill` gets to complain about its second argument only when no signal came.
    if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 502)); then
      [[ -n $(trap : EXIT && kill -ALRM "$BASHPID" - 2>&1) ]] || code=killed
    elif [[ $code == 0 ]]; then
      code=-
    fi
    _check_lock_end "$code"
  fi
  # A subshell that takes a class of its own inherits the command, which is not its to run.
  if [[ ${_check_lock_cleanup_pid:-} == "$BASHPID" ]]; then
    "${_check_lock_cleanup[@]}"
  fi
}

# Logs this shell's job as ended with exit code $1, removes its files, and forgets it.
_check_lock_end() {
  local now
  now=$(date +%s)
  if [[ -n $_check_lock_asked ]]; then
    _check_lock_waited=$((_check_lock_waited + now - _check_lock_asked))
  fi
  _check_lock_log "$_check_lock_class" "$_check_lock_worktree" "$_check_lock_waited" \
    "$((now - _check_lock_start - _check_lock_waited))" "$1" "$_check_lock_label"
  _check_lock_class=""
  rm -f "${_check_lock_prefix}.jobs/${BASHPID}" "${_check_lock_prefix}.waiting/${BASHPID}"
  rm -f "$_check_lock_alive"
  exec {_check_lock_fd}>&-
  _check_lock_alive=""
}

# Adds one line to the log. A log that cannot be written never stops a job.
_check_lock_log() {
  local log=${XDG_CACHE_HOME:-${HOME:+$HOME/.cache}}
  [[ -n $log ]] || return 0
  log+=/orbe/queue.log
  {
    mkdir -p "${log%/*}"
    (
      # One writer at a time, so no line is lost while another job shortens the file.
      flock -w 5 8
      if [[ -f $log ]] && (($(wc -c <"$log") > _check_lock_log_bytes)); then
        tail -n "$_check_lock_log_lines" "$log" >"$log.part" && mv -f "$log.part" "$log"
      fi
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date '+%Y-%m-%dT%H:%M:%S%z')" "$@" >>"$log"
    ) 8>>"${_check_lock_prefix}.log"
  } 2>/dev/null || true
}
_check_lock_log_bytes=2000000
_check_lock_log_lines=5000

_check_lock_rank() {
  case $1 in
    light) echo 1 ;;
    build) echo 2 ;;
    *) echo 3 ;;
  esac
}

_check_lock_slots() {
  _check_lock_nslots=${ORBE_CHECK_BUILD_SLOTS:-2}
  if ! [[ $_check_lock_nslots =~ ^[1-9][0-9]*$ ]]; then
    echo "check_lock: ORBE_CHECK_BUILD_SLOTS must be a whole number of at least 1 (got ${_check_lock_nslots})" >&2
    return 1
  fi
}

# Passes the gate shared and takes `.lock` shared on FD 9.
_check_lock_enter() {
  local script=$1 class=$2
  exec 6>>"${_check_lock_prefix}.gate"
  if ! flock -n -s 6; then
    _check_lock_say gate "$script" "${class}: waiting for a quiet job. Running:"
    flock -s 6
  fi
  while _check_lock_old_waiter; do
    _check_lock_say old "$script" "${class}: letting a script from before the job classes, which waits for the whole lock, go first. Running:"
    sleep 1
  done
  if ! flock -n -s 9; then
    _check_lock_say whole "$script" "${class}: waiting for a job that holds the whole lock:"
    flock -s 9
  fi
  exec 6>&-
}

# 0 when another process waits for `.lock` exclusively. Only a script from before the classes
# can at this point, since a quiet job waits for it only while it holds the gate.
_check_lock_old_waiter() {
  [[ -r /proc/locks ]] || return 1
  local inode
  inode=$(stat -c %i "${_check_lock_prefix}.lock" 2>/dev/null) || return 1
  grep -Eq -- "-> FLOCK +ADVISORY +WRITE +[0-9]+ +[0-9a-f]+:[0-9a-f]+:${inode} " /proc/locks
}

# Takes a free slot when it is this job's turn. When it is not, or no slot is free, it writes
# this job down as waiting, says so, and returns 1.
_check_lock_take_turn() {
  if ! _check_lock_ahead && _check_lock_take_slot; then
    return 0
  fi
  if [[ -n $_check_lock_yielding ]]; then
    _check_lock_say turn "$1" "build: letting a job of another worktree, or one that asked before, go first. Running:"
  else
    _check_lock_say slot "$1" "build: waiting for a free build slot. Running:"
  fi
  if [[ -z $_check_lock_queued ]]; then
    _check_lock_queued=1
    _check_lock_write waiting waiting "$_check_lock_asked" "$_check_lock_label" -
  fi
  return 1
}

# How long a job lets others ahead of it while a slot is free, in seconds, and since when it does.
_check_lock_turn_s=10
_check_lock_yielding=""

# 0 when a job that waits for a slot goes before this one: its worktree holds fewer slots, or as
# many and it asked first. A job that has not taken the free slot in time is passed.
_check_lock_ahead() {
  local note pid class since worktree n there mine free="" ahead=1
  local -a others=() taken=() owner=()
  local -A slots=()
  for note in "${_check_lock_prefix}.waiting"/*; do
    if [[ -e $note && ${note##*/} != "$BASHPID" ]] && ! _check_lock_gone "$note"; then
      others+=("$note")
    fi
  done
  if [[ ${#others[@]} -eq 0 ]]; then
    _check_lock_yielding=""
    return 1
  fi
  # The last job to write that it has a slot is the one in it, if the slot is taken at all.
  for note in "${_check_lock_prefix}.jobs"/*; do
    { IFS=$'\t' read -r class since _ worktree _ <"$note"; } 2>/dev/null || continue
    n=${class##* }
    if [[ $class == "build slot"* ]] && ((since >= ${taken[n]:-0})); then
      taken[n]=$since
      owner[n]=$worktree
    fi
  done
  for ((n = 1; n <= _check_lock_nslots; n++)); do
    if flock -n -s 8 8>>"${_check_lock_prefix}.slot${n}"; then
      free=1
    elif [[ -n ${owner[n]:-} ]]; then
      slots[${owner[n]}]=$((${slots[${owner[n]}]:-0} + 1))
    fi
  done
  mine=${slots[$_check_lock_worktree]:-0}
  for note in "${others[@]}"; do
    pid=${note##*/}
    { IFS=$'\t' read -r _ since _ worktree _ <"$note"; } 2>/dev/null || continue
    there=${slots[$worktree]:-0}
    if ((there < mine || (there == mine && (since < _check_lock_asked || (since == _check_lock_asked && pid < BASHPID))))); then
      ahead=0
      break
    fi
  done
  if [[ $ahead -eq 1 || -z $free ]]; then
    _check_lock_yielding=""
    return "$ahead"
  fi
  _check_lock_yielding=${_check_lock_yielding:-$SECONDS}
  ((SECONDS - _check_lock_yielding < _check_lock_turn_s))
}

_check_lock_take_slot() {
  local n
  for ((n = 1; n <= _check_lock_nslots; n++)); do
    exec 7>>"${_check_lock_prefix}.slot${n}"
    if flock -n 7; then
      _check_lock_slot=$n
      return 0
    fi
    exec 7>&-
  done
  return 1
}

# The cores each build slot owns, and its default compiler jobs and test threads.
_check_lock_slot_cores=4

_check_lock_build_env() {
  export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-$_check_lock_slot_cores}
  export NEXTEST_TEST_THREADS=${NEXTEST_TEST_THREADS:-$_check_lock_slot_cores}
  if [[ -z ${ORBE_VIEWER_PORT:-} ]]; then
    export ORBE_VIEWER_PORT=$((4164 + 10 * _check_lock_slot))
    _check_lock_set_port=1
  fi
  _check_lock_pin "$1"
}

# Pins this process, and so every process it starts later, to the cores of its build slot.
# The CPUs it may use split into one block per slot, in order, and slot n takes block n. It
# keeps the CPUs it had, for check_lock_release_slot.
_check_lock_pin() {
  local script=$1 allowed part lo hi cpu need first block
  local -a cpus=()
  if ! command -v taskset >/dev/null 2>&1; then
    _check_lock_unpinned "$script" "taskset is not installed"
    return 0
  fi
  allowed=$(taskset -cp "$BASHPID" 2>/dev/null) || allowed=""
  allowed=${allowed##*: }
  for part in ${allowed//,/ }; do
    if [[ $part =~ ^([0-9]+)-([0-9]+)$ ]]; then
      lo=${BASH_REMATCH[1]} hi=${BASH_REMATCH[2]}
    elif [[ $part =~ ^[0-9]+$ ]]; then
      lo=$part hi=$part
    else
      cpus=()
      break
    fi
    for ((cpu = lo; cpu <= hi; cpu++)); do
      cpus+=("$cpu")
    done
  done
  need=$((_check_lock_slot_cores * _check_lock_nslots))
  if ((${#cpus[@]} < need)); then
    _check_lock_unpinned "$script" "it may use ${#cpus[@]} CPUs, fewer than the ${need} that ${_check_lock_nslots} build slots of ${_check_lock_slot_cores} need"
    return 0
  fi
  first=$(((_check_lock_slot - 1) * _check_lock_slot_cores))
  block=$(IFS=,; echo "${cpus[*]:first:_check_lock_slot_cores}")
  if ! taskset -cp "$block" "$BASHPID" >/dev/null 2>&1; then
    _check_lock_unpinned "$script" "taskset could not pin it to CPUs ${block}"
    return 0
  fi
  _check_lock_cpus_before=$allowed
}

_check_lock_unpinned() {
  [[ -n ${_check_lock_said_unpinned:-} ]] && return 0
  _check_lock_said_unpinned=1
  echo "${1}: build slot ${_check_lock_slot} runs unpinned, since $2" >&2
}

# Writes that this job runs as class $1 with the command $2.
_check_lock_note() {
  _check_lock_write jobs "$1" "$(date +%s)" "$2" "$_check_lock_waited"
}

# _check_lock_write <jobs|waiting> <class> <since> <command> <waited>: writes this job's file there.
# The class it took first and its wait are for the log, should the job end without writing its
# own line there.
_check_lock_write() {
  local file="${_check_lock_prefix}.$1/${BASHPID}" tmp="${_check_lock_prefix}.$1/.${BASHPID}.new"
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$2" "$3" "$4" "$_check_lock_worktree" \
    "$_check_lock_class" "$5" >"$tmp"
  mv -f "$tmp" "$file"
}

# 0 when the job of the file $1 has ended. A job removes its files, so one that left them was
# killed, or is of a script from before the log, which holds no `.jobs/.<pid>`. This removes the
# file and logs the killed job. The rename has one job log it.
_check_lock_gone() {
  local note=$1 pid=${1##*/} text worktree first waited
  local alive="${_check_lock_prefix}.jobs/.${pid}" dead="${1%/*}/.${1##*/}.dead"
  { IFS=$'\t' read -r _ _ text worktree first waited <"$note"; } 2>/dev/null || return 0
  if [[ -z $worktree ]]; then
    ! kill -0 "$pid" 2>/dev/null || return 1
  elif [[ -e $alive ]] && ! { flock -n -s 8 8<"$alive"; } 2>/dev/null; then
    return 1
  fi
  if mv "$note" "$dead" 2>/dev/null; then
    rm -f "$dead" "$alive"
    if [[ -n $worktree ]]; then
      _check_lock_log "$first" "$worktree" "$waited" - killed "$text"
    fi
  fi
}

# Prints each running job, and clears away what killed jobs left.
_check_lock_jobs() {
  local note class since text now worktree
  now=$(date +%s)
  for note in "${_check_lock_prefix}.jobs"/* "${_check_lock_prefix}.waiting"/*; do
    if [[ ! -f $note ]] || _check_lock_gone "$note" || [[ $note == *.waiting/* ]]; then
      continue
    fi
    { IFS=$'\t' read -r class since text worktree _ <"$note"; } 2>/dev/null || continue
    printf '  %-12s %4s min  %s%s\n' "$class" "$(((now - since) / 60))" "${worktree:+${worktree##*/}: }" "$text"
  done
}

# Prints a waiting line and the running jobs, once per kind of wait.
_check_lock_say() {
  local key=$1 script=$2 text=$3 jobs
  [[ " ${_check_lock_said} " == *" ${key} "* ]] && return 0
  _check_lock_said+=" ${key}"
  jobs=$(_check_lock_jobs)
  if [[ -z $jobs ]]; then
    jobs="  older script or a job still starting  $(head -n 1 "${_check_lock_prefix}.holder" 2>/dev/null || echo unknown)"
  fi
  printf '%s: %s\n%s\n' "$script" "$text" "$jobs" >&2
}
