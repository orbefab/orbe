#!/usr/bin/env bash
# Shared turn-taking lock for heavy local work, in three classes, shared by every worktree of
# one user:
#
#   build  Compiles and test suites. Two run at once, each in its own slot. Each slot owns a
#          block of cores, four unless set below, and its job and every process the job starts
#          run only on them, so a job that starts more work than that cannot take the machine.
#          Slot 1 runs on the first block of the CPUs the job may use and slot 2 on the next, and
#          the rest stay free.
#          Each job gets CARGO_BUILD_JOBS and NEXTEST_TEST_THREADS of as many unless the caller set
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
# A computer sets two things for its build jobs in ${XDG_CONFIG_HOME:-~/.config}/orbe/queue.conf,
# one NAME=value a line. The same name in the environment goes first, and an empty one there means
# the default:
#
#   ORBE_CHECK_SLOT_CORES=6    Cores a build slot owns, 4 by default. All jobs of one computer must
#                              read the same number, or their slots overlap.
#   ORBE_CHECK_SLOT_MEMORY=5G  Memory a build job of scripts/queue.sh may use, no limit by default.
#                              Past it, that whole job ends, and queue.sh says so and exits 137. It
#                              needs systemd 254, and without systemd-run(1) there is no limit. A
#                              check script has the limit only when queue.sh runs it.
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
# free slot within 10 s, such as a stopped one, loses its turn, so no job waits for ever. Browser
# suites take turns the same way, so the one that asked first goes first.
#
# Each job adds one line to ${XDG_CACHE_HOME:-~/.cache}/orbe/queue.log when it ends, however it
# ends, with tabs between its fields. With neither variable set it adds none:
#
#   end time, class, worktree, seconds waited, seconds run, command
#
# The class is the one the job took first, so a browser suite is a build job. A small watcher in the
# background writes the line, up to a second after the job is gone. When that was killed too, a
# later job writes it, with `-` for the seconds nobody counted.
# Past 2 MB the file keeps its last 5,000 lines. To read the last jobs, and the longest waits:
#
#   tail -n 20 ~/.cache/orbe/queue.log | column -t -s $'\t'
#   sort -t $'\t' -k 4,4nr ~/.cache/orbe/queue.log | head -n 20 | column -t -s $'\t'
#
# Sourced by every script that builds Rust or wasm, drives a browser or times the engine and
# that people start on their own: scripts/check.sh, check-speed.sh, check-wasm.sh,
# check-site.sh, check-viewer-e2e.sh, check-block.sh, check-headed.sh, check-engines.sh,
# wasm.sh, site.sh, compare-throughput.sh, run-hashes.sh, main-baseline.sh, compare-runs.sh,
# release-build.sh, diff-qemu.sh, packages/engine/scripts/wasi-check.sh,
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
# `4>&- 7>&- 9>&-`. Each job writes its class, start time and command to `.jobs/<pid>`, and a
# waiting job prints those of the running ones.
#
# Each job also has a record, `.queue/<pid>.<random>`, which it keeps locked on a descriptor bash
# picks. The turns and the log read it. The job lives while its process exists and its record is
# locked, since another process can have the pid of a killed job, and a server it left can hold the
# lock. Scripts from before `.queue` and `.browser` wait for neither, so they run beside these.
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
      _check_lock_build_env "$script"
      _check_lock_note "build slot ${_check_lock_slot}" "$label"
      ;;
    quiet)
      exec 6>>"${_check_lock_prefix}.gate"
      if ! flock -n -x 6; then
        _check_lock_say gate "$script" "quiet: waiting for the quiet job ahead of it, or for jobs passing the gate. Running:"
        _check_lock_wait -x 6
      fi
      if ! flock -n -x 9; then
        _check_lock_say quiet "$script" "quiet: no new job starts now; waiting for the running ones to finish:"
        _check_lock_wait -x 9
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
  _check_lock_note light "$_check_lock_label"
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
  _check_lock_ask light
  exec 4>>"${_check_lock_prefix}.browser"
  # This job holds nothing while it waits, so a quiet job waits only for the suite that runs. If it
  # took the turn and then waited for that quiet job, a suite inside a light job could keep both for
  # ever.
  until ! _check_lock_ahead browser && flock -n -x 4; do
    if [[ -n ${_check_lock_owner:-} ]]; then
      rm -f "${_check_lock_prefix}.jobs/${BASHPID}"
      flock -u 9
    fi
    _check_lock_say browser "$script" "light: waiting for the browser suite ahead of it. Running:"
    _check_lock_state="waiting for browser"
    _check_lock_write
    sleep 1
    if [[ -n ${_check_lock_owner:-} ]]; then
      _check_lock_enter "$script" light
    fi
  done
  _check_lock_note browser "$_check_lock_label"
  _check_lock_browser=1
  export ORBE_CHECK_BROWSER_HELD=1
}

# check_lock_limited <script> <command>...: runs the command under this computer's memory limit and
# exits with its code. It returns when this script holds no build slot or there is no limit to set.
check_lock_limited() {
  local script=$1 limit unit state="" err _ code=0
  local -a run
  shift
  limit=$(_check_lock_setting ORBE_CHECK_SLOT_MEMORY)
  if [[ -z $limit || -z ${_check_lock_slot:-} ]] || ! command -v systemd-run >/dev/null 2>&1; then
    return 0
  fi
  # The limit ends every process in the scope, so this one stays outside to say so. A signal that
  # ends this one alone reaches the command through --pdeathsig.
  run=(setpriv --pdeathsig TERM systemd-run --user --scope --quiet --expand-environment=no
    -p "MemoryMax=$limit" -p MemorySwapMax=0 -p OOMPolicy=kill)
  # A scope lands outside the caller's slice, and the slice's own limits, unless it inherits it. A
  # login session is in no slice of the user's systemd.
  [[ $(cat /proc/self/cgroup) == */session-*.scope* ]] || run+=(--slice-inherit)
  if ! "${run[@]}" true >/dev/null 2>&1; then
    echo "${script}: this build job runs without its memory limit, since systemd-run could not set ${limit}" >&2
    return 0
  fi
  unit=orbe-build-$$-$RANDOM.scope
  # Bash would add a line of its own about a killed command.
  exec {err}>&2 2>/dev/null
  # The inner bash exits as this script would for a command that is not there.
  # shellcheck disable=SC2016
  "${run[@]}" --unit="$unit" bash -c 'exec -- "$@"' "$script" "$@" 2>&"$err" {err}>&- || code=$?
  if [[ $code -eq 137 ]]; then
    # systemd can take a moment to notice.
    for _ in {1..30}; do
      state=$(systemctl --user show -p ActiveState,Result "$unit") || true
      [[ $state == *=active* || $state == *=deactivating* ]] || break
      sleep 0.1
    done
    if [[ $state == *Result=oom-kill* ]]; then
      echo "${script}: the memory limit of ${limit} stopped this build job" >&"$err"
      systemctl --user reset-failed "$unit" || true
    fi
  fi
  exit "$code"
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
  _check_lock_log "$_check_lock_record"
  exec {_check_lock_fd}>&- 9>&-
  _check_lock_record=""
  _check_lock_owner=""
  unset ORBE_CHECK_LOCK_HELD
}

# Writes this job down as one that waits, of class $1. The first time, it makes the job's record and
# starts its watcher. A script that takes a slot again is still one job, of the class it took first.
_check_lock_ask() {
  local record
  if [[ ${_check_lock_record##*/} != "$BASHPID".* ]]; then
    mkdir -p "${_check_lock_prefix}.jobs" "${_check_lock_prefix}.queue"
    _check_lock_class=$1
    _check_lock_worktree=$(pwd -P)
    _check_lock_state=waiting
    _check_lock_start=$(date +%s)
    _check_lock_since=$_check_lock_start
    _check_lock_waited=0
    _check_lock_watcher=-
    _check_lock_record=${_check_lock_prefix}.queue/$BASHPID.$RANDOM
    exec {_check_lock_fd}>"$_check_lock_record"
    flock "$_check_lock_fd"
    _check_lock_write
    # Not a child of this shell, whose `wait` would wait for it.
    _check_lock_watcher=$(_check_lock_watch </dev/null >/dev/null 2>&1 & echo "$!")
    for record in "${_check_lock_prefix}.queue"/*; do
      _check_lock_gone "$record" || true
    done
  fi
  _check_lock_note waiting
}
_check_lock_record=""

# Waits until this job is gone, then logs it. It keeps none of the caller's descriptors, or a
# reader of the caller's output would wait for it.
_check_lock_watch() {
  local fd pid=${_check_lock_record##*/}
  local -a fds=(/dev/fd/*)
  trap '' HUP INT QUIT TERM USR1 USR2
  [[ -e ${fds[0]} ]] || fds=({3..1023})
  for fd in "$_check_lock_fd" "${fds[@]##*/}"; do
    ((fd < 3)) || exec {fd}>&-
  done
  # A server the job left can hold the lock, and a dead job nobody waited for still has its pid.
  while kill -0 "${pid%.*}" && ! flock -w 1 -s 8; do :; done 8<"$_check_lock_record"
  _check_lock_log "$_check_lock_record"
}

# Reads the record $1 into the variables of the caller. It fails for a broken one.
_check_lock_read() {
  local n='-?(0|[1-9][0-9]*)'
  IFS=$'\t' read -r watcher state since start waited class worktree text <"$1" &&
    [[ "$watcher,$since,$start,$waited" =~ ^($n|-),$n,$n,$n$ && -n $text ]]
} 2>/dev/null

# 0 when the job of the record $1 is gone. Its watcher logs it, or this does when that was killed.
# shellcheck disable=SC2094 # it opens the record only to lock it
_check_lock_gone() {
  local watcher state since start waited class worktree text pid=${1##*/}
  ! kill -0 "${pid%.*}" || flock -n -s 8 || return 1
  # A job that starts now or was killed as it started has an empty record.
  _check_lock_read "$1" || watcher=${pid%.*}
  kill -0 "$watcher" || _check_lock_log "$1" unseen
} 2>/dev/null 8<"$1"

# Adds the line of the job of record $1 to the log, and removes its files. Only one process can
# remove the record, so a job has one line. With $2, nobody saw when it ended. A log that cannot be
# written never stops a job.
_check_lock_log() {
  local watcher state since start waited class worktree text ran now pid=${1##*/}
  local log=${XDG_CACHE_HOME:-${HOME:+$HOME/.cache}}/orbe/queue.log
  [[ $log != /orbe/* ]] || log=/dev/null
  _check_lock_read "$1" || {
    rm -f "$1"
    return 0
  }
  now=$(date '+%s %Y-%m-%dT%H:%M:%S%z')
  if [[ $state == waiting* ]]; then
    waited=$((waited + ${now% *} - since))
  fi
  ran=$((${now% *} - start - waited))
  if [[ -n ${2:-} ]]; then
    ran=-
    [[ $state != waiting* ]] || waited=-
  fi
  {
    mkdir -p "${log%/*}"
    # One writer at a time, so no line is lost while another job shortens the file.
    flock -w 5 8
    if [[ -f $log ]] && (($(wc -c <"$log") > _check_lock_log_bytes)); then
      tail -n "$_check_lock_log_lines" "$log" >"$log.part" && mv -f "$log.part" "$log"
    fi
    rm "$1" && printf '%s\t%s\t%s\t%s\t%s\t%s\n' "${now#* }" "$class" "$worktree" "$waited" "$ran" "$text" >>"$log"
    # A newer job can have the pid, and then the note is its own.
    compgen -G "${_check_lock_prefix}.queue/${pid%.*}.*" >/dev/null ||
      rm -f "${_check_lock_prefix}.jobs/${pid%.*}"
  } 8>>"${_check_lock_prefix}.log" 2>/dev/null || true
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
  _check_lock_slot_cores=$(_check_lock_setting ORBE_CHECK_SLOT_CORES)
  _check_lock_slot_cores=${_check_lock_slot_cores:-4}
  if ! [[ $_check_lock_slot_cores =~ ^[1-9][0-9]*$ ]]; then
    echo "check_lock: ORBE_CHECK_SLOT_CORES must be a whole number of at least 1 (got ${_check_lock_slot_cores})" >&2
    return 1
  fi
}

# Prints the setting $1 from the environment, or else from this computer's file.
_check_lock_setting() {
  local file=${XDG_CONFIG_HOME:-${HOME:-}/.config}/orbe/queue.conf
  if [[ -n ${!1+set} ]]; then
    printf '%s\n' "${!1}"
  elif [[ -r $file ]]; then
    sed -n "s/^$1=//p" "$file" | tail -n 1
  fi
}

# Waits for the lock that flock's arguments name, a second at a time, so that a trap of the caller
# runs meanwhile.
_check_lock_wait() {
  until flock -w 1 "$@"; do :; done
}

# Passes the gate shared and takes `.lock` shared on FD 9.
_check_lock_enter() {
  local script=$1 class=$2
  exec 6>>"${_check_lock_prefix}.gate"
  if ! flock -n -s 6; then
    _check_lock_say gate "$script" "${class}: waiting for a quiet job. Running:"
    _check_lock_wait -s 6
  fi
  while _check_lock_old_waiter; do
    _check_lock_say old "$script" "${class}: letting a script from before the job classes, which waits for the whole lock, go first. Running:"
    sleep 1
  done
  if ! flock -n -s 9; then
    _check_lock_say whole "$script" "${class}: waiting for a job that holds the whole lock:"
    _check_lock_wait -s 9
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
# this job down as in line for one, says so, and returns 1.
_check_lock_take_turn() {
  if ! _check_lock_ahead "build slot" && _check_lock_take_slot; then
    return 0
  fi
  if [[ -n $_check_lock_yielding ]]; then
    _check_lock_say turn "$1" "build: letting a job of another worktree, or one that asked before, go first. Running:"
  else
    _check_lock_say slot "$1" "build: waiting for a free build slot. Running:"
  fi
  _check_lock_state="waiting for build slot"
  _check_lock_write
  return 1
}

# How long a job lets others ahead of it while what it waits for is free, in seconds, and since when.
_check_lock_turn_s=10
_check_lock_yielding=""

# 0 when a job in line for a $1, `build slot` or `browser`, goes before this one: its worktree holds
# fewer, or as many and it asked first. A job that has not taken a free one in time is passed.
_check_lock_ahead() {
  local watcher state since start waited class worktree text record pid me mine there n ahead="" locks=browser
  local -a line=()
  local -A slots=()
  for record in "${_check_lock_prefix}.queue"/*; do
    if _check_lock_gone "$record" || ! _check_lock_read "$record"; then
      continue
    fi
    if [[ $state == "$1"* ]]; then
      slots[$worktree]=$((${slots[$worktree]:-0} + 1))
    elif [[ $state == "waiting for $1" && $record != "$_check_lock_record" ]]; then
      pid=${record##*/}
      line+=("$since"$'\t'"${pid%.*}"$'\t'"$worktree")
    fi
  done
  me=${_check_lock_record##*/}
  me=${me%.*}
  mine=${slots[$_check_lock_worktree]:-0}
  for n in "${line[@]}"; do
    IFS=$'\t' read -r since pid worktree <<<"$n"
    there=${slots[$worktree]:-0}
    # Of two that asked in one second, the lower pid goes first, as a number: 9999 before 10000.
    if ((there < mine || (there == mine && (since < _check_lock_since ||
      (since == _check_lock_since && pid < me))))); then
      ahead=1
    fi
  done
  [[ $1 == browser ]] || locks=$(seq -f slot%g "$_check_lock_nslots")
  for n in $locks; do
    if [[ -n $ahead ]] && flock -n -s 8 8>>"${_check_lock_prefix}.${n}"; then
      _check_lock_yielding=${_check_lock_yielding:-$SECONDS}
      ((SECONDS - _check_lock_yielding < _check_lock_turn_s))
      return
    fi
  done
  _check_lock_yielding=""
  [[ -n $ahead ]]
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

# Writes what this job does from now on, `waiting` or the class $1 it runs as, with the command $2.
# It does nothing for a script that runs inside another job and took nothing of its own.
_check_lock_note() {
  local now tmp="${_check_lock_prefix}.jobs/.${BASHPID}"
  [[ -n $_check_lock_record ]] || return 0
  now=$(date +%s)
  if [[ $_check_lock_state == waiting* ]]; then
    _check_lock_waited=$((_check_lock_waited + now - _check_lock_since))
  fi
  _check_lock_state=$1
  _check_lock_since=$now
  _check_lock_yielding=""
  _check_lock_write
  if [[ $1 != waiting ]]; then
    { printf '%s\t%s\t%s: %s\n' "$1" "$now" "${_check_lock_worktree##*/}" "$2" >"$tmp" &&
      mv -f "$tmp" "${_check_lock_prefix}.jobs/${BASHPID}"; } 2>/dev/null || true
  fi
}

# Writes this job's record over the old one, in place, since the lock is on that file. Readers take
# the first line, and what is left of a longer one comes after it. A failed write ends no job.
_check_lock_write() {
  { printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$_check_lock_watcher" "$_check_lock_state" \
    "$_check_lock_since" "$_check_lock_start" "$_check_lock_waited" "$_check_lock_class" \
    "$_check_lock_worktree" "$_check_lock_label" 1<>"$_check_lock_record"; } 2>/dev/null || true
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
