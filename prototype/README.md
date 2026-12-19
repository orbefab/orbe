# Release 2 measurement prototypes

Throwaway. Each script names its command in its header. The scripts expect the builder's layout,
with this worktree at `.scratch/proto` and run folders under `.scratch/`.

- `sweep.sh <scale>...` runs compare-runs with `ORBE_TOL_SCALE` set (the knob in newton.rs and lte.rs).
- `held.py`, `bar.py`, `adc.py` read two compare trees for the reading bar, the ADC nets and the ADC code edges.
- `near-sweep.sh` runs every Block's 2 s netlist and pack case with `ORBE_NEAR_OUT`; `near_counts.py` and `logic_near.py` count the margins.
- `edges.py` and `edge-sweep.py` are the edge and wiring sweep.
- `profile-all.sh` and `session-profile.sh` run `orbe-run run --profile` and `examples/profile_session`.
- `slow.sh` is the oversubscription and step-split check.
