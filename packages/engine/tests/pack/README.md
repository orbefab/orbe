# Hard-case pack

Circuits where a simpler model could get a verdict wrong, such as a coil turned off, a bridge's dead time and shoot-through, or a level shifter's slow rise. No Block reaches most of them. Each case runs on full physics with `orbe-run` alone and records the warnings it raises there, so a change to a model shows whether its checks still fire where full physics fires.

`scripts/compare-runs.sh` runs every case on a base commit and on the working tree and compares the two, as [the engine docs](../../../../docs/engine/README.md#comparing-a-branch) say.

It exits 0 when every case's verdicts are the same, 1 when one changed, 2 when it cannot read a run folder in full, and 3 when a run cannot write its folder. [run-folder.md](../../../../docs/engine/run-folder.md#comparing-two-runs) says what each code covers, and how a bench capture compares with a case on the files both hold.

## A case

Each case is a folder named for it, holding two files, and a `blobs` folder when its netlist names blobs.

- `netlist.json` is a transient netlist v1, as [netlist.md](../../../../docs/engine/netlist.md) gives it. Keep its run under about 10 s on a release `orbe-run`, since CI runs it in debug and each comparison runs it twice.
- `case.json` names the case's source, says what it covers, and lists the warnings full physics raises on it.
- `blobs` holds each blob the netlist names, such as an ESP32-S3 app and its partition table, each file named by its SHA-256, as [Blobs](../../../../docs/engine/netlist.md#blobs) says. `orbe-run run` reads that folder beside the netlist. The ESP32-S3 ROM stays out, since the test reads the copy in `packages/scene/rom` and `scripts/compare-runs.sh` passes the cache `packages/engine/scripts/blobs.sh` fills. The sketch behind an app goes in `packages/engine/tests/firmware`, and its NOTICE says how the app was built.

```json
{
  "covers": "What the circuit is and which check it holds, in a sentence or three.",
  "source": {
    "kind": "real_build",
    "says": "Where the case came from, so a reader can find it again."
  },
  "warnings": [
    {
      "code": "rating.current",
      "refs": [
        "#d_ls.i"
      ]
    }
  ]
}
```

`source.kind` is one of these.

- `real_build`, a build someone made, in orbe or on a bench.
- `bench`, a measurement on a real board.
- `report`, a bug report or an issue.
- `past_escape`, a wrong answer orbe gave that a test did not catch.
- `written`, a circuit written to stand for a case before any of the above gave one.

`warnings` holds each diagnostic of a full-physics run, in the run's order, by `code` and `refs`, its kind, part and pin.

## Add a case

1. Make the folder under `packages/engine/tests/pack/` and put the netlist in it as `netlist.json`.
2. Write `case.json` with `covers` and `source`, and `"warnings": []`.
3. Add the folder's name to `cases!` in `packages/engine/tests/circuit/pack.rs`, with `_` for `-`. That makes its test.
4. Record its warnings with `ORBE_BLESS=1 scripts/queue.sh cargo nextest run -p orbe-engine --test circuit --run-ignored only pack::<name>`, and read the `warnings` it wrote. A warning full physics should raise and does not is a model to fix, not a case to record.
5. Check it with `scripts/queue.sh cargo nextest run -p orbe-engine --test circuit --run-ignored all pack::`.

A case joins in its own PR, which names its source.
