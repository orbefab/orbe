#!/usr/bin/env bash
# Measures the buzzer's `hz` reading against the promise in packages/session/src/live/tone.rs,
# for this tree's tone.rs and a base commit's, and prints how many readings break it in each
# case, sampled every 100 us and every 1 ms.
#
# Usage: scripts/tone-cases.sh DIR [BASE]
#
# The cases are the sketch `melody` from 17 seeds and lengths and the hand-written `tone_cases`
# and `tone_stress`. `TONE_CASES` lists them in the form packages/session/tests/buzzer.rs's
# `harness_cases` reads, such as `melody:2545F491:200,tone_cases`. Each case is played once in a live session, and its
# events and pin edges are kept in DIR/<case>.edges, which stay valid until the sketches or the
# engine change. The edges are then replayed through each tone.rs every 100 us, as a session
# reads them. BASE, origin/main by default, is replayed once and kept as DIR/<case>.base.reads.
# This tree's tone.rs is replayed on every run. Each reading that breaks the promise is listed
# in DIR/<case>.<build>.bad. Against BASE, DIR/<case>.this.worse lists the readings that break
# it here but not in BASE, and after them those where BASE reads the note now playing, and not
# the note before it, and this tree does not. The table prints how many of each.
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "usage: scripts/tone-cases.sh DIR [BASE]" >&2
  exit 2
fi
mkdir -p "$1"
dir=$(cd "$1" && pwd)
base=${2:-origin/main}
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
export TONE_CASES_DIR=$dir
tone=packages/session/src/live/tone.rs

run() {
  scripts/queue.sh cargo nextest run -p orbe-session --no-fail-fast --run-ignored only "$@"
}

run --test suite buzzer::record_tone_cases

missing=0
for edges in "$dir"/*.edges; do
  [[ -f ${edges%.edges}.base.reads ]] || missing=1
done
if [[ $missing == 1 ]]; then
  cp "$tone" "$dir/tone.rs.this"
  trap 'cp "$dir/tone.rs.this" "$root/$tone"' EXIT
  git show "$base:$tone" > "$tone"
  # The replay builds each pin's track with `Track::new`, which an older tone.rs lacks.
  if ! grep -q 'fn new(signal: usize) -> Track' "$tone"; then
    printf '\nimpl Track {\n    fn new(signal: usize) -> Track {\n        Track { signal, flips: VecDeque::new() }\n    }\n}\n' >> "$tone"
  fi
  if ! grep -q '^mod replay;' "$tone"; then
    printf '\n#[cfg(test)]\nmod replay;\n' >> "$tone"
  fi
  TONE_CASES_BUILD=base run --lib replay_tone_cases
  cp "$dir/tone.rs.this" "$tone"
  trap - EXIT
fi

rm -f "$dir"/*.this.reads
TONE_CASES_BUILD=this run --lib replay_tone_cases
TONE_CASES_BUILDS=${TONE_CASES_BUILDS:-base,this} run --test suite buzzer::judge_tone_cases --no-capture
