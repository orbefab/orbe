#!/usr/bin/env bash
# Builds the classic ESP32's Arduino test sketches with the plain fqbn esp32:esp32:esp32, and
# puts each app beside its source in packages/socs/espressif/tests/fixtures/esp32. The sketches
# share one bootloader, partition table and boot_app0, which go in that folder. A sketch of
# esp32-dio beside it is built with FlashMode=dio, and its folder holds that mode's bootloader.
# scripts/esp32_programs.py keeps each app there, most of them as a `.delta`, and says how.
#
#   packages/socs/espressif/scripts/esp32-arduino.sh                   build every sketch
#   packages/socs/espressif/scripts/esp32-arduino.sh blink             build these sketches
#   packages/socs/espressif/scripts/esp32-arduino.sh --check [blink]   build, and fail on a byte
#                                                                      that differs from the repo's
#   packages/socs/espressif/scripts/esp32-arduino.sh --out DIR SKETCH_DIR
#                                          build a sketch from outside the repo into DIR
#
# It needs Arduino CLI 1.5.1 and the installed esp32:esp32 core 3.3.12, the versions
# docs/engine/toolchains.md pins, and for a sketch that includes one, each library of `libraries`
# below at its version. It installs and downloads nothing.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../../.." && pwd)
fixtures=$root/packages/socs/espressif/tests/fixtures/esp32
dio=$fixtures-dio

check=
out=
while [[ ${1:-} == --* ]]; do
  case $1 in
    --check) check=1; shift ;;
    --out) mkdir -p "${2:?--out needs a folder}"; out=$(cd "$2" && pwd); shift 2 ;;
    *) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done

version=$(arduino-cli version)
if [[ $version != "arduino-cli  Version: 1.5.1 "* ]]; then
  echo "esp32-arduino.sh: arduino-cli is not 1.5.1: $version" >&2
  exit 1
fi
if ! arduino-cli core list | grep -q '^esp32:esp32  *3\.3\.12 '; then
  echo "esp32-arduino.sh: esp32:esp32 3.3.12 is not installed" >&2
  exit 1
fi

# Each library a sketch includes: its header, its name in the library manager and its version.
libraries=(
  "Adafruit_BME280.h|Adafruit BME280 Library|2.3.0"
  "Adafruit_BMP280.h|Adafruit BMP280 Library|3.0.0"
  "Adafruit_NeoPixel.h|Adafruit NeoPixel|1.15.5"
  "Adafruit_SSD1306.h|Adafruit SSD1306|2.5.17"
  "Adafruit_ST7789.h|Adafruit ST7735 and ST7789 Library|1.12.0"
  "ESP32Encoder.h|ESP32Encoder|5.0.0"
  "ESP32Servo.h|ESP32Servo|3.2.1"
  "FastLED.h|FastLED|3.10.3"
  "M5GFX.h|M5GFX|0.3.2"
)
check_libraries() {
  local entry header name version
  for entry in "${libraries[@]}"; do
    IFS='|' read -r header name version <<<"$entry"
    if grep -qF "#include <$header>" "$1" &&
      ! arduino-cli lib list "$name" | grep -qE "^$name +$version "; then
      echo "esp32-arduino.sh: the library $name $version is not installed" >&2
      exit 1
    fi
  done
}

sources=()
if [[ -n $out ]]; then
  sources=("$(cd "${1:?--out needs a sketch folder}" && pwd)")
elif [[ $# -gt 0 ]]; then
  for name in "$@"; do
    if [[ -d $dio/$name ]]; then sources+=("$dio/$name"); else sources+=("$fixtures/$name"); fi
  done
else
  for ino in "$fixtures"/*/*.ino "$dio"/*/*.ino; do sources+=("$(dirname "$ino")"); done
fi

mkdir -p "$root/.scratch"
work=$(mktemp -d "$root/.scratch/esp32-arduino.XXXXXX")
trap 'rm -rf "$work"' EXIT
user=$(arduino-cli config get directories.user)
map="-ffile-prefix-map=$work=/src -ffile-prefix-map=$HOME/.arduino15=/arduino15"
map+=" -ffile-prefix-map=$user/libraries=/libraries"

# Keeps app $1 as the test program $2, or with --check compares the two.
place_app() {
  if [[ -n $check ]]; then
    cmp "$1" <("$root/scripts/esp32_programs.py" cat "$2")
  elif [[ -n $out ]]; then
    cp "$1" "$2"
  else
    "$root/scripts/esp32_programs.py" put "$1" "$2"
  fi
}

# Puts file $1 at $2, or with --check compares the two.
place() {
  if [[ -n $check ]]; then
    cmp "$1" "$2"
  else
    cp "$1" "$2"
  fi
}

for source in "${sources[@]}"; do
  name=$(basename "$source")
  fqbn=esp32:esp32:esp32
  boot=${out:-$fixtures}
  if [[ $(dirname "$source") == "$dio" ]]; then
    fqbn+=:FlashMode=dio
    boot=${out:-$dio}
  fi
  check_libraries "$source/$name.ino"
  mkdir -p "$work/$name"
  cp "$source/$name.ino" "$work/$name/"
  (
    cd "$work"
    SOURCE_DATE_EPOCH=1767225600 arduino-cli compile --clean --fqbn "$fqbn" --jobs 4 \
      --build-path "$work/build" --output-dir "$work/out" \
      --build-property "compiler.c.extra_flags=$map" \
      --build-property "compiler.cpp.extra_flags=$map" \
      --build-property "compiler.S.extra_flags=$map" \
      "$work/$name" >"$work/log" 2>&1
  ) || { cat "$work/log" >&2; exit 1; }
  if grep -qF -e "$HOME" -e "$user" "$work/out/$name.ino.bin"; then
    echo "esp32-arduino.sh: $name.ino.bin holds the home path or the libraries' path" >&2
    exit 1
  fi
  app=${out:-$source}
  shared=${out:-$fixtures}
  place_app "$work/out/$name.ino.bin" "$app/$name.ino.bin"
  place "$work/out/$name.ino.bootloader.bin" "$boot/bootloader.bin"
  place "$work/out/$name.ino.partitions.bin" "$shared/partitions.bin"
  place "$work/build/boot_app0.bin" "$shared/boot_app0.bin"
  if [[ -n $out ]]; then
    cp "$work/out/$name.ino.elf" "$out/"
  fi
  (cd "$work/out" && sha256sum "$name.ino.bin")
  rm -rf "$work/build" "$work/out"
done
