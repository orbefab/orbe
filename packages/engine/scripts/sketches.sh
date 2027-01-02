#!/usr/bin/env bash
# Rebuilds each sketch image from <dir>/<name>/<name>.ino, where <dir> is
# packages/engine/tests/firmware/sketch or a Block's blocks/<id>/firmware, with a pinned AVR
# toolchain and the standard AVR runtime, for the ATmega328P, with the flags the standard IDE
# uses. An engine sketch is written to <dir>/<name>.hex. A Block's image is written to
# blocks/<id>/build/<name>.ino.hex, the path arduino-cli compile --output-dir build writes
# for that sketch. The clock is 16 MHz unless the sketch directory contains `f_cpu`, one integer of hertz.
# The runtime's core is compiled into an archive and linked with each sketch, and main() comes
# from the core. A Block whose board has no ATmega328P is skipped. The runtime's
# Wire library is compiled into a second archive, which a sketch that includes Wire.h also links.
# A sketch that includes EEPROM.h compiles against the runtime's EEPROM library, which is a header.
# A sketch that includes Servo.h also links the Arduino Servo library, pinned below. A sketch that
# includes Adafruit_NeoPixel.h also links that
# library, pinned below, compiled for the sketch's clock. A sketch that includes
# Adafruit_SSD1306.h also links Adafruit SSD1306, Adafruit GFX and the runtime's SPI library,
# and compiles against Adafruit BusIO's headers, which Adafruit_GFX.h includes. A sketch that
# includes Adafruit_ST7789.h also links Adafruit ST7735 and ST7789, Adafruit GFX with its
# SPITFT and the runtime's SPI library, against the same headers. A sketch that includes
# Adafruit_SH110X.h also links Adafruit SH110X, Adafruit GFX, Adafruit BusIO and the
# runtime's SPI library. A sketch that includes Adafruit_BMP280.h also links that library,
# Adafruit BusIO, Adafruit Unified Sensor and the runtime's SPI library. A sketch that includes
# LiquidCrystal.h or LiquidCrystal_I2C.h also links that library, pinned below. A sketch that
# includes RTClib.h also links RTClib and Adafruit BusIO, both pinned below. A sketch that
# includes TinyGPSPlus.h also links TinyGPSPlus, pinned below, and one that includes
# SoftwareSerial.h also links the runtime's SoftwareSerial library. A sketch that
# includes OneWire.h also links OneWire, and one that includes DallasTemperature.h also links
# DallasTemperature, both pinned below. A sketch that includes SD.h also links the Arduino SD
# library, pinned below, and the runtime's SPI library. A sketch that includes IRremote.hpp
# compiles against the header-only Arduino-IRremote library, pinned below. A sketch that includes
# SPI.h with none of the libraries above that link it links the runtime's SPI library.
# A clock other than 16 MHz gets its own core and Wire archives.
# A build of the engine reads only the committed hex.
#
# Usage: packages/engine/scripts/sketches.sh TOOLS_DIR [DOWNLOAD_DIR]
#
# Each pinned archive is fetched into DOWNLOAD_DIR (default TOOLS_DIR/dl), checked against its
# SHA-256, and unpacked into its own directory under TOOLS_DIR. A later run reuses both. An
# archive already unpacked under TOOLS_DIR is used as is, without checking its hash again.
set -euo pipefail

toolchain_url=https://downloads.arduino.cc/tools/avr-gcc-7.3.0-atmel3.6.1-arduino7-x86_64-pc-linux-gnu.tar.bz2
toolchain_sha256=bd8c37f6952a2130ac9ee32c53f6a660feb79bee8353c8e289eb60fdcefed91e
runtime_url=https://downloads.arduino.cc/cores/staging/avr-1.8.6.tar.bz2
runtime_sha256=ff1d17274b5a952f172074bd36c3924336baefded0232e10982f8999c2f7c3b6
neopixel_url=https://github.com/adafruit/Adafruit_NeoPixel/archive/refs/tags/1.15.5.tar.gz
neopixel_sha256=3aa189a5a397a13539fcb58ff297ab9dc4a4faf45115e48afd533f1337cb0f3b
bmp280_url=https://github.com/adafruit/Adafruit_BMP280_Library/archive/refs/tags/3.0.0.tar.gz
bmp280_sha256=54018faa0cb89ef25b54c79b1ab274e4010e9b2e41632446c72ac6ceed8f1241
sensor_url=https://github.com/adafruit/Adafruit_Sensor/archive/refs/tags/1.1.15.tar.gz
sensor_sha256=1763c21c969a74d69e4d29082c7458a2d474d51e5ad0e2c4803dda8e1c372d9a
servo_url=https://github.com/arduino-libraries/Servo/archive/refs/tags/1.3.0.tar.gz
servo_sha256=7b829d24f9165e9d2689d157568f066f290cbe41734a9384b9a06250a69e7993
ssd1306_url=https://github.com/adafruit/Adafruit_SSD1306/archive/refs/tags/2.5.17.tar.gz
ssd1306_sha256=5228d4d2e915f6a4aa15b681bcd27a9f848627f7542283dd3cb3b76445a32ef9
gfx_url=https://github.com/adafruit/Adafruit-GFX-Library/archive/refs/tags/1.13.0.tar.gz
gfx_sha256=8ab038fb445d99f320feb9d463c7afe4cd91475fd8ea9c4047be444aacbb3b29
busio_url=https://github.com/adafruit/Adafruit_BusIO/archive/refs/tags/1.17.4.tar.gz
busio_sha256=59efa3acd5466e381c1b0313d5f0e824832db1bb24e4e328667e12b7d235d56d
st7735_url=https://github.com/adafruit/Adafruit-ST7735-Library/archive/refs/tags/1.12.0.tar.gz
st7735_sha256=59e1ac75d93c048ace8882e7a8797940a7aec7e09b6fcc18030e6f3a208a886d
sh110x_url=https://github.com/adafruit/Adafruit_SH110X/archive/refs/tags/2.1.15.tar.gz
sh110x_sha256=1afefec847303f2a0038feda9b9afcfabb3c0f06a6341df020736a7364f2bda8
rtclib_url=https://github.com/adafruit/RTClib/archive/refs/tags/2.1.4.tar.gz
rtclib_sha256=8e930afc89a5a5fa9db6bc7a0b4565973dd13fbb92594fb8cfb5133990128dc7
tinygps_url=https://github.com/mikalhart/TinyGPSPlus/archive/refs/tags/v1.0.3.tar.gz
tinygps_sha256=9bad70d346a8f1ac2ba1ba1b4bed898fc17868725e98652f036e3c56562e0463
lcd_i2c_url=https://github.com/markub3327/LiquidCrystal_I2C/archive/refs/tags/2.0.0.tar.gz
lcd_i2c_sha256=627b804fae7b078796817b24f8ac83adc19ddaaeb2c6aaa8e1b3937befe08649
keypad_url=https://github.com/Chris--A/Keypad/archive/refs/tags/3.1.1.tar.gz
keypad_sha256=07f89b5802e02d2b91554f0d2e7cf51016be1833315d066d1d87e179ecfa90d5
ledcontrol_url=https://github.com/wayoda/LedControl/archive/refs/tags/1.0.6.tar.gz
ledcontrol_sha256=50c8d1f5c96ee5c40e77cc5f62f46ac7560e64cfcf574faee33744bfb6e9f119
md_max72xx_url=https://github.com/MajicDesigns/MD_MAX72XX/archive/refs/tags/v3.5.1.tar.gz
md_max72xx_sha256=27d2cb684d842cb358487fc4f0843c00fd7cacf7709a527fb76953c6f8204cab
md_parola_url=https://github.com/MajicDesigns/MD_Parola/archive/refs/tags/v3.7.7.tar.gz
md_parola_sha256=ba18aed1123b44fbc60995056a5d9bec9bc864df9c4298f8eb0f741aa4f3808a
liquidcrystal_url=https://github.com/arduino-libraries/LiquidCrystal/archive/refs/tags/1.0.7.tar.gz
liquidcrystal_sha256=3641e8f4175ee8c66bbbc7e93961cd8ef333b9cd3689aa83c2512a23ba68200c
onewire_url=https://github.com/PaulStoffregen/OneWire/archive/refs/tags/v2.3.8.tar.gz
onewire_sha256=dda972de499ac5bf738c92096c3e6180d38c1692a2e08673d0ac2c4ecc08af5b
dallas_url=https://github.com/milesburton/Arduino-Temperature-Control-Library/archive/refs/tags/v4.0.4.tar.gz
dallas_sha256=2f567e9857f220b3232f08c335663264e9a68b002f3b84e622811484e45a1adb
hx711_url=https://github.com/bogde/HX711/archive/refs/tags/0.7.5.tar.gz
hx711_sha256=a6fb961ddb29679bf8ee5ed51cfd9e4fed1fd9f274aabb1b531e4996c3dfb6c1
sd_url=https://github.com/arduino-libraries/SD/archive/refs/tags/1.3.0.tar.gz
sd_sha256=03f2573d0fddb36ddcdfc6fcf97147a9b9a246af5389be3e2b2ddebf28c6e12b
irremote_url=https://github.com/Arduino-IRremote/Arduino-IRremote/archive/refs/tags/v4.7.1.tar.gz
irremote_sha256=c872118d4afab7948b5a14004a1874ff410b2dfce1376b64eb5b1fe628354938

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "usage: $0 TOOLS_DIR [DOWNLOAD_DIR]" >&2
  exit 2
fi
mkdir -p "$1"
tools=$(cd "$1" && pwd)
downloads=${2:-$tools/dl}
mkdir -p "$downloads"
repo=$(cd "$(dirname "$0")/../../.." && pwd)

unpack() {
  local dir=$1 url=$2 sha256=$3
  # Two libraries can share a tag, so the name says which one it is.
  local archive=$downloads/$dir-${url##*/}
  [[ -d $tools/$dir ]] && return
  if [[ -f $archive ]]; then
    echo "$sha256  $archive" | sha256sum --check --quiet
  else
    curl -fsSL -o "$archive.part" "$url"
    echo "$sha256  $archive.part" | sha256sum --check --quiet
    mv "$archive.part" "$archive"
  fi
  rm -rf "$tools/$dir.part"
  mkdir "$tools/$dir.part"
  case $archive in
    *.tar.bz2) tar -xjf "$archive" -C "$tools/$dir.part" ;;
    *.tar.gz) tar -xzf "$archive" -C "$tools/$dir.part" ;;
    *)
      echo "sketches.sh: $url is not a .tar.bz2 or .tar.gz" >&2
      exit 1
      ;;
  esac
  mv "$tools/$dir.part" "$tools/$dir"
}
unpack avr-gcc-7.3.0 "$toolchain_url" "$toolchain_sha256"
unpack avr-runtime-1.8.6 "$runtime_url" "$runtime_sha256"
unpack adafruit-neopixel-1.15.5 "$neopixel_url" "$neopixel_sha256"
unpack adafruit-bmp280-3.0.0 "$bmp280_url" "$bmp280_sha256"
unpack adafruit-sensor-1.1.15 "$sensor_url" "$sensor_sha256"
unpack arduino-servo-1.3.0 "$servo_url" "$servo_sha256"
unpack adafruit-ssd1306-2.5.17 "$ssd1306_url" "$ssd1306_sha256"
unpack adafruit-gfx-1.13.0 "$gfx_url" "$gfx_sha256"
unpack adafruit-busio-1.17.4 "$busio_url" "$busio_sha256"
unpack adafruit-st7735-1.12.0 "$st7735_url" "$st7735_sha256"
unpack adafruit-sh110x-2.1.15 "$sh110x_url" "$sh110x_sha256"
unpack adafruit-rtclib-2.1.4 "$rtclib_url" "$rtclib_sha256"
unpack tinygpsplus-1.0.3 "$tinygps_url" "$tinygps_sha256"
unpack liquidcrystal-i2c-2.0.0 "$lcd_i2c_url" "$lcd_i2c_sha256"
unpack arduino-keypad-3.1.1 "$keypad_url" "$keypad_sha256"
unpack ledcontrol-1.0.6 "$ledcontrol_url" "$ledcontrol_sha256"
unpack md-max72xx-3.5.1 "$md_max72xx_url" "$md_max72xx_sha256"
unpack md-parola-3.7.7 "$md_parola_url" "$md_parola_sha256"
unpack arduino-liquidcrystal-1.0.7 "$liquidcrystal_url" "$liquidcrystal_sha256"
unpack onewire-2.3.8 "$onewire_url" "$onewire_sha256"
unpack dallastemperature-4.0.4 "$dallas_url" "$dallas_sha256"
unpack hx711-0.7.5 "$hx711_url" "$hx711_sha256"
unpack arduino-sd-1.3.0 "$sd_url" "$sd_sha256"
unpack arduino-irremote-4.7.1 "$irremote_url" "$irremote_sha256"

bin=$tools/avr-gcc-7.3.0/avr/bin
runtime=$tools/avr-runtime-1.8.6/avr-1.8.6
neopixel=$tools/adafruit-neopixel-1.15.5/Adafruit_NeoPixel-1.15.5
bmp280=$tools/adafruit-bmp280-3.0.0/Adafruit_BMP280_Library-3.0.0
sensor=$tools/adafruit-sensor-1.1.15/Adafruit_Sensor-1.1.15
servo=$tools/arduino-servo-1.3.0/Servo-1.3.0/src
ssd1306=$tools/adafruit-ssd1306-2.5.17/Adafruit_SSD1306-2.5.17
gfx=$tools/adafruit-gfx-1.13.0/Adafruit-GFX-Library-1.13.0
busio=$tools/adafruit-busio-1.17.4/Adafruit_BusIO-1.17.4
st7735=$tools/adafruit-st7735-1.12.0/Adafruit-ST7735-Library-1.12.0
sh110x=$tools/adafruit-sh110x-2.1.15/Adafruit_SH110x-2.1.15
spi=$runtime/libraries/SPI/src
rtclib=$tools/adafruit-rtclib-2.1.4/RTClib-2.1.4/src
tinygps=$tools/tinygpsplus-1.0.3/TinyGPSPlus-1.0.3/src
softserial=$runtime/libraries/SoftwareSerial/src
lcd_i2c=$tools/liquidcrystal-i2c-2.0.0/LiquidCrystal_I2C-2.0.0
keypad=$tools/arduino-keypad-3.1.1/Keypad-3.1.1/src
ledcontrol=$tools/ledcontrol-1.0.6/LedControl-1.0.6/src
md_max72xx=$tools/md-max72xx-3.5.1/MD_MAX72XX-3.5.1/src
md_parola=$tools/md-parola-3.7.7/MD_Parola-3.7.7/src
liquidcrystal=$tools/arduino-liquidcrystal-1.0.7/LiquidCrystal-1.0.7/src
onewire=$tools/onewire-2.3.8/OneWire-2.3.8
dallas=$tools/dallastemperature-4.0.4/Arduino-Temperature-Control-Library-4.0.4
hx711=$tools/hx711-0.7.5/HX711-0.7.5/src
sd=$tools/arduino-sd-1.3.0/SD-1.3.0/src
irremote=$tools/arduino-irremote-4.7.1/Arduino-IRremote-4.7.1/src
core=$runtime/cores/arduino
target=(-mmcu=atmega328p -DF_CPU=16000000L -I"$core" -I"$runtime/variants/standard")
c_flags=(-c -g -Os -w -std=gnu11 -ffunction-sections -fdata-sections -flto -fno-fat-lto-objects)
cpp_flags=(-c -g -Os -w -std=gnu++11 -fpermissive -fno-exceptions -ffunction-sections
  -fdata-sections -fno-threadsafe-statics -Wno-error=narrowing -flto)
s_flags=(-c -g -x assembler-with-cpp -flto)
link_flags=(-w -Os -g -flto -fuse-linker-plugin "-Wl,--gc-sections" -mmcu=atmega328p)

work=$(mktemp -d "$tools/build.XXXXXX")
trap 'rm -rf "$work"' EXIT

# A pattern that matches nothing stays literal, so its compile fails by name.
mapfile -t core_sources < <(cd "$core" && printf '%s\n' *.c *.cpp *.S | LC_ALL=C sort)
mkdir "$work/core"
for source in "${core_sources[@]}"; do
  object=$work/core/$source.o
  case $source in
    *.c) "$bin/avr-gcc" "${c_flags[@]}" "${target[@]}" "$core/$source" -o "$object" ;;
    *.cpp) "$bin/avr-g++" "${cpp_flags[@]}" "${target[@]}" "$core/$source" -o "$object" ;;
    *.S) "$bin/avr-gcc" "${s_flags[@]}" "${target[@]}" "$core/$source" -o "$object" ;;
  esac
  "$bin/avr-gcc-ar" rcs "$work/core.a" "$object"
done

wire=$runtime/libraries/Wire/src
mkdir "$work/wire"
"$bin/avr-g++" "${cpp_flags[@]}" "${target[@]}" -I"$wire" -I"$wire/utility" "$wire/Wire.cpp" \
  -o "$work/wire/Wire.cpp.o"
"$bin/avr-gcc" "${c_flags[@]}" "${target[@]}" -I"$wire/utility" "$wire/utility/twi.c" \
  -o "$work/wire/twi.c.o"
"$bin/avr-gcc-ar" rcs "$work/wire.a" "$work/wire/Wire.cpp.o" "$work/wire/twi.c.o"

# A clock other than 16 MHz. The 16 MHz archives above stay the ones every other sketch links.
clock_archives() {
  local cpu=$1
  local dest=$work/cpu-$cpu
  [[ -f $dest/core.a ]] && return
  mkdir -p "$dest/core" "$dest/wire"
  local clocked=(-mmcu=atmega328p -DF_CPU="${cpu}L" -I"$core" -I"$runtime/variants/standard")
  local source object
  for source in "${core_sources[@]}"; do
    object=$dest/core/$source.o
    case $source in
      *.c) "$bin/avr-gcc" "${c_flags[@]}" "${clocked[@]}" "$core/$source" -o "$object" ;;
      *.cpp) "$bin/avr-g++" "${cpp_flags[@]}" "${clocked[@]}" "$core/$source" -o "$object" ;;
      *.S) "$bin/avr-gcc" "${s_flags[@]}" "${clocked[@]}" "$core/$source" -o "$object" ;;
    esac
    "$bin/avr-gcc-ar" rcs "$dest/core.a" "$object"
  done
  "$bin/avr-g++" "${cpp_flags[@]}" "${clocked[@]}" -I"$wire" -I"$wire/utility" "$wire/Wire.cpp" \
    -o "$dest/wire/Wire.cpp.o"
  "$bin/avr-gcc" "${c_flags[@]}" "${clocked[@]}" -I"$wire/utility" "$wire/utility/twi.c" \
    -o "$dest/wire/twi.c.o"
  "$bin/avr-gcc-ar" rcs "$dest/wire.a" "$dest/wire/Wire.cpp.o" "$dest/wire/twi.c.o"
}

for dir in "$repo"/packages/engine/tests/firmware/sketch/*/ "$repo"/blocks/*/firmware/*/; do
  dir=${dir%/}
  name=$(basename "$dir")
  # The DevKitC block's sketch is ESP32 firmware. This toolchain is the AVR one.
  if grep -q 'rgbLedWrite' "$dir/$name.ino"; then
    continue
  fi
  firmware=$(dirname "$dir")
  # A Block on any other board is not an ATmega328P sketch.
  card=$(dirname "$firmware")/block.jsonc
  if [[ -f $card ]] && ! grep -Eq '"board": "(nano|pro-mini|uno)-board"' "$card"; then
    continue
  fi
  library=()
  archives=()
  sketch_target=("${target[@]}")
  core_a=$work/core.a
  wire_a=$work/wire.a
  if [[ -f $dir/f_cpu ]]; then
    cpu=$(tr -d '[:space:]' < "$dir/f_cpu")
    if [[ $cpu != 16000000 ]]; then
      clock_archives "$cpu"
      sketch_target=(-mmcu=atmega328p -DF_CPU="${cpu}L" -I"$core" -I"$runtime/variants/standard")
      core_a=$work/cpu-$cpu/core.a
      wire_a=$work/cpu-$cpu/wire.a
    fi
  fi
  if grep -q '^#include <Wire.h>' "$dir/$name.ino"; then
    library=(-I"$wire")
    archives=("$wire_a")
  fi
  if grep -q '^#include <EEPROM.h>' "$dir/$name.ino"; then
    library+=(-I"$runtime/libraries/EEPROM/src")
  fi
  if grep -q '^#include <Servo.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -DARDUINO_ARCH_AVR -I"$servo" \
      "$servo/avr/Servo.cpp" -o "$work/$name-servo.o"
    library+=(-I"$servo" -DARDUINO=10806 -DARDUINO_ARCH_AVR)
    archives+=("$work/$name-servo.o")
  fi
  if grep -q '^#include <Adafruit_NeoPixel.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -I"$neopixel" \
      "$neopixel/Adafruit_NeoPixel.cpp" -o "$work/$name-neopixel.o"
    library+=(-I"$neopixel" -DARDUINO=10806)
    archives+=("$work/$name-neopixel.o")
  fi
  if grep -q '^#include <Adafruit_BMP280.h>' "$dir/$name.ino"; then
    bmp_flags=(-I"$bmp280" -I"$busio" -I"$sensor" -I"$spi" -I"$wire" -DARDUINO=10806)
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${bmp_flags[@]}" \
      "$bmp280/Adafruit_BMP280.cpp" -o "$work/$name-bmp280.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${bmp_flags[@]}" \
      "$busio/Adafruit_I2CDevice.cpp" -o "$work/$name-i2cdevice.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${bmp_flags[@]}" \
      "$busio/Adafruit_SPIDevice.cpp" -o "$work/$name-spidevice.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${bmp_flags[@]}" \
      "$sensor/Adafruit_Sensor.cpp" -o "$work/$name-sensor.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" \
      "$spi/SPI.cpp" -o "$work/$name-spi.o"
    library+=("${bmp_flags[@]}")
    archives+=("$work/$name-bmp280.o" "$work/$name-i2cdevice.o" "$work/$name-spidevice.o" \
      "$work/$name-sensor.o" "$work/$name-spi.o")
  fi
  if grep -q '^#include <Adafruit_SSD1306.h>' "$dir/$name.ino"; then
    oled=(-DARDUINO=10806 -I"$ssd1306" -I"$gfx" -I"$busio" -I"$wire" -I"$spi")
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${oled[@]}" \
      "$ssd1306/Adafruit_SSD1306.cpp" -o "$work/$name-ssd1306.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${oled[@]}" \
      "$gfx/Adafruit_GFX.cpp" -o "$work/$name-gfx.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" "$spi/SPI.cpp" \
      -o "$work/$name-spi.o"
    library+=("${oled[@]}")
    archives+=("$work/$name-ssd1306.o" "$work/$name-gfx.o" "$work/$name-spi.o")
  fi
  if grep -q '^#include <Adafruit_ST7789.h>' "$dir/$name.ino"; then
    tft=(-DARDUINO=10806 -I"$st7735" -I"$gfx" -I"$busio" -I"$wire" -I"$spi")
    for src in "$st7735/Adafruit_ST7789.cpp" "$st7735/Adafruit_ST77xx.cpp" "$gfx/Adafruit_SPITFT.cpp" \
      "$gfx/Adafruit_GFX.cpp"; do
      obj=$work/$name-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${tft[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" "$spi/SPI.cpp" \
      -o "$work/$name-spi.o"
    library+=("${tft[@]}")
    archives+=("$work/$name-spi.o")
  fi
  if grep -q '^#include <Adafruit_SH110X.h>' "$dir/$name.ino"; then
    gray=(-DARDUINO=10806 -I"$sh110x" -I"$gfx" -I"$busio" -I"$wire" -I"$spi")
    for src in "$sh110x/Adafruit_SH110X.cpp" "$sh110x/Adafruit_SH1106G.cpp" "$gfx/Adafruit_GrayOLED.cpp" \
      "$gfx/Adafruit_GFX.cpp" "$busio/Adafruit_I2CDevice.cpp" "$busio/Adafruit_SPIDevice.cpp"; do
      obj=$work/$name-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${gray[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" "$spi/SPI.cpp" \
      -o "$work/$name-spi.o"
    library+=("${gray[@]}")
    archives+=("$work/$name-spi.o")
  fi
  if grep -q '^#include <LiquidCrystal_I2C.h>' "$dir/$name.ino"; then
    lcd=(-DARDUINO=10806 -I"$lcd_i2c" -I"$wire")
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${lcd[@]}" \
      "$lcd_i2c/LiquidCrystal_I2C.cpp" -o "$work/$name-lcd-i2c.o"
    library+=("${lcd[@]}")
    archives=("$work/$name-lcd-i2c.o" "${archives[@]}")
  fi
  if grep -q '^#include <RTClib.h>' "$dir/$name.ino"; then
    rtc=(-DARDUINO=10806 -I"$rtclib" -I"$busio" -I"$wire" -I"$spi")
    for src in "$rtclib/RTClib.cpp" "$rtclib/RTC_DS3231.cpp" "$busio/Adafruit_I2CDevice.cpp"; do
      obj=$work/$name-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${rtc[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    library+=("${rtc[@]}")
  fi
  if grep -q '^#include <TinyGPSPlus.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -I"$tinygps" \
      "$tinygps/TinyGPS++.cpp" -o "$work/$name-tinygps.o"
    library+=(-DARDUINO=10806 -I"$tinygps")
    archives+=("$work/$name-tinygps.o")
  fi
  if grep -q '^#include <SoftwareSerial.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$softserial" \
      "$softserial/SoftwareSerial.cpp" -o "$work/$name-softserial.o"
    library+=(-I"$softserial")
    archives+=("$work/$name-softserial.o")
  fi
  if grep -q '^#include <Keypad.h>' "$dir/$name.ino"; then
    kp=(-DARDUINO=10806 -I"$keypad")
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${kp[@]}" \
      "$keypad/Key.cpp" -o "$work/$name-key.o"
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${kp[@]}" \
      "$keypad/Keypad.cpp" -o "$work/$name-keypad.o"
    library+=("${kp[@]}")
    archives+=("$work/$name-key.o" "$work/$name-keypad.o")
  fi
  if grep -q '^#include <LedControl.h>' "$dir/$name.ino"; then
    lc=(-DARDUINO=10806 -I"$ledcontrol")
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${lc[@]}" \
      "$ledcontrol/LedControl.cpp" -o "$work/$name-ledcontrol.o"
    library+=("${lc[@]}")
    archives+=("$work/$name-ledcontrol.o")
  fi
  if grep -q '^#include <MD_MAX72xx.h>' "$dir/$name.ino"; then
    md_flags=(-DARDUINO=10806 -I"$md_max72xx" -I"$spi")
    mapfile -t md_sources < <(printf '%s\n' "$md_max72xx"/*.cpp | LC_ALL=C sort)
    for src in "${md_sources[@]}"; do
      obj=$work/$name-mdmax-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${md_flags[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" "$spi/SPI.cpp" \
      -o "$work/$name-spi.o"
    archives+=("$work/$name-spi.o")
    library+=("${md_flags[@]}")
  fi
  if grep -q '^#include <MD_Parola.h>' "$dir/$name.ino"; then
    parola_flags=(-DARDUINO=10806 -I"$md_parola" -I"$md_max72xx" -I"$spi")
    mapfile -t parola_sources < <(printf '%s\n' "$md_parola"/*.cpp | LC_ALL=C sort)
    for src in "${parola_sources[@]}"; do
      obj=$work/$name-parola-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${parola_flags[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    library+=(-I"$md_parola")
  fi
  if grep -q '^#include <LiquidCrystal.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$liquidcrystal" \
      "$liquidcrystal/LiquidCrystal.cpp" -o "$work/$name-liquidcrystal.o"
    library+=(-I"$liquidcrystal")
    archives+=("$work/$name-liquidcrystal.o")
  fi
  if grep -q '^#include <OneWire.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -I"$onewire" \
      "$onewire/OneWire.cpp" -o "$work/$name-onewire.o"
    library+=(-DARDUINO=10806 -I"$onewire")
    archives+=("$work/$name-onewire.o")
  fi
  if grep -q '^#include <SD.h>' "$dir/$name.ino"; then
    sd_flags=(-DARDUINO=10806 -I"$sd" -I"$spi")
    for src in "$sd/File.cpp" "$sd/SD.cpp" "$sd/utility/Sd2Card.cpp" "$sd/utility/SdFile.cpp" \
      "$sd/utility/SdVolume.cpp"; do
      obj=$work/$name-sd-$(basename "$src").o
      "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${sd_flags[@]}" "$src" -o "$obj"
      archives+=("$obj")
    done
    library+=("${sd_flags[@]}")
  fi
  if grep -q '^#include <SPI.h>' "$dir/$name.ino" && [[ ! -f $work/$name-spi.o ]]; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -I"$spi" "$spi/SPI.cpp" \
      -o "$work/$name-spi.o"
    library+=(-I"$spi")
    archives+=("$work/$name-spi.o")
  fi
  if grep -q '^#include <DallasTemperature.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -I"$dallas" -I"$onewire" \
      "$dallas/DallasTemperature.cpp" -o "$work/$name-dallas.o"
    library+=(-DARDUINO=10806 -I"$dallas")
    archives+=("$work/$name-dallas.o")
  fi
  if grep -q '^#include <HX711.h>' "$dir/$name.ino"; then
    "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" -DARDUINO=10806 -I"$hx711" \
      "$hx711/HX711.cpp" -o "$work/$name-hx711.o"
    library+=(-DARDUINO=10806 -I"$hx711")
    archives+=("$work/$name-hx711.o")
  fi
  if grep -q '^#include <IRremote.hpp>' "$dir/$name.ino"; then
    library+=(-DARDUINO=10806 -I"$irremote")
  fi
  "$bin/avr-g++" "${cpp_flags[@]}" "${sketch_target[@]}" "${library[@]}" -x c++ -include Arduino.h \
    "$dir/$name.ino" -o "$work/$name.o"
  "$bin/avr-gcc" "${link_flags[@]}" -o "$work/$name.elf" "$work/$name.o" "${archives[@]}" \
    "$core_a" -L"$work" -lm
  case $dir in
    "$repo"/blocks/*/firmware/*)
      out=$(dirname "$firmware")/build/$name.ino.hex
      mkdir -p "$(dirname "$out")"
      ;;
    *)
      out=$firmware/$name.hex
      ;;
  esac
  "$bin/avr-objcopy" -O ihex -R .eeprom "$work/$name.elf" "$out"
  "$bin/avr-size" "$work/$name.elf" | tail -n 1 | awk -v n="${dir#"$repo"/}" '{print n ": " $1 + $2 " flash bytes"}'
done
