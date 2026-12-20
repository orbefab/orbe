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
#          so two viewer suites can serve at once. It waits only for a free slot and for quiet
#          jobs. Where taskset(1) is not installed, or the job may use fewer CPUs than the slots
#          need, it runs unpinned and says so once.
#   light  A run of something already built, such as `orbe run`, `orbe test` or `orbe-run`, a
#          dev server, or a browser check whose build is done. Any number run at once, beside
#          builds. It waits only for quiet jobs.
#   quiet  Anything that times speed. It closes a gate so no new job of any class starts, waits
#          for the running ones to finish, then runs alone, with every core.
#
# Board and hardware sessions and read-only commands take no lock.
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
# later runs on the slot's cores. A light or build job takes `.gate` shared on its way in, and
# a quiet job takes it exclusively while it waits, so new jobs queue behind it. Child
# processes inherit FD 9 and FD 7 and keep the lock until they all exit, so a command that can
# leave a server or a browser behind runs with `7>&- 9>&-`. Each job writes its class,
# worktree, command and start time to `.jobs/<pid>`, and a waiting job prints those of the
# running ones.
#
# Scripts from before the classes take `.lock` exclusively and write `.holder`. They still run
# alone: they wait for every job of every class, and no job starts while one runs. A light or
# build job also waits to start while one of them waits for `.lock`, so a stream of shared
# holders cannot keep it out. That check reads /proc/locks, so it works on Linux only.
#
# A nested call, seen through ORBE_CHECK_LOCK_HELD, skips the lock when its class is no higher
# than the one held (light, then build, then quiet). A build call inside a light job takes a
# build slot. A quiet call inside a light or build job exits 2, since it would wait for its own
# job to end. Skips locking in CI or where flock is not installed.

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
    _check_lock_slots || exit 2
    until _check_lock_take_slot; do
      _check_lock_say slot "$script" "build: waiting for a free build slot. Running:"
      sleep 1
    done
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

  mkdir -p "${_check_lock_prefix}.jobs"
  if ! { exec 9>>"${_check_lock_prefix}.lock"; } 2>/dev/null; then
    echo "${script}: cannot open check lock ${_check_lock_prefix}.lock; remove it and re-run" >&2
    exit 1
  fi

  case $class in
    light)
      _check_lock_enter "$script" light
      _check_lock_note light "$label"
      ;;
    build)
      _check_lock_slots || exit 2
      while :; do
        _check_lock_enter "$script" build
        if _check_lock_take_slot; then
          break
        fi
        flock -u 9
        _check_lock_say slot "$script" "build: waiting for a free build slot. Running:"
        sleep 1
      done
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

# Lets go of what this script took, so it can take another class, such as quiet after a build.
# It does nothing to a lock an outer job holds.
check_lock_release() {
  check_lock_release_slot
  if [[ -z ${_check_lock_owner:-} ]]; then
    return 0
  fi
  exec 9>&-
  _check_lock_owner=""
  rm -f "${_check_lock_prefix}.jobs/${BASHPID}"
  unset ORBE_CHECK_LOCK_HELD
}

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

# Writes this job's line, read by _check_lock_jobs.
_check_lock_note() {
  local tmp="${_check_lock_prefix}.jobs/.${BASHPID}"
  mkdir -p "${_check_lock_prefix}.jobs"
  printf '%s\t%s\t%s\n' "$1" "$(date +%s)" "$2" >"$tmp"
  mv -f "$tmp" "${_check_lock_prefix}.jobs/${BASHPID}"
}

# Prints each running job, and removes the lines of jobs that ended.
_check_lock_jobs() {
  local note class since text now
  now=$(date +%s)
  for note in "${_check_lock_prefix}.jobs"/*; do
    [[ -f $note ]] || continue
    if ! kill -0 "${note##*/}" 2>/dev/null; then
      rm -f "$note"
      continue
    fi
    IFS=$'\t' read -r class since text <"$note" || continue
    printf '  %-12s %4s min  %s\n' "$class" "$(((now - since) / 60))" "$text"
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
