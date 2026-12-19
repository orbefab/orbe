#!/usr/bin/env bash
# The session path's profile for the 10 slowest Blocks on CI and nano-oled-sh1106, then the CLI
# against the profiler on three of them, so the two can be compared.
set -u
cd /home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
.scratch/target-prof/release/examples/profile_session \
  blocks/nano-max7219-scroll blocks/nano-dc-motor-mosfet blocks/nano-buzzer blocks/devkitc-oled-sh1106 \
  blocks/devkitc-lcd-st7789 blocks/devkitc-ds18b20 blocks/nano-max7219-matrix \
  blocks/devkitc-wifi-bmp280-poster blocks/devkitc-wifi-ntp-clock blocks/devkitc-bme280 blocks/nano-oled-sh1106 \
  > .scratch/profile/session.jsonl
.scratch/sess-check.sh > .scratch/sess-check.log 2>&1
echo done
