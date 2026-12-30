#!/usr/bin/env bash
# Checks that every Block's firmware/NOTICE, and each script that builds firmware, names the
# toolchain versions docs/engine/toolchains.md pins in its `## Versions` block. A Nano or Uno
# Block's NOTICE names avr-gcc and the AVR runtime, and an ESP32-S3 Block's names Arduino CLI
# and the esp32:esp32 core. A Block on a board of no known family fails, so a new board names
# its family here. Line breaks in a NOTICE count as spaces.
#
# Usage: scripts/check-toolchains.sh
#
# It needs bash, git, grep and sed, and builds nothing.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 0 ]]; then
  sed -n '8p' "$0" | sed 's/^# //' >&2
  exit 2
fi

doc=docs/engine/toolchains.md
declare -A pinned
# The backticks are the fence, not an expansion.
# shellcheck disable=SC2016
while read -r name version; do
  [[ -n $name ]] && pinned[$name]=$version
done < <(sed -n '/^## Versions$/,/^## /p' "$doc" | sed -n '/^```text$/,/^```$/p' | sed '1d;$d')
for name in avr-gcc arduino-avr arduino-cli arduino-esp32 esp-idf; do
  if [[ -z ${pinned[$name]:-} ]]; then
    echo "scripts/check-toolchains.sh: $doc pins no $name" >&2
    exit 1
  fi
done

failed=0
# `file` names `text` once, with each run of whitespace in it read as one space.
names() {
  local file=$1 text=$2
  if ! tr -s ' \n' '  ' <"$file" | grep -qF -- "$text"; then
    echo "scripts/check-toolchains.sh: $file does not name \`$text\`, which $doc pins" >&2
    failed=1
  fi
}

for card in blocks/*/block.jsonc; do
  dir=${card%/block.jsonc}
  notice=$dir/firmware/NOTICE
  board=$(sed -n 's/^ *"board": *"\([^"]*\)".*/\1/p' "$card")
  case $board in
    nano-board | pro-mini-board | uno-board)
      names "$notice" "avr-gcc ${pinned[avr-gcc]}"
      names "$notice" "runtime, version ${pinned[arduino-avr]}"
      ;;
    esp32-devkit-v1 | esp32-devkitc-v4 | esp32s3-devkitc-1 | esp32s3-n16r8-board | jc3636k718 | xiao-esp32s3)
      names "$notice" "Arduino CLI ${pinned[arduino-cli]}"
      names "$notice" "esp32:esp32 ${pinned[arduino-esp32]}"
      ;;
    *)
      echo "scripts/check-toolchains.sh: $card names board \`$board\`, whose family this script does not know" >&2
      failed=1
      ;;
  esac
done

names packages/engine/scripts/sketches.sh "avr-gcc-${pinned[avr-gcc]}-"
names packages/engine/scripts/sketches.sh "avr-${pinned[arduino-avr]}.tar.bz2"
names packages/engine/scripts/esp32s3-arduino.sh "Arduino CLI ${pinned[arduino-cli]}"
names packages/engine/scripts/esp32s3-arduino.sh "esp32:esp32 core ${pinned[arduino-esp32]}"
names packages/socs/espressif/scripts/esp32-arduino.sh "Arduino CLI ${pinned[arduino-cli]}"
names packages/socs/espressif/scripts/esp32-arduino.sh "esp32:esp32 core ${pinned[arduino-esp32]}"
names packages/engine/scripts/esp32s3-firmware.sh "ESP-IDF v${pinned[esp-idf]}"
names docs/engine/esp32s3.md "IDF v${pinned[esp-idf]}"

exit "$failed"
