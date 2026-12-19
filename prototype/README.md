# Shift-register records prototype

Throwaway measurement scripts for `ORBE_SHIFT_RECORDS=1`. Not for main.

- `cmp-both.sh` runs `scripts/compare-runs.sh` with records off, then on, into `.scratch/cmp-off` and `.scratch/cmp-on`.
- `shift_check.py <base-tree> <branch-tree>` checks held readings against docs/engine/bars.md, with the bus lines apart, and each record's bytes against the bits the base run's head target clocked in.
- `time-shift.sh` times the three Blocks' 2 s runs and tests and the s3-max7219-shifter case, base against records, three times each. `B` is the main baseline folder, and it reads the s3 proxy netlist from `.scratch/s3proxy`.
