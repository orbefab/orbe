---
name: engine-model
description: Change and check orbe's engine in packages/engine, packages/cores, packages/socs or packages/net, including speed work. Use before adding a circuit kind, device, core, chip or solver change. Not for a part's part.jsonc (write-part) or a Block (write-block).
metadata:
  internal: "true"
---

# Engine models

Makers act on the engine's verdicts and held readings. A wrong verdict that runs clean is the costliest engine bug, because nothing tells the maker. [docs/decisions.md](../../../docs/decisions.md#accuracy-dec-16-2026) holds the rule every change keeps. This skill says where a change goes, how to check it, and the habits past changes needed.

## Where a change goes

| Change | Where | Read first |
| --- | --- | --- |
| Analog kind, solved as conductances, sources and junctions | One file in `packages/engine/src/<group>/` and one row in `packages/engine/src/netlist/catalog.rs` | `docs/engine/add-a-kind.md` |
| Device on a pin or a bus | `packages/engine/src/device/<kind>/`, whose `model.rs` uses `orbe-model` and `std` alone | `docs/engine/model.md` |
| Microcontroller on an existing core | A chip crate in `packages/socs` on `orbe-mcu`, and a row in `packages/engine/src/mcu/mod.rs` | `docs/engine/mcu.md` |
| New instruction set | A core crate in `packages/cores` | `docs/engine/README.md#cores-and-chips` |
| Access point, router or broker | `packages/net` | `docs/engine/README.md#crates` |
| Stepping, error control or accuracy | `packages/engine/src` | `docs/engine/engine.md` |

A core never names a vendor's registers, and a chip crate never decodes a CPU's instructions, so a new chip on an existing core adds only a chip crate. A chip crate never depends on the engine, so it builds and tests alone. `scripts/core-deps.sh` fails on a crate edge that breaks this.

The contracts in `docs/engine/model.md` and `docs/engine/mcu.md` hold `run_until` split at any limit to the same run. A device or chip that changes its drives from a call the contract forbids panics in every build.

A run folder is the same on x86-64 and `wasm32-wasip1`, byte for byte, `created_at` aside. The lints keep it so.

- `clippy.toml` bans `HashMap` and `HashSet`, `Instant::now` and `SystemTime::now`, `mul_add`, and every float method whose result depends on the host's math library. Use `BTreeMap`, `BTreeSet` and the `libm` crate. `sqrt` stays, because IEEE 754 rounds it exactly.
- `scripts/check.sh lint` runs clippy with `-D warnings` on every target, tests included.
- Every crate takes the workspace lint `unsafe_code = "forbid"`.
- `packages/engine/scripts/wasi-check.sh` compares every example's folder from both targets in `scripts/check.sh full`.

A feature that takes more than one PR lands its engine code unwired, where no part, Block or skill reaches it, because a release tag ships everything on main and the catalog keeps a published part for good. A kind a part may name, or a format, waits behind the preview gate, with a run in `apps/orbe/tests/preview.rs`, as [contributing.md](../../../docs/contributing.md#unlaunched-features) says. Its parts, Blocks, skill text and README lines land together in one launch PR, as `AGENTS.md` says.

## Check against the sheet, or say so

- A mode or setting the model does not run is refused out loud. A chip ends the run with `chip.unsupported_setting`. A device calls `cx.broke(rule, at)`, which is a `chip.protocol` warning, as the BMP280 does for SPI. A register a chip does not keep warns `chip.unmodeled_register` at its first access. A quiet zero is a wrong answer the user cannot see.
- A part outside its ratings keeps working and warns with a `rating.*` diagnostic. A real part past its sheet often still runs for a while, and the warning is how the user learns it is at risk.
- One model per part kind. Nothing switches models during a run, and no full-physics twin stays beside a simplified model.
- Never skip the check on coil turn-off, power-on, inrush, a load step on a rail, or bridge dead time. A simpler model may carry the check only when the hard-case pack shows it fires wherever full physics fires.
- An unpowered part does nothing, as on the bench. It drives nothing, draws nothing and keeps no state the sheet says it loses. `MIN_SUPPLY_V`, `supply_released` and `supply_powered` in `docs/engine/model.md` carry this.
- Every number cites its datasheet beside it, with the revision and the table or section, as `packages/engine/src/device/bmp280/model.rs` does. Past models pasted a default from another part and invented ratings, and only a reader with the sheet open caught them.

## Test the power and time edge cases

Every model with a supply or a state gets these tests, because each one has shipped broken.

1. Unpowered at t = 0. The rail starts at 0 V. The part drives nothing and nothing warns.
2. Slow power-up and power-down ramps. A clean pass through the band from off to in range, or back, is a normal power cycle and stays silent. Earlier checks warned on every soft turn-on and unplug, and stayed silent when one step jumped the band, so test at a fine and a coarse step.
3. Supply sag and recovery. A sag below the minimum warns, loses what the sheet says it loses, and recovers when the rail returns. `rating.supply_low` and `chip.supply_cycling` in `docs/engine/diagnostics.md` say what warns.
4. One call against chunked calls against a rewind. A session split into many calls, with inputs that rewind it, writes what one batch run writes, bit for bit. `assert_split_reads_the_batch` in `packages/engine/tests/circuit/runs/supply_gate.rs` and `advance_in_chunks` in `packages/engine/tests/circuit/runs/session.rs` do this.

A power-up output that depends on an input, such as an output enable, takes that input's level in `supply_powered(levels)` at the same instant. One that waited for the next stop came up wrong for a step.

The engine copies a device or chip on every landing and rewind. Write `State::copy_from` or `clone_from` so it reuses buffers and copies only what changed, because the default copies or reallocates the whole state each time.

## The check loop

Run only the checks your change touches before each commit. Run each cargo command through `scripts/queue.sh`, which waits for the shared per-user check lock, because builds and test runs that overlap on one machine run it out of memory.

```sh
scripts/queue.sh cargo nextest run -p orbe-engine                                           # or the crate you touched
scripts/queue.sh cargo nextest run -p orbe-engine --test circuit --run-ignored only <name>  # or another touched test target
uv run packages/engine/scripts/ngspice_refs.py --check [path ...]                           # only for an analog kind, ne555, or a checked circuit (needs ngspice-42)
```

Limit `--run-ignored only` to the test targets the change touches, not every target, because CI's `engine-circuits` job runs the full ignored circuit suite. Run `ngspice_refs.py --check` only when the change touches an analog kind, `ne555`, or a checked circuit under `packages/engine/tests/circuits/`, `packages/engine/tests/circuit/fixtures/` or `packages/engine/tests/circuit/catalog/`. Leave `scripts/core-deps.sh` to CI, which runs it in `lint`.

A new analog kind commits its `deck.cir` and `ngspice.json`, or says why it has none under Skips in `docs/engine/reference.md`.

Diff the run manifest against the merge base once per PR. Run it only when the change reaches circuits or Blocks that already run. An unwired change, which nothing a user runs reaches, skips it.

```sh
base=$(scripts/main-baseline.sh "$(git merge-base origin/main HEAD)")
scripts/run-hashes.sh > /tmp/hashes-branch
diff -u "$base/run-hashes" /tmp/hashes-branch
```

`scripts/main-baseline.sh` builds a commit once per machine and keeps its manifest, its release `orbe` and `orbe-run`, each Block's `orbe test -v` output in `$base/orbe-test/`, and each Block's netlist in `$base/netlists/`. Use it instead of building the base yourself, because a second build of main costs minutes and gigabytes, and the next check reuses the first.

Compare every Block and the hard-case pack against the merge base with the compare tool, under the same condition. It names each verdict that changed and each reading's worst move, which a hash line does not. [docs/engine/README.md](../../../docs/engine/README.md#comparing-a-branch) says how it picks the base and what it passes on.

```sh
scripts/compare-runs.sh               # every Block and pack case, about ten minutes
scripts/compare-runs.sh <name> ...    # only these Blocks or pack cases
```

Every changed line is explained in the PR, because each line is a result a maker can see change. A refactor moves no line. A simplification shows, with the compare tool in a release build, no verdict change and every held reading within the bar on every Block and the hard-case pack, and the same PR deletes the old model. A bug fix that changes results cites the datasheet, ngspice or a bench capture. A new example adds its own lines and changes no others.

What a clean run does not prove.

- Matching LEDs, pins and screens in `observations.json` does not prove the analog traces or the currents. Compare `traces/` and the ratings in `diagnostics.json` too.
- The ngspice suite skips every example with a chip other than the 555, an `op_amp`, or `npn-blinker`, so a microcontroller, device chip or op-amp change has no analog reference there.
- `scripts/run-hashes.sh` and `scripts/compare-runs.sh` cover only the examples, Blocks and pack cases that exist. A case none of the Blocks reaches joins the hard-case pack in its own PR, naming its source. `packages/engine/tests/pack/README.md` says how.
- `orbe-device-check` proves only that a `model.rs` names nothing but `orbe-model` and `std`.

## Speed

Speed comes from fewer solves. The one way to leave physics out is a guarded shortcut, as the transistor switch in `packages/engine/src/shortcut.rs` is. It keeps the exact static law, returns to full physics for the rest of the run when any guard trips, and keeps every observation and warning what full physics gives. Each card it touches says what the trace leaves out, and a batch run keeps it off so the ngspice references still check the exact model. Skip idle work, solve less of the circuit, or reuse a factorization. Do not raise a tolerance, a floor or Newton's limits, because users read the currents and voltages those bounds hold. A small voltage floor on supply capacitors made a board run five times faster, moved its capacitor currents by several percent and raised a false rating warning.

- Speed targets match what each use needs (`docs/wasm.md#speed`). Catalog Blocks in the browser keep Worker 1x at least 1.5x real time and first picture at most 5 s, while a switched power stage that stays on full physics may run below 1x in the browser as labelled slow motion. A Block under the Worker bar has an `EXEMPT` entry in `packages/wasm/tests/speed.mjs` with the date it was set, its measured Worker floor and a one-line reason. The check fails when that Block runs more than 20% below its floor. An entry with only `firstPicture` waives the 5 s budget and leaves the Block on the 1.5x bar.
- A scene should still reach 0.25x real time natively, or 0.15x for a switched power stage, so multi-second steps stay inside the step timeouts. The regression gate is the stored floor, including when the Block is already under that target. `scripts/run-hashes.sh --time` times every Block, DevKitC included, prints simulated seconds per wall second, and fails more than 20% below the floor in `scripts/block-speed-floors`. Leave `--time` off when you diff two manifests.
- knob-dial also runs on the page thread under Chrome's 4x CPU throttle and fails more than 20% below its own floor in `PAGE`. A 1.25x line used to watch that thread for every AVR Block and did not fail the check. It watched play rate on the page thread, from when simulation ran there. knob-dial was the Block under the line, so the line is gone and that Block keeps the run. A floor is not a reason for a physics shortcut.
- Slow never changes a result at a given simulated time. A change that makes a result depend on speed is a bug.
- A part inside a board or module is detail. A stand-in for it keeps the board's held readings within the bar and the checks that are never skipped, and its card says what stands in for what.
- A core's or chip's fast path gives the same results as plain stepping, bit for bit, and a default-build test runs both and compares every state the host can read, as `packages/socs/microchip/tests/counted_runs.rs` and `packages/cores/xtensa/tests/inline.rs` do. `Ratings::through` in `packages/engine/src/ratings.rs` samples a skipped probe anyway in a debug build and asserts it found nothing.
- Measure on a quiet machine with nothing else building, at a 1-minute load under 2. The browser check has missed its bar under load and passed on a quiet rerun. `scripts/compare-throughput.sh` refuses to time above that load. `scripts/check-speed.sh`, `scripts/compare-throughput.sh` and `scripts/run-hashes.sh --time` wait for the machine to themselves. Run any other timing step after its build, alone in a `scripts/queue.sh --quiet` call.
- Run `scripts/check-speed.sh` on the merge base and the branch and compare the medians. `docs/wasm.md#speed` says how it measures. `--profile BLOCK` names the hot functions on the page thread at 4x. `scripts/run-hashes.sh --time` times each native circuit and every Block. `RUNNER="$base/orbe-run" scripts/run-hashes.sh --time` times the merge base's runner from `scripts/main-baseline.sh`.
- Run `scripts/check.sh full` on any change meant to make the engine faster. It adds the browser speed check and the wasm parity check that `fast` skips.
- An `EXEMPT` entry that sets a floor is not a speed fix, because the check stops holding the Block to the Worker 1.5x bar. The floor only stops a further drop. Set a speed floor from a quiet measurement of the check that reads it. Do not lower a speed floor to let a slowdown pass.

## Docs

A model's doc holds its contract. It says what the model does and guarantees, and what it simplifies or leaves out. Derivations go in comments beside the code, or nowhere when the code and tests already say it. A list the code holds, such as diagnostic codes or format fields, is generated from it.
