#!/usr/bin/env bash
# Runs the near sweep, the session speed check and the slow-machine check in turn.
cd /home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
.scratch/near-sweep.sh > .scratch/near-sweep.log 2>&1
.scratch/sess-check.sh > .scratch/sess-check.log 2>&1
.scratch/slow.sh > .scratch/slow.log 2>&1
echo chain done
