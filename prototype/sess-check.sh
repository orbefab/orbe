#!/usr/bin/env bash
# Does the in-process session profiler run at the CLI session's speed? Same Blocks, alone.
set -u
cd /home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
O=$HOME/.cache/orbe/baseline/190a1d6be7592c3cc2efa16f17a8b385b86af2f9/orbe
for b in nano-oled-sh1106 nano-buzzer devkitc-lcd-st7789; do
  "$O" open --session sc-$b blocks/$b/scene.jsonc > /dev/null
  s=$(date +%s.%N)
  for i in $(seq 20); do "$O" step 100ms --session sc-$b > /dev/null; done
  e=$(date +%s.%N)
  "$O" close --session sc-$b > /dev/null
  echo "cli $b $(echo "$e - $s" | bc) s"
  .scratch/target-prof/release/examples/profile_session blocks/$b | python3 -c "import json,sys;d=json.load(sys.stdin);print('example',d['block'],d['steps_ms']/1e3,'s')"
done
