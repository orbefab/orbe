#!/usr/bin/env bash
# Differential check: boots ESP32 and ESP32-S3 apps in both Espressif's QEMU and
# orbe and fails with a unified diff if their normalized serial output differs.
# Run by hand before a release; not part of PR CI or nightly.
#
# Usage: scripts/diff-qemu.sh [--chip esp32|esp32s3] [--app NAME ...] [--image APP.bin]
#                             [--list] [--cache DIR] [--orbe-run PATH]
#
# Runs the first of python3.13, python3.12 and python3 that has tarfile.data_filter.
#
# Builds `orbe-run` when ORBE_RUN is unset and no --orbe-run flag is given, and runs that build.
# Fetches the pinned Espressif QEMU release and Arduino-ESP32 3.3.12 bootloaders
# into ${ORBE_DIFF_SIM_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/orbe-diff-sim}
# when missing (verifying pinned SHA-256 digests) and builds user-space stubs
# for libSDL2/libslirp with cc if needed. Installs no system packages.
# Outside CI, scripts/check-lock.sh takes the shared per-user check lock.
set -euo pipefail
cd "$(dirname "$0")/.."

need_build=1
for arg in "$@"; do
  case "$arg" in
    --list | -h | --help | --orbe-run | --orbe-run=*) need_build=0 ;;
  esac
done
if [[ -n ${ORBE_RUN:-} ]]; then
  need_build=0
fi

built=()
if ((need_build)); then
  # shellcheck source=scripts/check-lock.sh
  source scripts/check-lock.sh
  check_lock "scripts/diff-qemu.sh" "scripts/diff-qemu.sh $*"
  cargo build -q -p orbe-engine --features runner --bin orbe-run --locked
  target=$(cargo metadata --format-version 1 --no-deps --locked |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  built=(--orbe-run "$target/debug/orbe-run")
fi

python=""
for candidate in python3.13 python3.12 python3; do
  if command -v "$candidate" >/dev/null 2>&1 \
    && "$candidate" -c 'import tarfile; tarfile.data_filter' >/dev/null 2>&1; then
    python=$candidate
    break
  fi
done
if [[ -z $python ]]; then
  echo "scripts/diff-qemu.sh: needs Python with tarfile.data_filter: 3.12 or later, or a patch release at or after 3.8.17, 3.9.17, 3.10.12 or 3.11.4" >&2
  exit 1
fi
exec "$python" scripts/diff_qemu.py "${built[@]}" "$@"
