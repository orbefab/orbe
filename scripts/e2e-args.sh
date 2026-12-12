#!/usr/bin/env bash
# `--renders` and `--shard` for the viewer end-to-end scripts.
# `parse_e2e_args <name> "$@"` sets `shard` and exports `ORBE_RENDERS` when
# `--renders` is given. `name` is the script name an error line prints.

parse_e2e_args() {
  local name=$1
  local shard_n shard_m
  shift
  # Callers read shard after this returns.
  # shellcheck disable=SC2034
  shard=""
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --renders)
        if [[ $# -lt 2 || -z ${2:-} || ${2:-} == --* ]]; then
          echo "$name: --renders needs a directory" >&2
          exit 2
        fi
        export ORBE_RENDERS=$2
        shift 2
        ;;
      --shard)
        if [[ $# -lt 2 || ! ${2:-} =~ ^[1-9][0-9]*/[1-9][0-9]*$ ]]; then
          echo "$name: --shard needs N/M, such as 1/2" >&2
          exit 2
        fi
        shard_n=${2%/*}
        shard_m=${2#*/}
        if ((shard_n > shard_m)); then
          echo "$name: --shard $2 is out of range" >&2
          exit 2
        fi
        # shellcheck disable=SC2034
        shard=$2
        shift 2
        ;;
      *)
        echo "$name: unknown argument $1" >&2
        exit 2
        ;;
    esac
  done
}
