# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Write each example's ngspice reference from its netlist.json.

    uv run packages/engine/scripts/ngspice_refs.py [--check]
        [packages/engine/tests/circuits/<name> | packages/engine/tests/circuit/fixtures/<name> ...]

For every example it translates netlist.json into deck.cir, runs `ngspice -b`
on it, and writes the operating point, or the transient waveforms, to
ngspice.json. A chip's latch edges and a relay's contact edges go to tran.logic. With no example arguments
it takes every packages/engine/tests/circuits/*/netlist.json, then every
packages/engine/tests/circuit/fixtures/*/netlist.json, the circuits the reference tests
run. `--check` regenerates in memory and
exits 1 if any committed byte differs, or if a skipped example already has
deck.cir or ngspice.json. For an example with a chip or a relay it also runs release `orbe-run` from cargo's
target directory, so `CARGO_TARGET_DIR` selects that binary, and exits 1 unless the run's
logic.vcd reads back as its observations.logic summary. stdout is one
JSON document. The examples run side by side, one per CPU, and the report keeps their order.

A part with no kind, an unknown kind, a kind that runs firmware, a part with no
pins, or a missing pin raises Skip. The example `npn-blinker` raises Skip too,
because ngspice aborts that deck at the deck's options with Timestep too small.
The script exits when ngspice's log shows the operating point left the plain
Newton iteration, and `--check` exits the same way. The message names the
example and ngspice's lines. A transient deck with an inductor or a relay takes
reltol=1e-5, a breakpoint source per corner held to the stop, and a step cap of
stop/60000, and the script exits when ngspice has no point at one of the
netlist's corners. `packages/engine/scripts/tests/test_ngspice_refs.py` checks the skip paths,
the source deck lines, the inductor and relay deck lines, the corner check, the contact edges,
the bounce test vectors, the VCD reader and its summary, the bare flyback summary, and that
refusal. The regulator deck and the refusal cases run ngspice. The rest do not. Without
ngspice-42 on PATH, those cases fail. A fixture directory that contains `rows-skipped` keeps the collector
peak, the collector minimum and the release edge. `p-relay-npn-bare` is that
fixture. Its rows are not stored. A fixture without that file keeps its rows. A fixture
directory that contains `free-running` takes reltol=1e-7 and vntol=1e-10. `ne555-ring-rail` is
that fixture.
"""

import functools
import hashlib
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

from bounce import switch_edges

ROOT = Path(__file__).resolve().parents[3]
FORMAT = 0
OPTIONS = "temp=25 tnom=25 reltol=1e-9 abstol=1e-15 vntol=1e-12 gmin=1e-12"
# A transient deck with an inductor. At reltol=1e-9 ngspice crawls on a coil that carries
# almost no current, and at 1e-6 or 1e-7 it stops at a transistor's turn-off. Its step is
# capped at stop/60000, and its points are read at the engine's rows.
INDUCTOR_OPTIONS = "temp=25 tnom=25 reltol=1e-5 abstol=1e-15 vntol=1e-12 gmin=1e-12"
INDUCTOR_TMAX = 60_000
# A fixture with this file runs an NE555 free beside a circuit that times itself. ngspice-42
# stops that deck with Timestep too small at reltol=1e-9 and at 1e-8, so it takes these. The
# file's text says why its rows are compared on the ring alone.
FREE_RUNNING_FILE = "free-running"
FREE_RUNNING_OPTIONS = "temp=25 tnom=25 reltol=1e-7 abstol=1e-15 vntol=1e-10 gmin=1e-12"
RAW = "op.raw"
TRAN_RAW = "tran.raw"
EDGES_RAW = "edges.raw"
CHIPS = ("ne555",)
# A relay's coil and a motor's winding are inductors, so their decks take the inductor deck's
# settings.
COILS = ("inductor", "relay", "dc_motor")
FIRMWARE = ("atmega328p", "esp32s3")
TRANSISTORS = ("npn", "pnp", "nmos", "pmos")
BJT_KINDS = ("npn", "pnp")
MOS_KINDS = ("nmos", "pmos")
# Each BJT field's .model parameter. `mje=0 mjc=0` makes the depletion capacitances constant.
BJT_CARD = (
    ("is", "saturation_current"),
    ("bf", "forward_beta"),
    ("br", "reverse_beta"),
    ("nf", "forward_emission"),
    ("nr", "reverse_emission"),
    ("vaf", "early_voltage"),
    ("rb", "base_resistance"),
    ("rc", "collector_resistance"),
    ("re", "emitter_resistance"),
    ("cje", "base_emitter_capacitance"),
    ("cjc", "base_collector_capacitance"),
)
# Optional BJT fields omitted from a card when absent so ngspice keeps its default.
BJT_OPTIONAL_CARD = (("ikf", "forward_knee_current"),)
# Level 1 parameters the netlist names. `l=w` and `is=0` are written on the device line and the card.
# Capacitances are plain elements, so a default `tox` cannot add Meyer caps.
MOS_CARD = (
    ("vto", "threshold_voltage"),
    ("kp", "transconductance_parameter"),
    ("lambda", "channel_length_modulation"),
)
MOS_CAPS = (
    ("gs", "gate_source_capacitance"),
    ("gd", "gate_drain_capacitance"),
    ("ds", "drain_source_capacitance"),
)
# A chip deck caps ngspice's step at stop/400000 and linearizes the waveform onto stop/2000.
CHIP_TMAX = 400_000
CHIP_GRID = 2_000
# The significant digits a reference keeps of a voltage, a current or a power, as `shortened` says.
# The tests compare within 1e-3, and more digits than this only make the files bigger.
DIGITS = 7
# The engine's conductance from every net to ground.
ENGINE_GMIN = 1e-12
# k*T/q at 298.15 K, the same product as Junction::VT.
VT = 1.380649e-23 * 298.15 / 1.602176634e-19
# The engine's first step after a contact edge or a source jump. The Rust test pins both.
EDGE_RAMP_PS = 1000
# A bridge's stage ramps faster. Its output slews at tens of volts a microsecond, so a row on
# the slope reads half a ramp late.
STAGE_RAMP_PS = 100
# Knots strictly before the stop, including the one at t = 0. This bounds the
# deck's size. The engine's rows come from its grid, not from the knots, so a
# skipped deck can still be a run that finishes.
KNOT_CAP = 100_000
# A transient with more saved points than this stores the engine's grid and
# each column's span over ngspice's own points. The largest dense reference is
# the nmos-pulse fixture at 2745 points. docs/engine/reference.md names this number.
POINT_CAP = 3000
# So does one with more saved points than this for each row of the engine's grid.
POINTS_PER_ROW = 30
# A fixture with this file keeps the collector peak, the minimum and the release.
# `p-relay-npn-bare` is the one that has it. The text is `ngspice.json`'s `rows_skipped`.
ROWS_SKIPPED_FILE = "rows-skipped"
# ngspice-42 prints these in cktop.c and optran.c only after the plain Newton
# operating point failed or was skipped. The `noopiter` help text is not a log line.
OP_FALLBACKS = (
    "Starting dynamic gmin stepping",
    "Dynamic gmin stepping failed",
    "Starting true gmin stepping",
    "True gmin stepping failed",
    "Starting spice3 gmin stepping",
    "spice3 gmin stepping failed",
    "Starting source stepping",
    "source stepping failed",
    "Transient op started",
    "Transient op failed",
    "The operating point could not be simulated successfully.",
)


class Skip(Exception):
    """The netlist has something this translator does not write."""


@dataclass(frozen=True)
class Negated:
    """A vector whose ref reads the other way round, such as a current source's current."""

    ref: str


@dataclass(frozen=True)
class BridgeBranch:
    """A current inside a bridge from net `a` to net `b`, whose power is part of the heat `ref`."""

    ref: str
    a: str
    b: str


@dataclass(frozen=True)
class Scaled:
    """A vector that is its ref times `factor`, such as a motor's back-EMF node read as rpm."""

    ref: str
    factor: float


@dataclass(frozen=True)
class GateCurrent:
    """A MOSFET gate ammeter. It is not an engine column. Pin power reads it."""

    ref: str


@dataclass(frozen=True)
class RegulatorPass:
    """The pass-branch ammeter. `iout` is its negation and `iin` adds the ground ammeter."""

    ref: str


@dataclass(frozen=True)
class RegulatorGround:
    """The ground-current ammeter of a linear regulator, paired with `RegulatorPass`."""

    ref: str


class RegulatorBack(RegulatorGround):
    """The ammeter of a linear regulator's reverse diode, from `out` to `in`."""


def main(argv):
    check = "--check" in argv
    targets = [Path(a) for a in argv if a != "--check"]
    if not targets:
        targets = [
            p.parent
            for folder in (
                "packages/engine/tests/circuits",
                "packages/engine/tests/circuit/fixtures",
                "packages/engine/tests/circuit/catalog",
            )
            for p in sorted((ROOT / folder).glob("*/netlist.json"))
        ]
    report = report_examples(targets, check, ngspice_version())
    print(json.dumps(report, indent=2))
    return exit_code(report)


def report_examples(targets, check, version):
    report = {"ngspice": version, "checked" if check else "written": [], "skipped": []}
    if check:
        report["drift"] = []
        report["logic"] = []
    examples = [example.resolve() for example in targets]
    # Each example runs ngspice in its own temporary folder, so they run side by side. The report
    # keeps the order of the examples, and an exit is the first one in that order.
    with ThreadPoolExecutor(max_workers=os.cpu_count() or 1) as pool:
        outcomes = list(pool.map(lambda example: outcome(example, check, version), examples))
    for example, (files, skip, logic) in zip(examples, outcomes, strict=True):
        label = label_of(example)
        if skip is not None:
            entry = {"example": label, "reason": str(skip)}
            committed = [n for n in ("deck.cir", "ngspice.json") if (example / n).is_file()]
            if check and committed:
                verb = "was" if len(committed) == 1 else "were"
                entry["failure"] = f"committed {' and '.join(committed)} {verb} not checked"
            report["skipped"].append(entry)
            continue
        if check:
            for name, text in files.items():
                path = example / name
                if not path.is_file() or path.read_bytes() != text.encode():
                    report["drift"].append(f"{label}/{name}")
            report["checked"].append(label)
            if logic is not None:
                report["logic"].append({"example": label, "ok": logic})
        else:
            for name, text in files.items():
                write_atomic(example / name, text)
            report["written"].append(label)
    return report


def netlist_of(example):
    return json.loads((example / "netlist.json").read_bytes())


def outcome(example, check, version):
    """The example's files, its Skip, and with `check` whether its logic reads back."""
    try:
        files = generate(example, version)
    except Skip as skip:
        return None, skip, None
    logic = logic_reads_back(example) if check and has_logic(netlist_of(example)) else None
    return files, None, logic


def label_of(example):
    try:
        return str(example.relative_to(ROOT))
    except ValueError:
        return example.as_posix()


def exit_code(report):
    unchecked = any("failure" in entry for entry in report["skipped"])
    unread = any(not entry["ok"] for entry in report.get("logic", []))
    return 1 if report.get("drift") or unchecked or unread else 0


def has_chip(netlist):
    return any(part.get("kind") in CHIPS for part in netlist["parts"])


def has_logic(netlist):
    return has_chip(netlist) or any(part.get("kind") == "relay" for part in netlist["parts"])


def release_orbe_run():
    """The release `orbe-run` cargo just built. `cargo metadata` honors `CARGO_TARGET_DIR`."""
    metadata = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    target = json.loads(metadata.stdout).get("target_directory")
    if not target:
        sys.exit("ngspice_refs: cargo metadata printed no target directory")
    runner = Path(target) / "release" / "orbe-run"
    if not runner.is_file():
        sys.exit(f"ngspice_refs: no orbe-run at {runner}")
    return runner


BUILT = threading.Lock()


@functools.cache
def build_orbe_run():
    """Builds release `orbe-run`, once, for the first example that runs it."""
    subprocess.run(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--quiet",
            "-p",
            "orbe-engine",
            "--features",
            "runner",
            "--bin",
            "orbe-run",
        ],
        cwd=ROOT,
        check=True,
    )


def logic_reads_back(example):
    """Runs release `orbe-run` and reads its logic.vcd back as observations.logic."""
    with BUILT:
        build_orbe_run()
    runner = release_orbe_run()
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp, "run")
        subprocess.run(
            [runner, "run", example / "netlist.json", "--out", out],
            capture_output=True,
            check=True,
        )
        observations = json.loads((out / "observations.json").read_bytes())
        return summary(read_vcd((out / "traces/logic.vcd").read_text())) == observations["logic"]


def summary(signals):
    """observations.logic from `read_vcd`'s edges: each signal's levels, count and times."""
    out = {}
    for ref, signal in signals.items():
        edges = signal["edges"]
        out[ref] = {
            "initial": signal["initial"],
            "final": edges[-1]["level"] if edges else signal["initial"],
            "count": len(edges),
            "first_ps": edges[0]["t_ps"] if edges else None,
            "last_ps": edges[-1]["t_ps"] if edges else None,
        }
    return out


def read_vcd(text):
    """`{ref: {initial, edges: [{t_ps, level}]}}` from a logic.vcd."""
    tokens = text.split()
    refs = {}
    scope = None
    signals = {}
    at = None
    k = 0
    while k < len(tokens):
        token = tokens[k]
        if token == "$scope":
            scope = tokens[k + 2]
            k += 4
        elif token == "$upscope":
            scope = None
            k += 2
        elif token == "$var":
            ident, name = tokens[k + 3], tokens[k + 4]
            refs[ident] = f"#{scope}.logic.{name}"
            k += 6
        elif token == "$timescale":
            k = tokens.index("$end", k) + 1
        elif token in ("$enddefinitions", "$dumpvars", "$end"):
            k += 1
        elif token.startswith("#"):
            at = int(token[1:])
            k += 1
        else:
            level = {"0": "low", "1": "high"}[token[0]]
            ref = refs[token[1:]]
            if ref not in signals:
                signals[ref] = {"initial": level, "edges": []}
            else:
                signals[ref]["edges"].append({"t_ps": at, "level": level})
            k += 1
    return signals


def ngspice_version():
    out = subprocess.run(["ngspice", "-v"], capture_output=True, text=True, check=True).stdout
    match = re.search(r"ngspice-\d+", out)
    if not match:
        raise SystemExit(f"no version in `ngspice -v` output: {out!r}")
    return match.group(0)


def bare_fixture(example):
    """The directory contains `rows-skipped`. Its rows are not stored.

    `p-relay-npn-bare` is that fixture. A directory without the file keeps its
    rows, including one with an LED across the coil.
    """
    return (example / ROWS_SKIPPED_FILE).is_file()


def rows_skipped_reason(example):
    """The `rows_skipped` sentence, from the fixture's `rows-skipped` file."""
    return (example / ROWS_SKIPPED_FILE).read_text().strip()


def narrow_save(deck, voltage, current):
    """The deck saves the collector voltage and the coil current, and nothing else."""
    found = 0
    lines = []
    for line in deck.splitlines():
        if line.startswith("save "):
            found += 1
            line = f"save {voltage} {current}"
        lines.append(line)
    if found != 1:
        raise SystemExit(f"a bare flyback deck has {found} save lines")
    return "\n".join(lines) + "\n"


def bare_interval(times, current, at_ps):
    """The ngspice interval whose chord holds `at_ps`, in the comparison's indexing."""
    picoseconds = [time * 1e12 for time in times]
    after = next((index for index, time in enumerate(picoseconds) if time > at_ps), len(picoseconds))
    index = min(max(after, 1), len(picoseconds) - 1)
    return times[index - 1], times[index], current[index - 1], current[index]


def bare_summary(times, voltage, current, pull_in, drop_out):
    """The collector extreme and the one release, from ngspice's own points."""
    release = [edge for edge in contact_edges(times, current, pull_in, drop_out) if edge["level"] == "low"]
    if len(release) != 1:
        raise SystemExit(f"a bare flyback has {len(release)} release edges")
    at = release[0]["t_ps"]
    start, stop, left, right = bare_interval(times, current, at)
    if stop == start or right == left:
        raise SystemExit("a bare flyback coil current is flat around the release")
    return {
        "peak": max(voltage),
        "minimum": min(voltage),
        "t_ps": at,
        "span": max(current) - min(current),
        "t_s": [start, stop],
        "i": [left, right],
    }


def bare_files(example, netlist, netlist_bytes, version):
    """`deck.cir` and a `ngspice.json` of the three compared numbers."""
    deck, _mapping = translate(example.name, netlist)
    transistor = next(part for part in netlist["parts"] if part["kind"] in BJT_KINDS)
    relay = next(part for part in netlist["parts"] if part["kind"] == "relay")
    collector = transistor["pins"]["collector"]
    if collector not in (relay["pins"]["coil_a"], relay["pins"]["coil_b"]):
        raise SystemExit(f"{example.name}: the collector is not a coil pin")
    voltage = f"v({collector.lower()})"
    current = f"i(vx_{relay['name'].lower()}_am)"
    deck = narrow_save(deck, voltage, current)
    label = label_of(example)
    vectors = run_ngspice(deck, [TRAN_RAW], label)[0]
    missed_corners(label, corner_times(netlist), vectors["time"])
    summary = bare_summary(
        vectors["time"],
        vectors[voltage],
        vectors[current],
        float(relay["pull_in_current"]["value"]),
        float(relay["drop_out_current"]["value"]),
    )
    reference = {
        "format": FORMAT,
        "netlist_sha256": hashlib.sha256(netlist_bytes).hexdigest(),
        "deck_sha256": hashlib.sha256(deck.encode()).hexdigest(),
        "ngspice": version,
        "options": deck_options(netlist),
        "rows_skipped": rows_skipped_reason(example),
        "collector": f"#net.{collector}",
        "peak": summary["peak"],
        "minimum": summary["minimum"],
        "release": {
            "ref": f"#{relay['name']}.logic.contact",
            "t_ps": summary["t_ps"],
            "coil": f"#{relay['name']}.i",
            "span": summary["span"],
            "t_s": summary["t_s"],
            "i": summary["i"],
        },
    }
    return {"deck.cir": deck, "ngspice.json": reference_text(reference)}


def reference_text(reference):
    """The text of `ngspice.json`, whose voltages, currents and powers have `DIGITS` digits."""
    return json.dumps(shortened(reference), indent=2, sort_keys=True) + "\n"


def shortened(value):
    """`value` with each float to `DIGITS` significant digits, but for two kinds that keep all of
    theirs. ngspice's own points can sit less than a picosecond apart, so a time does. The tests
    compare a series within a share of its span, so one that hardly moves does too."""
    if isinstance(value, float):
        return float(f"{value:.{DIGITS}g}")
    if isinstance(value, list):
        return value if stands_still(value) else [shortened(item) for item in value]
    if isinstance(value, dict):
        return {key: item if key == "t_s" else shortened(item) for key, item in value.items()}
    return value


def stands_still(series):
    """Whether `series` is numbers that move by less than a thousandth of the largest."""
    if not series or not all(isinstance(item, float) for item in series):
        return False
    return max(series) - min(series) < 1e-3 * max(map(abs, series))


def generate(example, version):
    netlist_bytes = (example / "netlist.json").read_bytes()
    netlist = json.loads(netlist_bytes)
    if bare_fixture(example):
        return bare_files(example, netlist, netlist_bytes, version)
    deck, mapping = translate(example.name, netlist)
    deck, options = fixture_options(example, deck, deck_options(netlist))
    transient = "transient" in netlist["analysis"]
    chips = [part for part in netlist["parts"] if part["kind"] in CHIPS]
    relays = [part for part in netlist["parts"] if part["kind"] == "relay"]
    raws = [TRAN_RAW, EDGES_RAW] if chips else [TRAN_RAW if transient else RAW]
    vectors, *edges = run_ngspice(deck, raws, label_of(example))
    # A chip deck's waveform raw is linearized. Its edge raw keeps ngspice's own points.
    dense = edges[0] if chips else vectors
    if transient and has_inductor(netlist):
        missed_corners(label_of(example), corner_times(netlist), dense["time"])
    values = {}
    gate = {}
    passed = {}
    grounded = {}
    back = {}
    bridged = []
    for variable, column in vectors.items():
        if transient and variable == "time":
            continue
        if variable not in mapping:
            raise SystemExit(f"{example.name}: unexpected ngspice vector {variable}")
        ref = mapping[variable]
        if ref is None:
            continue
        if isinstance(ref, Negated):
            values[ref.ref] = [-value for value in column]
        elif isinstance(ref, Scaled):
            values[ref.ref] = [ref.factor * value for value in column]
        elif isinstance(ref, GateCurrent):
            gate[ref.ref] = column
        elif isinstance(ref, RegulatorPass):
            passed[ref.ref] = column
        elif isinstance(ref, RegulatorBack):
            back[ref.ref] = column
        elif isinstance(ref, RegulatorGround):
            grounded[ref.ref] = column
        elif isinstance(ref, BridgeBranch):
            bridged.append((ref, column))
        else:
            values[ref] = column
    for stem, column in passed.items():
        ground = grounded[stem]
        diode = back.get(stem, [0.0] * len(column))
        values[f"{stem}.iout"] = [d - p for p, d in zip(column, diode, strict=True)]
        values[f"{stem}.iin"] = [p + g - d for p, g, d in zip(column, ground, diode, strict=True)]
    if transient:
        count = len(vectors["time"])
        values[f"#net.{netlist['ground']}"] = [0.0] * count
        for branch, amps in bridged:
            heat = values.get(branch.ref, [0.0] * count)
            ends = values[branch.a], values[branch.b]
            values[branch.ref] = [p + (a - b) * i for p, a, b, i in zip(heat, *ends, amps, strict=True)]
        part_voltages(example.name, netlist, values, count)
        times, spans = vectors["time"], None
        if store_on_engine_grid(netlist, count, bool(chips)):
            spans = dense_spans(netlist, values, gate)
            times, values, gate = on_engine_grid(netlist, times, values, gate)
    reference = {
        "format": FORMAT,
        "netlist_sha256": hashlib.sha256(netlist_bytes).hexdigest(),
        "deck_sha256": hashlib.sha256(deck.encode()).hexdigest(),
        "ngspice": version,
        "options": options,
    }
    if transient:
        reference["tran"] = {
            "edge_ramp_ps": EDGE_RAMP_PS,
            "jumps": source_jumps(netlist),
            "switches": switches(netlist),
            "t_s": times,
            "values": values,
        }
        if flips := stage_flips(netlist):
            reference["tran"]["flips"] = flips
        if gate:
            reference["tran"]["gate"] = gate
        if spans:
            reference["tran"]["span"] = spans
        if chips or relays:
            reference["tran"]["grid_ps"] = reference_grid(netlist, bool(chips), spans is not None)
            logic = {
                f"#{part['name']}.logic.out": crossings(dense["time"], dense[f"v(x_{part['name'].lower()}_q)"])
                for part in chips
            }
            for part in relays:
                logic[f"#{part['name']}.logic.contact"] = contact_edges(
                    dense["time"],
                    dense[f"i(vx_{part['name'].lower()}_am)"],
                    float(part["pull_in_current"]["value"]),
                    float(part["drop_out_current"]["value"]),
                )
            reference["tran"]["logic"] = logic
    else:
        reference["op"] = op_point(netlist, values)
    return {"deck.cir": deck, "ngspice.json": reference_text(reference)}


def has_inductor(netlist):
    return any(part.get("kind") in COILS for part in netlist["parts"])


def reference_grid(netlist, chips, on_engine_grid):
    """The spacing of the reference's points around a logic edge. A chip deck's linearized grid,
    else the engine's grid, else ngspice's step cap."""
    transient = netlist["analysis"]["transient"]
    if chips:
        return transient["stop_ps"] // CHIP_GRID
    if on_engine_grid:
        return transient["grid_ps"]
    return transient["stop_ps"] // INDUCTOR_TMAX


def deck_options(netlist):
    if "transient" in netlist["analysis"] and has_inductor(netlist):
        return INDUCTOR_OPTIONS
    return OPTIONS


def fixture_options(example, deck, options):
    """The deck and its options, with `FREE_RUNNING_OPTIONS` in a `free-running` fixture."""
    if not (example / FREE_RUNNING_FILE).is_file():
        return deck, options
    line = f".options {options}\n"
    if deck.count(line) != 1:
        raise SystemExit(f"{example.name}: the deck has no single options line")
    return deck.replace(line, f".options {FREE_RUNNING_OPTIONS}\n"), FREE_RUNNING_OPTIONS


def corner_times(netlist):
    """Each ramp corner in (0, stop], read from the netlist and not from the deck. A source jump
    or a contact edge ramps over EDGE_RAMP_PS from its picosecond, a bridge's stage over
    STAGE_RAMP_PS."""
    stop = netlist["analysis"]["transient"]["stop_ps"]
    starts = source_jumps(netlist) + [edge["t_ps"] for edges in switches(netlist).values() for edge in edges]
    ramps = [(at, EDGE_RAMP_PS) for at in starts] + [(at, STAGE_RAMP_PS) for at in stage_flips(netlist)]
    return sorted({at for start, ramp in ramps for at in (start, start + ramp) if 0 < at <= stop})


def missed_corners(label, corners, times):
    """Exits unless ngspice has a point at every corner."""
    points = {round(t * 1e12) for t in times}
    missed = [at for at in corners if at not in points]
    if missed:
        raise SystemExit(f"{label}: ngspice has no point at corners {missed[:6]} ps of {len(corners)}")


def crossings(times, latch):
    """Each 0.5 crossing of a latch node, linear between ngspice's points, to the picosecond."""
    edges = []
    for (t0, v0), (t1, v1) in zip(zip(times, latch, strict=True), zip(times[1:], latch[1:], strict=True), strict=False):
        if (v0 - 0.5) * (v1 - 0.5) < 0:
            at = t0 + (0.5 - v0) * (t1 - t0) / (v1 - v0)
            edges.append({"level": "high" if v1 > 0.5 else "low", "t_ps": round(at * 1e12)})
    return edges


def contact_edges(times, current, pull_in, drop_out):
    """Each change of a relay's contact from its coil current at ngspice's own points.

    Two watches, one per sign, as the engine's. A watch closes when its signed current rises
    above `pull_in` and opens when that current falls to `drop_out` or below. The contact is
    closed while either watch is high. A linear interval that changes sign can hold both edges.
    Each crossing is linear between points, to the picosecond.
    """
    pos = current[0] > pull_in
    neg = current[0] < -pull_in
    closed = pos or neg
    edges = []
    for (t0, i0), (t1, i1) in zip(
        zip(times, current, strict=True), zip(times[1:], current[1:], strict=True), strict=False
    ):
        flips = []
        for sign, high in ((1.0, pos), (-1.0, neg)):
            s0, s1 = sign * i0, sign * i1
            if s0 == s1:
                continue
            if high and s1 <= drop_out < s0:
                level = drop_out
            elif not high and s1 > pull_in >= s0:
                level = pull_in
            else:
                continue
            at = t0 + (level - s0) * (t1 - t0) / (s1 - s0)
            flips.append((at, sign, not high))
        for at, sign, high in sorted(flips):
            if sign > 0:
                pos = high
            else:
                neg = high
            now = pos or neg
            if now != closed:
                closed = now
                edges.append({"level": "high" if closed else "low", "t_ps": round(at * 1e12)})
    return edges


def op_point(netlist, values):
    op = {ref: column[0] for ref, column in values.items()}
    op[f"#net.{netlist['ground']}"] = 0.0
    for part in netlist["parts"]:
        if part["kind"] in NO_QUANTITIES:
            continue
        name = part["name"]
        if part["kind"] in BJT_KINDS:
            c, b, e = (net_voltage(op, net) for net in pin_nets(part))
            op[f"#{name}.p"] = (c - e) * op[f"#{name}.ic"] + (b - e) * op[f"#{name}.ib"]
            continue
        if part["kind"] in MOS_KINDS:
            d, _g, s = (net_voltage(op, net) for net in pin_nets(part))
            op[f"#{name}.p"] = (d - s) * op[f"#{name}.id"]
            continue
        if part["kind"] == "linear_regulator":
            vin, vout, vgnd = (net_voltage(op, net) for net in pin_nets(part))
            iin, iout = op[f"#{name}.iin"], op[f"#{name}.iout"]
            op[f"#{name}.p"] = (vin - vgnd) * iin + (vout - vgnd) * iout
            continue
        first, second = (net_voltage(op, net) for net in voltage_nets(part))
        op[f"#{name}.v"] = first - second
    return op


def part_voltages(label, netlist, values, count):
    """Each two-pin part's `.v` on every transient row, from its pin-order node voltages."""
    for part in netlist["parts"]:
        if part["kind"] in (*NO_QUANTITIES, *TRANSISTORS, "linear_regulator", "h_bridge"):
            continue
        try:
            first, second = (values[f"#net.{net}"] for net in voltage_nets(part))
        except KeyError as missing:
            raise SystemExit(f"{label}: no node voltage {missing}") from None
        if len(first) != count or len(second) != count:
            raise SystemExit(f"{label}: {part['name']} voltage has the wrong length")
        values[f"#{part['name']}.v"] = [a - b for a, b in zip(first, second, strict=True)]


def source_jumps(netlist):
    """Every source jump before the stop, in part order, from `jumps`."""
    stop = netlist["analysis"]["transient"]["stop_ps"]
    times = []
    for part in netlist["parts"]:
        for key in ("voltage", "current"):
            wave = part.get(key)
            if not isinstance(wave, dict) or "kind" not in wave:
                continue
            for at, _old, _new in jumps(wave):
                if at >= stop:
                    break
                times.append(at)
    return times


# The stages of an `h_bridge`, each with the pins it goes between. `ENDS` in h_bridge.rs.
BRIDGE_STAGES = (
    ("source", "vs", "out1"),
    ("sink", "out1", "sense"),
    ("source", "vs", "out2"),
    ("sink", "out2", "sense"),
)


def bridge_inputs(netlist, part):
    """Each logic input's level from t = 0 and at each of its source's jumps, as `{pin: [(t, high)]}`.
    An input here is on a voltage source over ground and both supplies stand."""
    sources = {p["pins"]["p"]: p["voltage"] for p in netlist["parts"] if p["kind"] == "voltage_source"}
    threshold = part["input_threshold"]
    share = threshold["low"]["unit"] != "V"
    vcc = float(sources[part["pins"]["vcc"]]["value"]) if share else 1.0
    fall, rise = (float(threshold[key].get("typical", threshold[key])["value"]) * vcc for key in ("low", "high"))
    out = {}
    for pin in ("enable", "in1", "in2", "standby"):
        wave = sources.get(part["pins"][pin])
        if wave is None:
            raise Skip(f"a bridge's {pin} is translated only on a voltage source")
        high = (idle_level(wave) if "kind" in wave else float(wave["value"])) > rise
        levels = [(0, high)]
        for at, _old, new in jumps(wave) if "kind" in wave else ():
            if at >= netlist["analysis"]["transient"]["stop_ps"]:
                break
            high = new > fall if high else new > rise
            levels.append((at, high))
        out[pin] = levels
    return out


def bridge_table(control, enable, in1, in2, standby):
    """The level each output is driven to, or None for an output that is off."""
    if control == "half_bridges":
        return (in1, in2) if enable and standby else (None, None)
    if not standby or not (in1 or in2):
        return None, None
    if in1 == in2 or not enable:
        return False, False
    return in1, in2


def bridge_flips(netlist, part):
    """Each stage's `[(t, on)]`, from the inputs' levels, the control table and the sheet's delays.

    A stage that is asked for, or no longer asked for, turns after its delay unless it is asked
    back before then. A stage waits for its half bridge's other one to be off. At t = 0 every delay
    has passed."""
    inputs = bridge_inputs(netlist, part)
    times = sorted({at for levels in inputs.values() for at, _ in levels})

    def levels(at):
        return {pin: [high for t, high in seen if t <= at][-1] for pin, seen in inputs.items()}

    def asked(now):
        return [
            level is not None and level == (stage[0] == "source")
            for stage, level in zip(
                BRIDGE_STAGES, [side for side in bridge_table(part["control"], **now) for _ in range(2)], strict=True
            )
        ]

    last = levels(0)
    flips = [[(0, on)] for on in asked(last)]
    waiting = [None] * 4
    stop = netlist["analysis"]["transient"]["stop_ps"]
    for at, until in zip(times, [*times[1:], stop], strict=True):
        now = levels(at)
        by_enable = any(now[pin] != last[pin] for pin in ("enable", "standby"))
        delays = part["enable_delays" if by_enable else "input_delays"]
        last = now
        for k, want in enumerate(asked(now)):
            if want == flips[k][-1][1]:
                waiting[k] = None
            elif waiting[k] is None:
                waiting[k] = at + delays[f"{BRIDGE_STAGES[k][0]}_{'on' if want else 'off'}"]["value"]
        for k in range(4):
            due = waiting[k]
            if due is None or flips[k][-1][1] or not flips[k ^ 1][-1][1]:
                continue
            waiting[k] = max(due, waiting[k ^ 1])
        for k, due in enumerate(waiting):
            if due is not None and due < until:
                flips[k].append((due, not flips[k][-1][1]))
                waiting[k] = None
    return flips


def stage_flips(netlist):
    """When any stage of any bridge turns before the stop, ascending."""
    parts = [part for part in netlist["parts"] if part["kind"] == "h_bridge"]
    return sorted({at for part in parts for flips in bridge_flips(netlist, part) for at, _ in flips if at > 0})


def switches(netlist):
    """Every contact edge before the stop, per switch ref."""
    stop = netlist["analysis"]["transient"]["stop_ps"]
    return {
        f"#{part['name']}": [edge for edge in switch_edges(netlist["seed"], part) if edge["t_ps"] < stop]
        for part in netlist["parts"]
        if part["kind"] == "switch"
    }


PIN_ORDER = {
    "resistor": ("a", "b"),
    "potentiometer": ("a", "wiper", "b"),
    "load_cell": ("e_plus", "e_minus", "a_plus", "a_minus"),
    "voltage_source": ("p", "n"),
    "current_source": ("p", "n"),
    "diode": ("anode", "cathode"),
    "led": ("anode", "cathode"),
    "zener": ("anode", "cathode"),
    "linear_regulator": ("in", "out", "gnd"),
    "npn": ("collector", "base", "emitter"),
    "pnp": ("collector", "base", "emitter"),
    "nmos": ("drain", "gate", "source"),
    "pmos": ("drain", "gate", "source"),
    "capacitor": ("a", "b"),
    "inductor": ("a", "b"),
    "relay": ("coil_a", "coil_b", "com", "no", "nc"),
    "switch": ("a", "b"),
    "dc_motor": ("a", "b"),
    "h_bridge": ("vs", "vcc", "gnd", "enable", "in1", "in2", "standby", "out1", "out2", "sense"),
    "ne555": ("gnd", "trig", "out", "reset", "cont", "thres", "disch", "vcc"),
}

NO_QUANTITIES = (*CHIPS, "potentiometer", "load_cell")


def pin_nets(part):
    if "kind" not in part:
        raise Skip("part has no kind")
    kind = part["kind"]
    if kind in FIRMWARE:
        raise Skip(f"kind {kind} runs firmware, which a deck cannot")
    try:
        order = PIN_ORDER[kind]
    except KeyError:
        raise Skip(f"kind {kind} has no translation") from None
    if "pins" not in part:
        raise Skip(f"kind {kind} has no pins")
    pins = part["pins"]
    try:
        return [pins[pin] for pin in order]
    except KeyError as missing:
        name = missing.args[0] if missing.args else "pins"
        raise Skip(f"kind {kind} is missing pin {name}") from None
    except TypeError:
        raise Skip(f"kind {kind} has no pins") from None


def voltage_nets(part):
    """The two nets a part's `.v` is across. A relay's is its coil's."""
    nets = pin_nets(part)
    return nets[:2] if part["kind"] == "relay" else nets


def net_voltage(op, net):
    return op[f"#net.{net}"]


def translate(title, netlist):
    """The deck text, and a map from each ngspice vector name to its ref."""
    if title == "npn-blinker":
        raise Skip("ngspice aborts this deck at the deck's options with Timestep too small")
    try:
        return translate_shape(title, netlist)
    except (KeyError, TypeError, AttributeError) as error:
        # The engine's parser is the validator; anything it would reject is skipped here.
        raise Skip(f"netlist.json is not a netlist the engine accepts ({type(error).__name__})") from None


def translate_shape(title, netlist):
    ground = netlist["ground"]
    nets = netlist["nets"]
    parts = sorted(netlist["parts"], key=lambda p: p["name"])
    transient = netlist["analysis"].get("transient")
    # SPICE names are case-insensitive, and ngspice reads `gnd` as ground.
    for kind, names in (("net", nets), ("part", [p["name"] for p in parts])):
        lowered = [n.lower() for n in names]
        if len(set(lowered)) != len(lowered):
            raise Skip(f"two {kind} names are equal ignoring case")
    if any(n.lower() == "gnd" and n != ground for n in nets):
        raise Skip("a net other than ground is named gnd")
    names = nets + [p["name"] for p in parts]
    if transient and any(n.lower().startswith(("ctl_", "bp", "x_")) for n in names):
        raise Skip("a transient deck reserves names starting with ctl_, bp or x_")
    transistors = any(p.get("kind") in TRANSISTORS for p in parts)
    coils = transient and has_inductor(netlist)
    zeners = any(p.get("kind") == "zener" for p in parts)
    regulators = any(p.get("kind") == "linear_regulator" for p in parts)
    limits = any(p.get("current_limit") is not None for p in parts if p.get("kind") == "voltage_source")
    junctions = any(p.get("kind") in ("diode", "led", "zener", "h_bridge") or p.get("reverse_diode") for p in parts)
    cap_esrs = any(p.get("kind") == "capacitor" and p.get("series_resistance") is not None for p in parts)
    vs_inner = ("series_resistance", "current_limit", "limit_capacitance", "output_capacitor")
    vs_rs = any(p.get("kind") == "voltage_source" and any(p.get(k) is not None for k in vs_inner) for p in parts)
    if (transistors or has_inductor(netlist) or zeners or regulators) and any(
        n.lower().startswith("x_") for n in names
    ):
        raise Skip(
            "a deck with a transistor, an inductor, a zener or a linear regulator reserves names starting with x_"
        )
    if cap_esrs and any(n.lower().startswith("x_") for n in names):
        raise Skip("a capacitor with series_resistance reserves names starting with x_")
    if vs_rs and any(n.lower().startswith("x_") for n in names):
        raise Skip("a voltage_source with a part inside reserves names starting with x_")

    def node(net):
        return "0" if net == ground else net.lower()

    mapping = {f"v({net.lower()})": f"#net.{net}" for net in nets if net != ground}
    lines = [
        f"* {title}: generated by packages/engine/scripts/ngspice_refs.py from netlist.json. Do not edit.",
        f".options {deck_options(netlist)}",
    ]
    if any(p.get("kind") == "h_bridge" for p in parts):
        lines.append(f".func kn(v,g) {{v<=0 ? 0 : (v<{KNEE_V!r} ? g*v*v/{2 * KNEE_V!r} : g*(v-{KNEE_V / 2!r}))}}")
    if regulators or limits:
        lines.append(".func sp(x) {ln(1+exp(-abs(x))) + (x>0 ? x : 0)}")
    if regulators:
        lines += [
            ".func smin(a,b) {a - 1e-3*sp((a-b)/1e-3)}",
            ".func un(x) {x<=0 ? 0 : (x<1 ? x*x*x*(1-x/2) : x-0.5)}",
            ".func h(x) {x<=0 ? 0 : (x>=1 ? 1 : x*x*(3-2*x))}",
        ]
    saves = []
    corners = set()
    latches = []
    contacts = []
    for part in parts:
        pin_list = pin_nets(part)
        if any(net not in nets for net in pin_list):
            raise Skip(f"part {part['name']} pins a net that is not declared")
        name = part["name"].lower()
        kind = part["kind"]
        pins = " ".join(node(net) for net in pin_list)
        ref = f"#{part['name']}.i"
        if kind == "resistor":
            lines.append(f"r{name} {pins} {number(part['resistance'])}")
            saves.append(f"@r{name}[i]")
            mapping[f"i(@r{name}[i])"] = ref
        elif kind == "potentiometer":
            a, wiper, b = (node(net) for net in pin_list)
            position = part["position"]
            if position.get("kind") == "steps":
                if position["events"]:
                    raise Skip("a moving potentiometer has one position in a deck")
                position = position["initial"]
            position = float(position["value"])
            ohms = float(part["resistance"]["value"])
            if (span := part.get("span")) is not None:
                # `a` to `wiper` is all of the resistance, and `wiper` to `b` is open at 0.
                lines.append(f"r{name}_a {a} {wiper} {ohms!r}")
                if position > 0:
                    share = position * float(span["value"])
                    lines.append(f"r{name}_b {wiper} {b} {ohms * (1.0 / share - 1.0)!r}")
            else:
                lines.append(f"r{name}_a {a} {wiper} {position * ohms!r}")
                lines.append(f"r{name}_b {wiper} {b} {(1.0 - position) * ohms!r}")
        elif kind == "load_cell":
            e_plus, e_minus, a_plus, a_minus = (node(net) for net in pin_list)
            weight = part["weight"]
            if weight.get("kind") == "steps":
                if weight["events"]:
                    raise Skip("a moving load_cell has one weight in a deck")
                weight = weight["initial"]
            ohms = float(part["resistance"]["value"])
            strain = float(part["zero_balance"]["value"]) + float(part["rated_output"]["value"]) * (
                float(weight["value"]) / float(part["capacity"]["value"])
            )
            grown = ohms * (1.0 + strain)
            shrunk = ohms * (1.0 - strain)
            lines.append(f"r{name}_ep_ap {e_plus} {a_plus} {shrunk!r}")
            lines.append(f"r{name}_ap_em {a_plus} {e_minus} {grown!r}")
            lines.append(f"r{name}_ep_am {e_plus} {a_minus} {grown!r}")
            lines.append(f"r{name}_am_em {a_minus} {e_minus} {shrunk!r}")
        elif kind == "voltage_source":
            if (bulk := part.get("output_capacitor")) is not None:
                p_node, n_node = (node(net) for net in pin_list)
                lines.append(f"rx_{name}_c {p_node} x_{name}_c {number(bulk['series_resistance'])}")
                lines.append(f"cx_{name}_c x_{name}_c {n_node} {number(bulk['capacitance'])}")
                mapping[f"v(x_{name}_c)"] = None
            if (limit := part.get("current_limit")) is not None:
                # v is an ammeter in front of the source, whose voltage falls past the limit.
                if part.get("series_resistance") is not None or "kind" in part["voltage"]:
                    raise Skip("a voltage_source with current_limit has a fixed voltage and no series_resistance")
                p_node, n_node = (node(net) for net in pin_list)
                amps = number(limit)
                lines.append(f"v{name} {p_node} x_{name} dc 0")
                if (lag := part.get("limit_capacitance")) is None:
                    over = f"sp((-i(v{name})-{amps})/(1e-3*{amps}))"
                    lines.append(f"bx_{name} x_{name} {n_node} v = {number(part['voltage'])}-0.5*{over}")
                else:
                    # x_u holds the volts the limit takes away, over ground, where ngspice rounds
                    # them finely. The source's current fills the capacitor there beside the limit.
                    over = f"sp((i(vx_{name}_l)-{amps})/(1e-3*{amps}))"
                    lines.append(f"bx_{name} x_{name} {n_node} v = {number(part['voltage'])}-v(x_{name}_u)")
                    lines.append(f"fx_{name}_u x_{name}_u 0 v{name} 1")
                    # 1 uohm in series, under 2 uV here, or ngspice finds no step at a jump.
                    lines.append(f"rx_{name}_u x_{name}_u x_{name}_u_c 1e-6")
                    lines.append(f"cx_{name}_u x_{name}_u_c 0 {number(lag)}")
                    lines.append(f"vx_{name}_l x_{name}_u x_{name}_l dc 0")
                    lines.append(f"bx_{name}_l x_{name}_l 0 v = 0.5*{over}")
                    mapping |= {f"v(x_{name}_{node})": None for node in ("u", "u_c", "l")}
                    mapping |= {f"i(vx_{name}_l)": None, f"i(bx_{name}_l)": None}
                mapping |= {f"v(x_{name})": None, f"i(bx_{name})": None}
            elif part.get("series_resistance") is not None:
                p_node, n_node = (node(net) for net in pin_list)
                inner = f"x_{name}"
                lines.append(f"rx_{name}_s {p_node} {inner} {number(part['series_resistance'])}")
                lines.append(f"v{name} {inner} {n_node} {source_value(part['voltage'], transient, corners)}")
                mapping[f"v({inner})"] = None
            else:
                lines.append(f"v{name} {pins} {source_value(part['voltage'], transient, corners)}")
            mapping[f"i(v{name})"] = ref
        elif kind == "current_source":
            # The engine's current leaves at `p`, and ngspice's flows from its first node
            # through the source to its second. ngspice reports the value it drives.
            n, p = (node(net) for net in reversed(pin_list))
            lines.append(f"i{name} {n} {p} {source_value(part['current'], transient, corners)}")
            saves.append(f"@i{name}[current]")
            mapping[f"i(@i{name}[current])"] = Negated(ref)
        elif kind == "zener":
            # Rs from the anode to x_<name>, the forward diode from there to the cathode,
            # Rb from x_<name>_b to the cathode, and the breakdown diode from x_<name>_b
            # back to x_<name>. #.i is the series resistor's current. The internal nodes
            # are not shunted: the engine puts no node gmin on them.
            anode, cathode = (node(net) for net in pin_list)
            inner = f"x_{name}"
            knee = f"x_{name}_b"
            isb, nbv = zener_breakdown(part)
            lines.append(f"rx_{name}_s {anode} {inner} {number(part['series_resistance'])}")
            lines.append(f"dx_{name}_f {inner} {cathode} dmodf_{name}")
            lines.append(f"rx_{name}_b {knee} {cathode} {number(part['breakdown_resistance'])}")
            lines.append(f"dx_{name}_b {knee} {inner} dmodb_{name}")
            lines.append(
                f".model dmodf_{name} d (is={number(part['saturation_current'])} "
                f"n={number(part['emission_coefficient'])})"
            )
            lines.append(f".model dmodb_{name} d (is={isb!r} n={nbv!r})")
            saves.append(f"@rx_{name}_s[i]")
            mapping[f"i(@rx_{name}_s[i])"] = ref
            mapping[f"v({inner})"] = None
            mapping[f"v({knee})"] = None
        elif kind == "linear_regulator":
            # A branch whose voltage falls with its own current. vx reads that current.
            # The ground current has its own ammeter. Neither internal node is shunted.
            lines += regulator_lines(name, part, node)
            stem = f"#{part['name']}"
            mapping[f"i(vx_{name})"] = RegulatorPass(stem)
            mapping[f"i(vx_{name}_g)"] = RegulatorGround(stem)
            mapping[f"v(x_{name})"] = None
            mapping[f"v(x_{name}_g)"] = None
            # save all also returns the behavioral sources. They are not refs.
            mapping[f"i(bx_{name}_v)"] = None
            mapping[f"i(bx_{name}_g)"] = None
            mapping[f"i(fx_{name})"] = None
            saves += [f"i(vx_{name})", f"i(vx_{name}_g)"]
            if part.get("reverse_diode") is not None:
                mapping[f"i(vx_{name}_r)"] = RegulatorBack(stem)
                mapping[f"v(x_{name}_r)"] = None
                saves.append(f"i(vx_{name}_r)")
        elif kind in ("diode", "led"):
            lines.append(f"d{name} {pins} dmod_{name}")
            params = (
                f"is={number(part['saturation_current'])} "
                f"n={number(part['emission_coefficient'])} "
                f"rs={number(part['series_resistance'])}"
            )
            lines.append(f".model dmod_{name} d ({params})")
            saves.append(f"@d{name}[id]")
            mapping[f"i(@d{name}[id])"] = ref
        elif kind in BJT_KINDS:
            # A 0 V source in series with the collector and the base reads each whole pin current.
            c, b, e = (node(net) for net in pin_list)
            for pin, at in (("c", c), ("b", b)):
                lines.append(f"vx_{name}_{pin} {at} x_{name}_{pin} dc 0")
                saves.append(f"i(vx_{name}_{pin})")
                mapping[f"i(vx_{name}_{pin})"] = f"#{part['name']}.i{pin}"
                mapping[f"v(x_{name}_{pin})"] = None
            lines.append(f"q{name} x_{name}_c x_{name}_b {e} qmod_{name}")
            card = [f"{key}={number(part[field])}" for key, field in BJT_CARD]
            for key, field in BJT_OPTIONAL_CARD:
                if part.get(field) is not None:
                    card.append(f"{key}={number(part[field])}")
            params = " ".join(card)
            lines.append(f".model qmod_{name} {kind} ({params} mje=0 mjc=0)")
        elif kind in MOS_KINDS:
            # Ammeters read the whole drain and gate pin currents, capacitors included.
            # The three capacitances are plain elements on the device side of the ammeters.
            # `l=w` so `kp` alone sets the current. `is=0` leaves no body diode.
            # A pmos card negates `vto`. ngspice multiplies that card value by its type of -1,
            # which is the positive threshold the netlist stores.
            d, g, s = (node(net) for net in pin_list)
            for pin, at in (("d", d), ("g", g)):
                lines.append(f"vx_{name}_{pin} {at} x_{name}_{pin} dc 0")
                saves.append(f"i(vx_{name}_{pin})")
                mapping[f"v(x_{name}_{pin})"] = None
            mapping[f"i(vx_{name}_d)"] = f"#{part['name']}.id"
            mapping[f"i(vx_{name}_g)"] = GateCurrent(f"#{part['name']}")
            lines.append(f"m{name} x_{name}_d x_{name}_g {s} {s} mmod_{name} l=100u w=100u")
            params = " ".join(f"{key}={mos_number(kind, key, part[field])}" for key, field in MOS_CARD)
            lines.append(f".model mmod_{name} {kind} (level=1 {params} is=0)")
            cap_nodes = {
                "gs": (f"x_{name}_g", s),
                "gd": (f"x_{name}_g", f"x_{name}_d"),
                "ds": (f"x_{name}_d", s),
            }
            for suffix, field in MOS_CAPS:
                a, b = cap_nodes[suffix]
                lines.append(f"c{name}_{suffix} {a} {b} {number(part[field])}")
        elif kind == "capacitor":
            esr = capacitor_esr(part)
            if esr is None:
                lines.append(f"c{name} {pins} {number(part['capacitance'])}")
                if part["initial"] is not None:
                    lines.append(initial_condition(part, ground, node, transient))
            else:
                a, b = (node(net) for net in pin_list)
                lines.append(f"rx_{name}_s {a} x_{name} {esr!r}")
                lines.append(f"c{name} x_{name} {b} {number(part['capacitance'])}")
                mapping[f"v(x_{name})"] = None
                if part["initial"] is not None:
                    if not transient:
                        raise Skip("a held capacitor is translated only for a transient analysis")
                    if part["pins"]["b"] != ground:
                        raise Skip("a held capacitor with series_resistance needs pin b on ground")
                    lines.append(f".ic v(x_{name})={float(part['initial']['value'])!r}")
            saves.append(f"@c{name}[i]")
            mapping[f"i(@c{name}[i])"] = ref
        elif kind == "inductor":
            # The series resistance, then the inductance, the engine's topology line for line.
            a, b = (node(net) for net in pin_list)
            lines.append(f"rx_{name}_s {a} x_{name} {number(part['series_resistance'])}")
            lines.append(f"l{name} x_{name} {b} {number(part['inductance'])}")
            saves.append(f"i(l{name})")
            mapping[f"i(l{name})"] = ref
            mapping[f"v(x_{name})"] = None
        elif kind == "dc_motor":
            if not transient:
                raise Skip("a motor is translated only for a transient analysis")
            a, b = (node(net) for net in pin_list)
            lines += motor_lines(name, part, a, b)
            saves += [f"i(vx_{name}_i)", f"v(x_{name}_w)"]
            mapping[f"i(vx_{name}_i)"] = ref
            mapping[f"v(x_{name})"] = None
            k, gear = (float(part[key]["value"]) if key in part else 1.0 for key in ("motor_constant", "gear_ratio"))
            mapping[f"v(x_{name}_w)"] = Scaled(f"#{part['name']}.rpm", 60.0 / (2.0 * math.pi) / k / gear)
            mapping[f"i(bx_{name}_f)"] = None
        elif kind == "relay":
            if not transient:
                raise Skip("a relay is translated only for a transient analysis")
            lines += relay_lines(name, part, node)
            saves.append(f"i(vx_{name}_am)")
            mapping[f"i(vx_{name}_am)"] = ref
            for internal in (f"x_{name}", f"x_{name}_c", f"x_{name}_m"):
                mapping[f"v({internal})"] = None
            contacts.append(f"i(vx_{name}_am)")
        elif kind == "switch":
            if not transient:
                raise Skip("a switch is translated only for a transient analysis")
            lines.append(f"s{name} {pins} ctl_{name} 0 swmod_{name}")
            lines.append(
                f".model swmod_{name} sw (vt=0.5 vh=0 "
                f"ron={number(part['on_resistance'])} roff={number(part['off_resistance'])})"
            )
            edges = switches({"analysis": netlist["analysis"], "seed": netlist["seed"], "parts": [part]})
            level = 1 if part["initial"] == "closed" else 0
            pwl = [(0, level)]
            for edge in edges[f"#{part['name']}"]:
                at = edge["t_ps"]
                pwl.append((at, level))
                level = 1 if edge["state"] == "closed" else 0
                pwl.append((at + EDGE_RAMP_PS, level))
                corners.update((at, at + EDGE_RAMP_PS))
            text = " ".join(f"{at}p {value}" for at, value in pwl)
            lines.append(f"vctl_{name} ctl_{name} 0 pwl({text})")
            saves.append(f"@s{name}[i]")
            mapping[f"i(@s{name}[i])"] = ref
        elif kind == "h_bridge":
            if not transient:
                raise Skip("a bridge is translated only for a transient analysis")
            flips = bridge_flips(netlist, part)
            stages, branches = bridge_lines(name, part, node, flips)
            lines += stages
            corners.update(at + ramp for stage in flips for at, _ in stage[1:] for ramp in (0, STAGE_RAMP_PS))
            for device, ends in branches:
                saves.append(f"@{device}[i]")
                mapping[f"i(@{device}[i])"] = BridgeBranch(
                    f"#{part['name']}.p", *(f"#net.{part['pins'][k]}" for k in ends)
                )
        elif kind == "ne555":
            if not transient:
                raise Skip("a chip is translated only for a transient analysis")
            lines += ne555_lines(name, part, node)
            latches.append(f"v(x_{name}_q)")
        else:
            raise Skip(f"kind {kind} has no translation")
    esr_nodes = [
        f"x_{p['name'].lower()}"
        for p in parts
        if p.get("kind") == "capacitor" and p.get("series_resistance") is not None
    ]
    if latches:
        lines.append("* The engine's gmin on every node. A chip's ladder holds CONT flat, with no span to hide it.")
        shunted = (
            [node(net) for net in nets if net != ground]
            + [f"x_{p['name'].lower()}_lo" for p in parts if p["kind"] in CHIPS]
            + esr_nodes
        )
        lines += [f"rx_gmin_{n} {n} 0 {1 / ENGINE_GMIN!r}" for n in shunted]
    elif transistors or junctions or regulators:
        if regulators and not (transistors or junctions):
            lines.append("* The engine's gmin on every external node. The regulator's internal nodes are not shunted.")
        else:
            lines.append("* The engine's gmin on every node, beside the gmin ngspice puts across each junction.")
        shunted = [node(net) for net in nets if net != ground] + esr_nodes
        lines += [f"rx_gmin_{n} {n} 0 {1 / ENGINE_GMIN!r}" for n in shunted]
    if not transient:
        reject_duplicate_devices(lines)
        lines += [
            ".control",
            " ".join(["save all", *saves]),
            "op",
            "set filetype=ascii",
            f"write {RAW} all",
            ".endc",
            ".end",
        ]
        return "\n".join(lines) + "\n", mapping
    if corners and coils:
        lines.append(
            "* One source per corner. Its first point is the corner, "
            "a breakpoint from t = 0, and its second point is the stop."
        )
        held = [at for at in sorted(corners) if at < transient["stop_ps"]]
        lines += [f"vbp{k} bp{k} 0 pwl({at}p 0 {transient['stop_ps']}p 0)" for k, at in enumerate(held)]
    elif corners:
        lines.append(
            "* One source per ramp corner makes it a breakpoint. ngspice skips a PWL corner it lands on an ulp early."
        )
        for k, at in enumerate(sorted(corners)):
            lines.append(f"vbp{k} bp{k} 0 pwl({at}p 0 {at + 1}p 0)")
    reject_duplicate_devices(lines)
    stop = transient["stop_ps"]
    voltages = [f"v({net.lower()})" for net in nets if net != ground]
    sources = [f"i(v{p['name'].lower()})" for p in parts if p["kind"] == "voltage_source"]
    lines += [".control", " ".join(["save", *voltages, *sources, *saves, *latches])]
    if latches:
        # The latch edges keep ngspice's own points. The waveform is linearized, which keeps it
        # small: the cap that resolves the edges makes some 400000 points.
        lines += [
            f"tran {stop // CHIP_GRID}p {stop}p 0 {stop // CHIP_TMAX}p",
            "set filetype=ascii",
            " ".join(["write", EDGES_RAW, *latches, *contacts]),
            " ".join(["linearize", *voltages, *sources, *saves]),
        ]
    else:
        # ngspice picks its own points under this cap, which does not depend on the engine's max_step.
        cap = stop // INDUCTOR_TMAX if coils else stop // 1000
        lines += [f"tran {stop // 1000}p {stop}p 0 {cap}p", "set filetype=ascii"]
    lines += [f"write {TRAN_RAW}", ".endc", ".end"]
    return "\n".join(lines) + "\n", mapping


def reject_duplicate_devices(lines):
    names = [line.split(None, 1)[0].lower() for line in lines if line and line[0] not in ".*"]
    if len(set(names)) != len(names):
        raise Skip("two device names are equal ignoring case")


def ne555_lines(name, part, node):
    """The engine's NE555 as B-sources. Each comparator reads high strictly above its threshold,
    as the engine's watches do. The latch state is a node held on 1 ohm / 1 pF."""
    gnd, trig, out, reset, cont, thres, disch, vcc = (node(net) for net in pin_nets(part))
    q = f"x_{name}_q"
    lower = f"x_{name}_lo"
    ladder = number(part["ladder_resistance"])
    discharge, output = part["discharge"], part["output"]
    high = f"V({q}) > 0.5"
    latch = (
        f"(V({reset},{gnd}) > {number(part['reset_threshold'])}) ? "
        f"((V({trig},{lower}) > 0) ? ((V({thres},{cont}) > 0) ? 0 : ({high} ? 1 : 0)) : 1) : 0"
    )
    return [
        f"rx_{name}_l1 {vcc} {cont} {ladder}",
        f"rx_{name}_l2 {cont} {lower} {ladder}",
        f"rx_{name}_l3 {lower} {gnd} {ladder}",
        f"rx_{name}_sup {vcc} {gnd} {number(part['supply_resistance'])}",
        f"* {name} latch: RESET overrides TRIG, TRIG overrides THRES (SLFS022K Table 6-1).",
        f"bx_{name}_s x_{name}_s 0 v = {latch}",
        f"rx_{name}_q x_{name}_s {q} 1",
        f"cx_{name}_q {q} 0 1e-12",
        (
            f"bx_{name}_oh {vcc} {out} i = ({high}) ? "
            f"(V({vcc},{out}) - {number(output['high_drop'])}) / {number(output['high_resistance'])} : 0"
        ),
        (
            f"bx_{name}_ol {out} {gnd} i = ({high}) ? 0 : "
            f"(V({out},{gnd}) - {number(output['low_drop'])}) / {number(output['low_resistance'])}"
        ),
        (
            f"bx_{name}_d {disch} {gnd} i = V({disch},{gnd}) / (({high}) ? "
            f"{number(discharge['off_resistance'])} : {number(discharge['on_resistance'])})"
        ),
    ]


# How far past its drop a one-way law takes to reach its slope. `KNEE_V` in junction.rs.
KNEE_V = 0.05


def bridge_lines(name, part, node, flips):
    """Each stage as a B source whose gate is a PWL source with that stage's flips, each output's two
    diodes, the input resistances and the current each half bridge draws from both supplies. With the
    name of each current's source and the pins it runs between, which make the heat."""
    pins = {pin: node(part["pins"][pin]) for pin in PIN_ORDER["h_bridge"]}
    lines, branches = [], []

    def law(drop, ohm, across):
        volts = float(drop["value"])
        return f"kn({across}-{volts - min(KNEE_V, volts) / 2!r},{1 / float(ohm['value'])!r})"

    def branch(label, a, b, amps):
        lines.append(f"bx_{name}_{label} {pins[a]} {pins[b]} i = {amps}")
        branches.append((f"bx_{name}_{label}", (a, b)))

    gates = [f"v(x_{name}_g{k})" for k in range(4)]
    clamps = part.get("clamps")
    for k, (kind, a, b) in enumerate(BRIDGE_STAGES):
        points = [(0, int(flips[k][0][1]))]
        for at, on in flips[k][1:]:
            points += [(at, int(not on)), (at + STAGE_RAMP_PS, int(on))]
        lines.append(f"vx_{name}_g{k} x_{name}_g{k} 0 pwl({' '.join(f'{at}p {level}' for at, level in points)})")
        stage, ohm = part[kind], part[kind]["resistance"]
        across, back = f"v({pins[a]},{pins[b]})", f"v({pins[b]},{pins[a]})"
        amps = law(stage["drop"], ohm, across) if stage.get("drop") else f"{across}/{number(ohm)}"
        branch(f"s{k}", a, b, f"{gates[k]}*({amps})")
        if clamps:
            branch(f"d{k}", b, a, law(clamps["drop"], clamps["resistance"], back))
    for supply in ("vs", "vcc"):
        off, low, high = (float(part[supply][f"{state}_current"]["value"]) for state in ("off", "low", "high"))
        halves = [f"{off!r}+{gates[k]}*{high - off!r}+{gates[k + 1]}*{low - off!r}" for k in (0, 2)]
        branch(supply, supply, "gnd", "+".join(halves))
    inputs = ["enable", "in1", "in2"] + (["standby"] if pins["standby"] != pins["enable"] else [])
    rail = "vcc" if part.get("open_input") == "high" else "gnd"
    for pin in inputs:
        branch(pin, pin, rail, f"v({pins[pin]},{pins[rail]})/{number(part['input_resistance'])}")
    return lines, branches


def relay_lines(name, part, node):
    """The coil as an inductor's lines, with a 0 V ammeter on its `coil_b` end. Each contact is
    an `sw` switch on the coil current's magnitude, on above `pull_in_current` and off below
    `drop_out_current`. The NC switch swaps its two resistances."""
    a, b, com, no, nc = (node(net) for net in pin_nets(part))
    pull_in = float(part["pull_in_current"]["value"])
    drop_out = float(part["drop_out_current"]["value"])
    on, off = number(part["on_resistance"]), number(part["off_resistance"])
    hysteresis = f"vt={(pull_in + drop_out) / 2!r} vh={(pull_in - drop_out) / 2!r}"
    return [
        f"rx_{name}_s {a} x_{name} {number(part['coil_resistance'])}",
        f"l{name} x_{name} x_{name}_c {number(part['inductance'])}",
        f"vx_{name}_am x_{name}_c {b} dc 0",
        f"bx_{name}_m x_{name}_m 0 v = abs(i(vx_{name}_am))",
        f"sx_{name}_no {com} {no} x_{name}_m 0 swno_{name}",
        f".model swno_{name} sw ({hysteresis} ron={on} roff={off})",
        f"sx_{name}_nc {com} {nc} x_{name}_m 0 swnc_{name}",
        f".model swnc_{name} sw ({hysteresis} ron={off} roff={on})",
    ]


# The shaft speed, rad/s, over which a motor's friction turns. `KNEE_SPEED` in dc_motor.rs.
MOTOR_KNEE_SPEED = 0.01


def motor_lines(name, part, a, b):
    """The winding's resistance and inductance, with the loss resistance across the inductance
    when the part has one, a 0 V source that reads the winding current, and the back-EMF as an E
    source of the shaft node's voltage, then the shaft as the engine solves it,
    from its node to ground: the winding current in through an F source, the inertia as
    `J / K²` farad held at 0 V, the viscous friction as `B / K²` siemens, and the friction and
    load as `(Tf + Tl) / K * tanh(u / (K * knee))` ampere. Each engine node
    inside the motor takes the engine's gmin to ground."""

    def value(key):
        return float(part[key]["value"]) if part.get(key) is not None else 0.0

    k = value("motor_constant")
    farad = value("inertia") / (k * k)
    gear = value("gear_ratio") if "gear_ratio" in part else 1.0
    amps = (value("friction_torque") + value("load_torque") / gear) / k
    knee = k * MOTOR_KNEE_SPEED
    shaft = f"x_{name}_w"
    lines = [
        f"rx_{name}_s {a} x_{name} {value('resistance')!r}",
        f"l{name} x_{name} x_{name}_m {value('inductance')!r}",
        f"vx_{name}_i x_{name}_m x_{name}_e 0",
    ]
    if part.get("loss_resistance") is not None:
        lines.append(f"rx_{name}_p x_{name} x_{name}_m {value('loss_resistance')!r}")
    lines += [
        f"ex_{name} x_{name}_e {b} {shaft} 0 1",
        f"fx_{name} 0 {shaft} vx_{name}_i 1",
        f"c{name}_j {shaft} 0 {farad!r}",
        f".ic v({shaft})=0.0",
        f"bx_{name}_f {shaft} 0 i = {amps!r} * tanh(v({shaft}) / {knee!r})",
    ]
    viscous = value("viscous_friction") / (k * k)
    if viscous > 0.0:
        lines.append(f"rx_{name}_v {shaft} 0 {1.0 / viscous!r}")
    lines += [f"rx_gmin_{n} {n} 0 {1 / ENGINE_GMIN!r}" for n in (f"x_{name}", f"x_{name}_e", shaft)]
    return lines


def capacitor_esr(part):
    """The capacitor's series resistance in ohms, or None when absent."""
    esr = part.get("series_resistance")
    if esr is None:
        return None
    if "value" in esr:
        return float(esr["value"])
    tan_delta = float(esr["tan_delta"]["value"])
    frequency = float(esr["frequency"]["value"])
    farad = float(part["capacitance"]["value"])
    return tan_delta / (2.0 * math.pi * frequency * farad)


def initial_condition(part, ground, node, transient):
    """`.ic` holds the node at the operating point before `tran`, as the engine holds `initial`."""
    if not transient:
        raise Skip("a held capacitor is translated only for a transient analysis")
    a, b = (part["pins"][pin] for pin in PIN_ORDER["capacitor"])
    volts = float(part["initial"]["value"])
    if b == ground and a != ground:
        return f".ic v({node(a)})={volts!r}"
    if a == ground and b != ground:
        return f".ic v({node(b)})={-volts!r}"
    raise Skip("a held capacitor needs exactly one pin on ground")


def regulator_lines(name, part, node):
    """The branch form. `i(vx)` is the pass current, from `in` to `out`."""
    inn, out, gnd = (node(net) for net in pin_nets(part))
    vnom = float(part["output_voltage"]["value"])
    k = float(part["line_regulation"]["value"])
    ro = float(part["output_resistance"]["value"])
    vdo = float(part["dropout_voltage"]["value"])
    rdo = float(part["dropout_resistance"]["value"])
    ilim = float(part["current_limit"]["value"])
    iq = float(part["quiescent_current"]["value"])
    ratio = float(part["ground_current_ratio"]["value"])
    knee = 1e-3 * ilim
    rlim = 100.0 * vnom / ilim
    current = f"i(vx_{name})"
    vi = f"v({inn},{gnd})"
    regulating = f"({vnom!r}+{k!r}*({vi}-{vnom!r})-{ro!r}*{current})"
    raw = f"({vi}-{vdo!r}-{rdo!r}*{current})"
    floor = f"(-1e-3*un(-({vi})/1e-3)-0.25*{current})"
    dropout = f"({floor}+1e-3*sp(({raw}-{floor})/1e-3))"
    law = (
        f"smin({regulating}, {dropout})"
        f" - {rlim!r}*{knee!r}*sp(({current}-{ilim!r})/{knee!r})"
        f" + {1e9!r}*{1e-12!r}*sp(-{current}/{1e-12!r})"
    )
    lines = [
        f"bx_{name}_v x_{name} {gnd} v = {law}",
        f"vx_{name} x_{name} {out} dc 0",
        f"fx_{name} {inn} {gnd} vx_{name} 1",
        (
            f"bx_{name}_g x_{name}_g {gnd} i = ({iq!r}+{ratio!r}*{current})*h({vi}/{vdo!r})"
            f"+{iq!r}*({vi})/{vdo!r}*h(-({vi})/{vdo!r})"
        ),
        f"vx_{name}_g {inn} x_{name}_g dc 0",
    ]
    if (diode := part.get("reverse_diode")) is not None:
        params = " ".join(
            f"{key}={number(diode[field])}"
            for key, field in (("is", "saturation_current"), ("n", "emission_coefficient"), ("rs", "series_resistance"))
        )
        lines += [
            f"vx_{name}_r {out} x_{name}_r dc 0",
            f"dx_{name}_r x_{name}_r {inn} dmodr_{name}",
            f".model dmodr_{name} d ({params})",
        ]
    return lines


def zener_breakdown(part):
    """Isb and NBV from the same formulas the engine derives at parse time."""
    rs = float(part["series_resistance"]["value"])
    rb = float(part["breakdown_resistance"]["value"])
    vz = float(part["zener_voltage"]["value"])
    izt = float(part["zener_current"]["value"])
    zzt = float(part["zener_impedance"]["value"])
    nbvt = (zzt - rs - rb) * izt
    bvj = vz - izt * (rs + rb)
    isb = izt / math.expm1(bvj / nbvt)
    return isb, nbvt / VT


def number(value):
    return repr(float(value["value"]))


def mos_number(kind, key, value):
    """A MOSFET card parameter. A pmos stores a positive threshold and the card negates `vto`."""
    text = number(value)
    if kind == "pmos" and key == "vto":
        text = text[1:] if text.startswith("-") else f"-{text}"
    return text


def source_value(value, transient, corners):
    """A source's value on its deck line. A waveform holds its idle level at the operating
    point, and in a transient each jump ramps over EDGE_RAMP_PS. Its knots in (0, stop] are
    corners. A serial line idles at `mark`."""
    if "kind" not in value:
        return f"dc {number(value)}"
    if value["kind"] == "serial" and not value["events"]:
        return f"dc {number(value['mark'])}"
    if value["kind"] == "steps" and not value["events"]:
        return f"dc {number(value['initial'])}"
    held = value["mark"] if value["kind"] == "serial" else value["initial"]
    initial = f"dc {number(held)}"
    if not transient:
        return initial
    points = knots(value, transient["stop_ps"])
    corners.update(at for at, _ in points if 0 < at <= transient["stop_ps"])
    return initial + " pwl(" + " ".join(f"{at}p {level!r}" for at, level in points) + ")"


def knots(wave, stop):
    """The idle level at 0, then each jump from its old level at the jump to its new level
    EDGE_RAMP_PS later, through the first knot at or past `stop`."""
    points = [(0, idle_level(wave))]
    before = 1 if 0 < stop else 0
    for at, old, new in jumps(wave):
        for point in ((at, old), (at + EDGE_RAMP_PS, new)):
            if point[0] < stop:
                before += 1
                if before > KNOT_CAP:
                    raise Skip(f"a waveform has more than {KNOT_CAP} knots before the stop")
            points.append(point)
            if point[0] >= stop:
                return points
    return points


def idle_level(wave):
    """The level at t = 0. A serial line idles at `mark`."""
    if wave["kind"] == "serial":
        return float(wave["mark"]["value"])
    return float(wave["initial"]["value"])


def serial_bits(data):
    """Start at space, eight data bits least significant first, stop at mark."""
    for byte in data:
        yield False
        for shift in range(8):
            yield (byte >> shift) & 1 == 1
        yield True


def serial_jumps(wave):
    """Each 8N1 jump. A boundary is `t_ps + floor(i * 10**12 / baud)` from that event."""
    mark = float(wave["mark"]["value"])
    space = float(wave["space"]["value"])
    level = mark
    span = 1_000_000_000_000
    for event in wave["events"]:
        if event["frame"] != "8N1":
            raise Skip(f"frame {event['frame']} is not 8N1")
        baud = event["baud"]
        if type(baud) is not int or baud < 1:
            raise Skip("baud is not an integer of at least 1")
        start = event["t_ps"]
        data = event["bytes"]
        for index, bit in enumerate(serial_bits(data)):
            new = mark if bit else space
            if new != level:
                yield start + (index * span) // baud, level, new
                level = new
        end = start + (10 * len(data) * span) // baud
        if level != mark:
            yield end, level, mark
            level = mark


def jumps(wave):
    """Each jump as (time, old level, new level), ascending."""
    if wave["kind"] == "serial":
        yield from serial_jumps(wave)
        return
    low = float(wave["initial"]["value"])
    if wave["kind"] == "step":
        yield wave["at_ps"], low, float(wave["final"]["value"])
        return
    if wave["kind"] == "steps":
        for event in wave["events"]:
            new = float(event["level"]["value"])
            yield event["t_ps"], low, new
            low = new
        return
    high = float(wave["pulsed"]["value"])
    period = wave["period_ps"]
    width = wave["width_ps"]
    # A period that does not pass the width never moves the next rise forward.
    if period <= width or period <= 0:
        raise Skip("a pulse period does not exceed its width")
    rise = wave["delay_ps"]
    while True:
        yield rise, low, high
        yield rise + width, high, low
        rise += period


def store_on_engine_grid(netlist, point_count, chips):
    """A chip already linearizes in the deck. A short run keeps ngspice's points."""
    tran = netlist["analysis"]["transient"]
    rows = tran["stop_ps"] // tran["grid_ps"] + 1
    return not chips and point_count > min(POINT_CAP, POINTS_PER_ROW * rows)


def on_engine_grid(netlist, times, values, gate):
    """`t_s`, `values` and `gate` at the engine's rows.

    Each row reads ngspice's points in picoseconds the way the Rust comparison
    does, so a row scores the same error as against ngspice's own points. A held
    capacitor's columns skip ngspice's t = 0 point, as the comparison does.
    """
    tran = netlist["analysis"]["transient"]
    stop = tran["stop_ps"]
    step = tran["grid_ps"]
    if step <= 0 or stop % step != 0:
        raise SystemExit(f"grid_ps {step} does not divide stop_ps {stop}")
    at_ps = [t * 1e12 for t in times]
    rows = [float(k * step) for k in range(stop // step + 1)]
    held = held_columns(netlist)

    def resample(key, series):
        if len(series) != len(times):
            raise SystemExit(f"{key} has {len(series)} points, time has {len(times)}")
        skip = int(key in held)
        t, column = at_ps[skip:], series[skip:]
        return [series[0]] * skip + [interpolate_series(row, t, column) for row in rows[skip:]]

    return (
        [row / 1e12 for row in rows],
        {key: resample(key, series) for key, series in values.items()},
        {key: resample(key, series) for key, series in gate.items()},
    )


def dense_spans(netlist, values, gate):
    """Each scored column's maximum minus its minimum over ngspice's own points.

    That is every value, each part's `p` as the Rust comparison derives it, and
    each nmos or pmos gate current under `<ref>.ig`.
    """
    series = dict(values)
    for part in netlist["parts"]:
        if part["kind"] not in NO_QUANTITIES:
            series[f"#{part['name']}.p"] = transient_power(part, values, gate)
    series.update({f"{ref}.ig": current for ref, current in gate.items()})
    held = held_columns(netlist)
    spans = {}
    for key, column in series.items():
        column = column[int(key in held) :]
        spans[key] = max(column) - min(column)
    return spans


def transient_power(part, values, gate):
    """The part's power at each point, by the Rust comparison's formula."""
    ref = f"#{part['name']}"
    if part["kind"] == "h_bridge":
        return values[f"{ref}.p"]
    if part["kind"] in BJT_KINDS:
        c, b, e = (values[f"#net.{net}"] for net in pin_nets(part))
        ic, ib = values[f"{ref}.ic"], values[f"{ref}.ib"]
        return [(c[k] - e[k]) * ic[k] + (b[k] - e[k]) * ib[k] for k in range(len(ic))]
    if part["kind"] in MOS_KINDS:
        d, g, s = (values[f"#net.{net}"] for net in pin_nets(part))
        i_d, ig = values[f"{ref}.id"], gate[ref]
        return [(d[k] - s[k]) * i_d[k] + (g[k] - s[k]) * ig[k] for k in range(len(i_d))]
    if part["kind"] == "linear_regulator":
        vin, vout, vgnd = (values[f"#net.{net}"] for net in pin_nets(part))
        iin, iout = values[f"{ref}.iin"], values[f"{ref}.iout"]
        return [(vin[k] - vgnd[k]) * iin[k] + (vout[k] - vgnd[k]) * iout[k] for k in range(len(iin))]
    return [v * i for v, i in zip(values[f"{ref}.v"], values[f"{ref}.i"], strict=True)]


def held_columns(netlist):
    """The `i` and `p` of each capacitor with an `initial` voltage."""
    return {
        f"#{part['name']}.{quantity}"
        for part in netlist["parts"]
        if part["kind"] == "capacitor" and part["initial"] is not None
        for quantity in ("i", "p")
    }


def interpolate_series(at, times, values):
    """The value at `at`, held flat past either end, by the Rust comparison's formula."""
    lo, hi = 0, len(times)
    while lo < hi:
        mid = (lo + hi) // 2
        if times[mid] <= at:
            lo = mid + 1
        else:
            hi = mid
    if lo == 0:
        return values[0]
    if lo == len(times):
        return values[-1]
    t0, t1 = times[lo - 1], times[lo]
    v0, v1 = values[lo - 1], values[lo]
    return v0 + (v1 - v0) * (at - t0) / (t1 - t0)


def op_fallback_lines(log):
    """Lines that say the operating point left the plain Newton iteration."""
    found = []
    for raw in log.splitlines():
        line = raw.strip()
        if line and any(phrase in line for phrase in OP_FALLBACKS):
            found.append(line)
    return found


def run_ngspice(deck, raw_names, label):
    """Each raw file's vectors, in the order named."""
    with tempfile.TemporaryDirectory() as tmp:
        Path(tmp, "deck.cir").write_text(deck)
        done = subprocess.run(
            ["ngspice", "-b", "deck.cir"],
            cwd=tmp,
            capture_output=True,
            text=True,
        )
        log = f"{done.stdout}{done.stderr}"
        fallback = op_fallback_lines(log)
        if fallback:
            raise SystemExit(f"{label}: ngspice operating point did not converge: {'; '.join(fallback)}")
        raws = [Path(tmp, name) for name in raw_names]
        if done.returncode != 0 or not all(raw.is_file() for raw in raws):
            raise SystemExit(f"ngspice failed ({done.returncode}):\n{log}")
        return [parse_raw(raw.read_text()) for raw in raws]


def parse_raw(text):
    """Vector name to its values, one per point, from an ASCII raw file."""
    lines = text.splitlines()
    start = lines.index("Variables:") + 1
    end = lines.index("Values:")
    names = [line.split("\t")[2] for line in lines[start:end]]
    tokens = " ".join(lines[end + 1 :]).split()
    width = len(names) + 1
    points = len(tokens) // width
    indices = tokens[::width]
    if not points or len(tokens) != points * width or indices != [str(k) for k in range(points)]:
        raise SystemExit(f"unexpected raw values: {tokens[: 2 * width]}")
    return {name: [float(token) for token in tokens[1 + j :: width]] for j, name in enumerate(names)}


def write_atomic(path, text):
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.")
    with os.fdopen(fd, "w") as out:
        out.write(text)
    os.replace(tmp, path)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
