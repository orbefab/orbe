"""Compare two run folders, or two trees of them, and report what changed.

    uv run packages/engine/scripts/compare_runs.py [options] <base> <branch>

A verdict is what a run decides. That is each warning's kind, part and pin, each pin's levels
in order, the order of edges across pins, every serial byte, bus phase, record, pixel write,
LED latch and network row, each screen, and where the run ended. A verdict that differs is a
change. A reading is a number the run measures. That is an analog column of
`traces/analog.f64` and its envelope, the operating point when the run has no trace, and the
decimal values inside a warning. The report gives each reading's worst deviation, as a share
of its span. A time is when an edge, a row or a warning happened.
A bus one run carries as records and the other as edges compares by decoding the edges into
records. `docs/engine/run-folder.md#comparing-two-runs` says what each file adds.

When <base> or <branch> holds a run folder's files, both must, and each is one run. Otherwise
each run folder under <base> is paired with the folder at the same path under <branch>.

Exit status 0 means every file was read and every verdict is the same. 1 means a verdict
changed, a run is in only one tree, or a time or reading went past its option. 2 means a usage
error or input the tool cannot read in full, which it names on stderr.
"""

import argparse
import bisect
import csv
import difflib
import hashlib
import io
import json
import math
import os
import re
import sys
from array import array
from pathlib import Path

RUN_FILES = ("manifest.json", "diagnostics.json", "observations.json", "traces")
# The files `orbe-run run` writes for every netlist, rejected or not.
ENGINE_FILES = ("manifest.json", "diagnostics.json", "observations.json")
# Columns that name who sent a row. Rows are compared in order within each sender, since
# a time that moves can reorder two senders' rows in the file.
SENDER_COLUMNS = ("part", "usart", "pin")
# The share of the widest span in a unit under which a column's own span holds only digits
# no reading shows. The engine's own model tests use the same floor.
RESIDUE = 1e-6
LEVELS = {"0": "low", "1": "high", None: "unknown"}
VCD_UNITS = {"s": 10**12, "ms": 10**9, "us": 10**6, "ns": 10**3, "ps": 1}
WHOLE = re.compile(r"-?[0-9]+")


class Unreadable(Exception):
    """A folder or file the tool cannot read in full."""


def need(ok, path, what):
    if not ok:
        raise Unreadable(f"{path} {what}")


def is_run(path):
    # A link that leads nowhere still marks a run, so the run names it as unreadable.
    return any((path / name).exists() or (path / name).is_symlink() for name in RUN_FILES)


def follow(path, ancestors, inside=None):
    """`path`'s real path, and whether it is a folder. A link that leads nowhere or round in
    a circle, a folder that holds itself, and with `inside` a link that leaves that folder are
    each unreadable. `ancestors` holds the real path of each folder above `path`."""
    try:
        real = Path(os.path.realpath(path, strict=True))
    except OSError as error:
        raise Unreadable(f"{path} links to nothing it can read ({error.strerror})") from error
    if inside is not None and real != inside and inside not in real.parents:
        raise Unreadable(f"{path} links to {real}, outside the run folder")
    if real.is_dir():
        need(real not in ancestors, path, "links back to a folder that holds it")
        return real, True
    need(real.is_file(), path, "is neither a file nor a folder")
    return real, False


def children(folder):
    try:
        return sorted(folder.iterdir())
    except OSError as error:
        raise Unreadable(f"{folder}: {error}") from error


def run_files(root):
    """Each file of a run folder the tool reads, relative to it. That is `manifest.json`,
    `diagnostics.json` and `observations.json`, and every file under `traces/`, through any
    link that stays inside the folder."""
    inside = Path(os.path.realpath(root))
    out = []

    def visit(folder, prefix, ancestors):
        for path in children(folder):
            name = prefix + path.name
            if not prefix and path.name not in RUN_FILES:
                continue
            real, is_folder = follow(path, ancestors, inside)
            if not prefix:
                need(is_folder == (path.name == "traces"), path, "is a folder" if is_folder else "is not a folder")
            if is_folder:
                visit(path, name + "/", ancestors | {real})
            else:
                out.append(name)

    visit(root, "", {inside})
    return sorted(out)


def runs_under(root):
    """Each run folder under `root`, following every link."""
    out = []

    def visit(folder, ancestors):
        for path in children(folder):
            real, is_folder = follow(path, ancestors)
            if not is_folder:
                continue
            if is_run(path):
                out.append(path)
            else:
                visit(path, ancestors | {real})

    visit(root, {Path(os.path.realpath(root))})
    return out


def is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def read_text(path):
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as error:
        raise Unreadable(f"{path}: {error}") from error


def finite_float(text):
    value = float(text)
    if not math.isfinite(value):
        raise ValueError(f"{text} is not a finite number")
    return value


def no_constant(name):
    raise ValueError(f"{name} is not a number JSON allows")


def parse_json(text):
    """JSON text, where NaN, Infinity and a number too large for a float are errors."""
    return json.loads(text, parse_float=finite_float, parse_constant=no_constant)


def read_json(path):
    text = read_text(path)
    need(text.strip(), path, "is empty")
    try:
        return parse_json(text)
    except ValueError as error:
        raise Unreadable(f"{path}: {error}") from error


def is_time_key(key):
    return key == "t_ps" or key.endswith("_ps")


def seconds(ps):
    """A time in picoseconds as a short string in the unit that fits it."""
    value = abs(ps)
    for unit, scale in (("s", 1e12), ("ms", 1e9), ("us", 1e6), ("ns", 1e3)):
        if value >= scale:
            return f"{ps / scale:.6g} {unit}"
    return f"{ps:.6g} ps"


def when(ps):
    return "no time" if ps is None else seconds(ps)


def number(value):
    return f"{value:.4g}"


class Run:
    """One run folder. A folder the engine wrote holds every file `orbe-run` writes for
    each run. In any other folder every file is optional, so a capture compares too."""

    def __init__(self, path):
        self.path = Path(path)
        if not self.path.is_dir():
            raise Unreadable(f"{self.path} is not a folder")
        self.files = run_files(self.path)
        manifest = self.path / "manifest.json"
        self.manifest = read_json(manifest) if self.has("manifest.json") else None
        need(self.manifest is None or isinstance(self.manifest, dict), manifest, "is not an object")
        # The engine wrote this folder, so a file one side lacks is a change, not a gap.
        self.engine = self.manifest is not None and "run_format" in self.manifest
        # The trace files `analog` reads, which no other comparison reads again.
        self.trace_files = set()
        if self.engine:
            for name in ENGINE_FILES:
                need(self.has(name), self.path, f"has no {name}, which every engine run folder holds")

    def has(self, name):
        return name in self.files

    def json(self, name):
        return read_json(self.path / name)

    def diagnostics(self):
        if not self.has("diagnostics.json"):
            return None
        path = self.path / "diagnostics.json"
        items = self.json("diagnostics.json")
        need(isinstance(items, list), path, "is not a list")
        for k, item in enumerate(items, start=1):
            need(isinstance(item, dict), path, f"entry {k} is not an object")
            need(isinstance(item.get("code"), str), path, f"entry {k} has no code")
            refs = item.get("refs")
            need(
                refs is None or (isinstance(refs, list) and all(isinstance(ref, str) for ref in refs)),
                path,
                f"entry {k} refs is not a list of refs",
            )
            need(item.get("t_ps") is None or is_int(item["t_ps"]), path, f"entry {k} t_ps is not a whole number")
            need(item.get("data") is None or isinstance(item["data"], dict), path, f"entry {k} data is not an object")
        return items

    def observations(self):
        if not self.has("observations.json"):
            return None
        path = self.path / "observations.json"
        data = self.json("observations.json")
        need(isinstance(data, dict), path, "is not an object")
        need(data.get("end_ps") is None or is_int(data["end_ps"]), path, "end_ps is not a whole number")
        op = data.get("op")
        need(
            op is None or (isinstance(op, dict) and all(is_number(value) for value in op.values())),
            path,
            "op is not an object of numbers",
        )
        switches = data.get("switches")
        need(switches is None or isinstance(switches, dict), path, "switches is not an object")
        for ref, edges in (switches or {}).items():
            need(
                isinstance(edges, list) and all(isinstance(edge, dict) and is_int(edge.get("t_ps")) for edge in edges),
                path,
                f"switches {ref} is not a list of edges with a whole t_ps",
            )
        logic = data.get("logic")
        need(
            logic is None or (isinstance(logic, dict) and all(isinstance(item, dict) for item in logic.values())),
            path,
            "logic is not an object of pin summaries",
        )
        for ref, item in (logic or {}).items():
            for key in ("first_ps", "last_ps"):
                need(item.get(key) is None or is_int(item[key]), path, f"logic {ref} {key} is not a whole number")
        return data

    def analog(self):
        """`(times, {ref: (unit, rows, lows, highs)})`, or None with no trace."""
        if not self.has("traces/index.json"):
            return None
        where = self.path / "traces" / "index.json"
        index = self.json("traces/index.json")
        try:
            rows = index["rows"]
            columns = index["analog"]["columns"]
            time_file = index["time"]["file"]
            analog_file = index["analog"]["file"]
            envelope_file = (index.get("envelope") or {}).get("file")
        except (KeyError, TypeError, AttributeError) as error:
            raise Unreadable(f"{where}: no {error}") from error
        need(is_int(rows) and rows >= 1, where, f"rows is {rows!r}, and a trace holds at least 1 row")
        need(
            isinstance(columns, list)
            and all(isinstance(column, dict) and isinstance(column.get("ref"), str) for column in columns),
            where,
            "analog.columns is not a list of columns with a ref",
        )
        refs = [column["ref"] for column in columns]
        need(len(set(refs)) == len(refs), where, "names one column twice")
        # A trace of one row has no interval, so its envelope file is not read.
        read = [time_file, analog_file] + ([envelope_file] if envelope_file and rows > 1 else [])
        for name in read:
            need(isinstance(name, str) and f"traces/{name}" in self.files, where, f"names {name!r}, not in traces/")
        self.trace_files = {"traces/index.json", *(f"traces/{name}" for name in read)}
        if isinstance(envelope_file, str):
            self.trace_files.add(f"traces/{envelope_file}")
        times = load(self.path / "traces" / time_file, "Q")
        values = load(self.path / "traces" / analog_file, "d")
        if len(times) != rows or len(values) != rows * len(columns):
            raise Unreadable(f"{self.path}/traces: sizes do not match index.json")
        need(
            all(a < b for a, b in zip(times, times[1:], strict=False)),
            self.path / "traces" / time_file,
            "does not rise from row to row",
        )
        finite(values, refs, rows, self.path / "traces" / analog_file)
        envelope = None
        if envelope_file and rows > 1:
            envelope = load(self.path / "traces" / envelope_file, "d")
            if len(envelope) != 2 * (rows - 1) * len(columns):
                raise Unreadable(f"{self.path}/traces/{envelope_file}: size does not match")
            finite(envelope, refs, 2 * (rows - 1), self.path / "traces" / envelope_file)
        out = {}
        for k, column in enumerate(columns):
            series = values[k * rows : (k + 1) * rows]
            lows = highs = None
            if envelope is not None:
                start = 2 * k * (rows - 1)
                lows = envelope[start : start + rows - 1]
                highs = envelope[start + rows - 1 : start + 2 * (rows - 1)]
            out[column["ref"]] = (column.get("unit", ""), series, lows, highs)
        return times, out

    def logic(self):
        """`traces/logic.vcd` as `read_vcd` gives it, or None."""
        if not self.has("traces/logic.vcd"):
            return None
        return read_vcd(self.path / "traces" / "logic.vcd")

    def tables(self):
        """Each CSV of traces/, as `{name: (header, rows)}`, with each time a whole number of
        picoseconds or None for an empty cell."""
        out = {}
        for name in self.files:
            if name.startswith("traces/") and name.endswith(".csv"):
                out[name] = read_csv(self.path / name)
        return out

    def network(self):
        if not self.has("traces/network.jsonl"):
            return None
        path = self.path / "traces" / "network.jsonl"
        rows = []
        for k, line in enumerate(read_text(path).splitlines(), start=1):
            if not line.strip():
                continue
            try:
                row = parse_json(line)
            except ValueError as error:
                raise Unreadable(f"{path}: line {k}: {error}") from error
            need(isinstance(row, dict), path, f"line {k} is not an object")
            for key, value in row.items():
                need(
                    not is_time_key(key) or value is None or is_int(value),
                    path,
                    f"line {k} {key} is not a whole number",
                )
            rows.append(row)
        return rows

    def others(self):
        """Every file of traces/ that no other comparison reads, such as a screen's frame
        memory, compared byte for byte. `analog` must run first."""
        return [
            name
            for name in self.files
            if name.startswith("traces/")
            and name not in self.trace_files
            and name not in ("traces/logic.vcd", "traces/network.jsonl")
            and not name.endswith(".csv")
        ]

    def bytes(self, name):
        path = self.path / name
        try:
            data = path.read_bytes()
        except OSError as error:
            raise Unreadable(f"{path}: {error}") from error
        need(data, path, "is empty")
        return data


def load(path, kind):
    data = array(kind)
    try:
        data.frombytes(path.read_bytes())
    except (OSError, ValueError) as error:
        raise Unreadable(f"{path}: {error}") from error
    if sys.byteorder == "big":
        data.byteswap()
    return data


def finite(values, refs, per_column, path):
    if all(map(math.isfinite, values)):
        return
    k = next(k for k, value in enumerate(values) if not math.isfinite(value))
    raise Unreadable(f"{path} holds {values[k]}, which is not finite, in column {refs[k // per_column]}")


def read_csv(path):
    text = read_text(path)
    try:
        lines = list(csv.reader(io.StringIO(text, newline="")))
    except csv.Error as error:
        raise Unreadable(f"{path}: {error}") from error
    need(lines and lines[0], path, "is empty, with no header")
    header = lines[0]
    need(len(set(header)) == len(header), path, "names one column twice")
    rows = []
    for k, cells in enumerate(lines[1:], start=2):
        need(len(cells) == len(header), path, f"line {k} has {len(cells)} cells, and its header {len(header)}")
        row = dict(zip(header, cells, strict=True))
        for column in header:
            if is_time_key(column):
                cell = row[column]
                need(cell == "" or WHOLE.fullmatch(cell), path, f"line {k} {column} is {cell!r}, not a whole number")
                row[column] = int(cell) if cell else None
        rows.append(row)
    return header, rows


class Logic:
    """A logic.vcd. `signals` maps each `#scope.logic.var` to its initial level and its edges
    as `[(t_ps, level, order)]`. A level is "0", "1", "x" or "z", and the initial level is
    None when the file names none at its start. `order` counts the value changes in the file,
    so two edges at one time keep the order the file gives them. `span` is the first and last
    time the file names, or None when it names none."""

    def __init__(self, signals, span):
        self.signals = signals
        self.span = span


def read_vcd(path):
    tokens = read_text(path).split()
    need(tokens, path, "is empty")
    try:
        return parse_vcd(tokens, path)
    except (ValueError, IndexError) as error:
        raise Unreadable(f"{path} is cut short or malformed ({error})") from error


def end_of(tokens, k):
    return tokens.index("$end", k)


def parse_vcd(tokens, path):
    scale = 1
    names = {}
    out = {}
    scopes = []
    at = first = None
    defined = dumping = False
    order = 0
    k = 0
    while k < len(tokens):
        token = tokens[k]
        if token == "$scope":
            end = end_of(tokens, k)
            need(end - k >= 3, path, "has a $scope without a name")
            scopes.append(tokens[k + 2])
            k = end + 1
        elif token == "$upscope":
            need(scopes, path, "closes a scope it never opened")
            scopes.pop()
            k = end_of(tokens, k) + 1
        elif token == "$var":
            end = end_of(tokens, k)
            need(end - k >= 5, path, "has a $var without a code and a name")
            need(tokens[k + 2] == "1", path, "has a vector signal, which is not a pin")
            code, name = tokens[k + 3], tokens[k + 4]
            ref = f"#{'.'.join(scopes)}.logic.{name}"
            need(ref not in out, path, f"declares {ref} twice")
            names.setdefault(code, []).append(ref)
            out[ref] = [None, []]
            k = end + 1
        elif token == "$timescale":
            end = end_of(tokens, k)
            match = re.fullmatch(r"(1|10|100)\s*(s|ms|us|ns|ps)", " ".join(tokens[k + 1 : end]))
            if not match:
                raise Unreadable(f"{path}: timescale {' '.join(tokens[k + 1 : end])}")
            scale = int(match.group(1)) * VCD_UNITS[match.group(2)]
            k = end + 1
        elif token == "$enddefinitions":
            need(not scopes, path, "leaves a scope open")
            defined = True
            k = end_of(tokens, k) + 1
        elif token in ("$dumpvars", "$dumpall", "$dumpon", "$dumpoff"):
            dumping = True
            k += 1
        elif token == "$end":
            dumping = False
            k += 1
        elif token.startswith("$"):
            # $date, $version, $comment and the rest hold nothing a level needs.
            k = end_of(tokens, k) + 1
        elif not defined:
            raise Unreadable(f"{path} changes a value before $enddefinitions")
        elif token.startswith("#"):
            need(token[1:].isdigit(), path, f"has the time {token}, which is not a whole number")
            t = int(token[1:]) * scale
            need(at is None or t >= at, path, f"goes back in time at {token}")
            at = t
            first = t if first is None else first
            k += 1
        else:
            need(token[0] not in "bBrR", path, "has a vector or real value, which is not a pin")
            level, code = token[0].lower(), token[1:]
            need(level in "01xz" and code in names, path, f"has {token!r}, which is no level of a declared pin")
            need(at is not None or dumping, path, f"changes {token!r} before it names a time")
            for ref in names[code]:
                signal = out[ref]
                if at is None or (signal[0] is None and not signal[1] and (dumping or at == 0)):
                    signal[0] = level
                else:
                    last = signal[1][-1][1] if signal[1] else signal[0]
                    if level != last:
                        signal[1].append((at, level, order))
            order += 1
            k += 1
    need(defined, path, "is cut short, with no $enddefinitions")
    need(not dumping, path, "is cut short inside $dumpvars")
    need(out, path, "declares no pin")
    span = None if first is None else (first, at)
    return Logic({ref: (initial, edges) for ref, (initial, edges) in out.items()}, span)


class Report:
    """What changed between two runs."""

    def __init__(self, label):
        self.label = label
        self.verdicts = []
        self.times = []  # (ps, what)
        self.readings = []  # (share, line)
        self.notes = []
        self.warnings = []
        self.near = []
        self.compared = None

    def verdict(self, text):
        self.verdicts.append(text)

    def gap(self, gaps, text):
        """Something only one run holds. Between two engine runs it is a change, and with a
        capture on either side it is noted and not compared."""
        if gaps:
            self.notes.append(f"{text}, so it is not compared")
        else:
            self.verdict(text)

    def time(self, moved_ps, what):
        if moved_ps:
            self.times.append((moved_ps, what))

    def reading(self, share, text):
        self.readings.append((share, text))


def compare(base, branch, label):
    report = Report(label)
    gaps = not (base.engine and branch.engine)
    compared = []
    base_tables, branch_tables = base.tables(), branch.tables()
    base_logic, branch_logic = base.logic(), branch.logic()
    explained = decode_records((base_tables, base_logic), (branch_tables, branch_logic), report)
    for name in sorted(set(base.files) ^ set(branch.files)):
        if name in explained:
            continue
        side = "base" if name in base.files else "branch"
        report.gap(gaps, f"{name} is only in the {side}")
    if base.engine and branch.engine:
        base_input = (base.manifest.get("input") or {}).get("sha256")
        if base_input != (branch.manifest.get("input") or {}).get("sha256"):
            report.notes.append("the two runs read different netlists")
    base_diagnostics, branch_diagnostics = base.diagnostics(), branch.diagnostics()
    if base_diagnostics is not None and branch_diagnostics is not None:
        compare_diagnostics(base_diagnostics, branch_diagnostics, report)
        compared.append("diagnostics.json")
    base_traces, branch_traces = base.analog(), branch.analog()
    base_observations, branch_observations = base.observations(), branch.observations()
    if base_observations is not None and branch_observations is not None:
        if compare_observations(
            base_observations,
            branch_observations,
            report,
            has_vcd=base.has("traces/logic.vcd") and branch.has("traces/logic.vcd"),
            has_trace=base_traces is not None and branch_traces is not None,
            gaps=gaps,
        ):
            compared.append("observations.json")
    if base_traces is not None and branch_traces is not None:
        if compare_analog(base_traces, branch_traces, report, gaps):
            compared.append("traces/analog.f64")
    if base_logic is not None and branch_logic is not None:
        ends = (end_of_run(base_observations, base_traces), end_of_run(branch_observations, branch_traces))
        if compare_logic(base_logic, branch_logic, report, gaps, ends):
            compared.append("traces/logic.vcd")
    for name in sorted(set(base_tables) & set(branch_tables)):
        if compare_table(name, base_tables[name], branch_tables[name], report, gaps):
            compared.append(name)
    base_rows, branch_rows = base.network(), branch.network()
    if base_rows is not None and branch_rows is not None:
        compare_rows("traces/network.jsonl", base_rows, branch_rows, report)
        compared.append("traces/network.jsonl")
    for name in sorted(set(base.others()) & set(branch.others())):
        if base.bytes(name) != branch.bytes(name):
            report.verdict(f"{name} differs")
        compared.append(name)
    if gaps:
        # A capture on either side compares only what both hold, so nothing in common
        # would read as no change.
        if not compared:
            raise Unreadable(f"{base.path} and {branch.path} hold nothing both can compare")
        report.compared = compared
    report.warnings = summarize(branch_diagnostics or [])
    return report


LINK = "traces/link.csv"


def decode_records(base, branch, report):
    """Pairs each sender's `link.csv` records that one run holds with the edges the other run
    gives on the same pins, for each kind in DECODERS. `base` and `branch` are each a run's
    `(tables, logic)`. The edges decode to rows, which are compared with the records op for
    op, their times with `--time-ps`. The paired records leave the run's `link.csv`, and the
    decoded edges, on the pins whose edges match the sender's, leave the other run's
    `logic.vcd`, so what is left compares as before. Returns the files one run holds only
    because of the paired records, or that hold no record."""
    explained = set()
    sides = (("base", base), ("branch", branch))
    for (side, (tables, own_logic)), (other_side, (other_tables, logic)) in (sides, sides[::-1]):
        if LINK not in tables or logic is None:
            continue
        header, rows = tables[LINK]
        # A `link.csv` with no row holds no record, as no file does. A chip whose bus could
        # run as records writes one though it never sends.
        if not rows and LINK not in other_tables:
            explained.add(LINK)
            continue
        others = other_tables.get(LINK, (header, []))[1]
        groups = {}
        for row in rows:
            if row.get("kind") in DECODERS or row.get("kind") == "spi":
                groups.setdefault((row.get("part"), row.get("pin"), row.get("kind"), row.get("lanes")), []).append(row)
        paired = set()
        # Each sender's `spi` windows, from every group, which leave the edges only once every
        # group of the sender has read them, since its groups share `SCK` and `MOSI`.
        spi_windows = {}
        for (part, pin, kind, lanes), records in sorted(groups.items(), key=repr):
            theirs = [o for o in others if (o.get("part"), o.get("pin"), o.get("kind")) == (part, pin, kind)]
            if kind == "spi":
                # The rows both runs hold, such as an SPI master's on the CS a sketch also
                # bit-bangs, compare as rows. The rest pair with the other run's edges.
                records = held_only(records, theirs)
                if not records:
                    continue
                sent = [row for row in rows if (row.get("part"), row.get("kind")) == (part, "spi")]
                found = decode_spi_records(part, pin, records, sent, (side, own_logic), (other_side, logic), report)
                if found is not None:
                    refs, windows = found
                    paired.update(id(row) for row in records)
                    spi_windows.setdefault(tuple(refs), []).extend(windows)
                continue
            if theirs:
                continue
            refs = [f"#{part}.logic.{name}" for name in (pin, lanes)]
            if not all(ref in logic.signals for ref in refs):
                continue
            decoded, windows = DECODERS[kind](*(logic.signals[ref] for ref in refs))
            what = f"{LINK} part={part} pin={pin} {kind} rows"
            report.notes.append(f"{what} of the {side} are compared with the {other_side}'s edges on {pin} and {lanes}")
            compare_decoded(what, other_side, records, decoded, report)
            paired.update(id(row) for row in records)
            drop_edges(logic, refs, windows)
        for refs, windows in sorted(spi_windows.items()):
            drop_spi_edges(list(refs), windows, own_logic, logic)
        if paired:
            tables[LINK] = (header, [row for row in rows if id(row) not in paired])
            if LINK not in other_tables and not tables[LINK][1]:
                explained.add(LINK)
    return explained


def held_only(rows, others):
    """The `spi` `rows` of one sender's group that `others`, the other run's rows of the same
    group, do not hold too, matched in order by what each carries and not by its times. With
    more rows apart than [`HELD_ONLY_CELLS`] weighs, none is taken and the group compares as
    rows."""
    if not others:
        return rows

    def key(row):
        return (row.get("cs"), row.get("phases"), row.get("bytes"), row.get("hash"))

    mine, theirs = [key(row) for row in rows], [key(row) for row in others]
    head = 0
    while head < min(len(mine), len(theirs)) and mine[head] == theirs[head]:
        head += 1
    tail = 0
    while tail < min(len(mine), len(theirs)) - head and mine[-1 - tail] == theirs[-1 - tail]:
        tail += 1
    middle, against = mine[head : len(mine) - tail], theirs[head : len(theirs) - tail]
    if not middle:
        return []
    if not against or len(middle) * len(against) > HELD_ONLY_CELLS:
        return rows[head : len(rows) - tail] if not against else []
    matcher = difflib.SequenceMatcher(None, middle, against, autojunk=False)
    common = {head + a + k for a, _, n in matcher.get_matching_blocks() for k in range(n)}
    return [row for k, row in enumerate(rows) if head <= k < len(rows) - tail and k not in common]


# How many pairs of rows [`held_only`] may weigh. A group with more apart than that compares as
# rows, as one either run holds in full does.
HELD_ONLY_CELLS = 4_000_000


# The pins of a sender's SPI master, `SCK` and `MOSI`, by the pins its signals name. An
# ATmega328P's are `PB5` and `PB3`. A sender whose firmware shifts bits out on two other port
# pins, as `shiftOut` does, sends records on those, which [`spi_refs`] finds from the edges.
SPI_PINS = (("PB5", "PB3"),)

# How long after a record's end a shift register's serial out may still move, in ps. A
# MAX7219's `tDO` is 25 ns.
SHIFT_OUT_PS = 25_000


def spi_refs(part, logic, records):
    """The refs of the clock and data pins of `part`'s `spi` `records` in `logic`: its SPI
    master's `SCK` and `MOSI` when their edges carry every record's bits, else the first pair
    of its pins that do, a clock with a rise inside the first record's window. With no such
    pair, the first it tried, or `None` when it has none to try."""
    pins = sorted(ref for ref in logic.signals if ref.startswith(f"#{part}.logic."))
    known = [[f"#{part}.logic.{name}" for name in names] for names in SPI_PINS]
    found = [refs for refs in known if all(ref in logic.signals for ref in refs)]
    start, end = records[0]["start_ps"], records[0]["t_ps"]
    clocks = [ref for ref in pins if any(start <= t <= end and level == "1" for t, level, _ in logic.signals[ref][1])]
    pairs = found + [[clock, data] for clock in clocks for data in pins if data != clock and [clock, data] not in found]
    return next((refs for refs in pairs if spi_mismatch(refs, records, logic) is None), next(iter(pairs), None))


def spi_bits(refs, logic, start, end):
    """The levels the data pin of `refs` holds at each rise of its clock from `start` to `end`."""
    (_, clock_edges), (data_initial, data_edges) = (logic.signals[ref] for ref in refs)
    rises = [(t, order) for t, level, order in clock_edges if level == "1"]
    changes = [(t, order) for t, _, order in data_edges]
    first, last = bisect.bisect_left(rises, (start,)), bisect.bisect_right(rises, (end, math.inf))
    bits = []
    for at in rises[first:last]:
        n = bisect.bisect_left(changes, at)
        bits.append(data_edges[n - 1][1] if n else data_initial)
    return "".join(bits).replace("x", "0").replace("z", "0")


def spi_mismatch(refs, records, logic):
    """The first of `records` whose bits the edges on `refs` do not carry, as `(row, what the
    edges carry)`, or `None` when they carry every one. The bits before the first whole byte
    are the row's phase, as a bit-banged record carries them."""
    for k, row in enumerate(records):
        bits = spi_bits(refs, logic, row["start_ps"], row["t_ps"])
        lead = len(bits) % 8
        phases = f"{lead}/1:{int(bits[:lead], 2):0{(lead + 3) // 4}x}" if lead else ""
        data = bytes(int(bits[n : n + 8], 2) for n in range(lead, len(bits), 8))
        count, digest = int(row.get("bytes") or 0), row.get("hash")
        found = hashlib.sha256(data).hexdigest()[:16]
        if (row.get("phases") or "") != phases or len(data) != count or found != digest:
            return k, f"{len(bits)} bits there, {found}"
    return None


def decode_spi_records(part, pin, records, sent, own, other, report):
    """Pairs `part`'s `spi` records that one run holds, sent with `pin` as their `CS` or
    clock, with the bits the other run's edges on its clock and data pins carry inside each
    record's window, from its `start_ps` to its `t_ps`. `own` and `other` are each a run's
    `(side, logic)`. A bit is the data pin's level at a rise of the clock, as a mode 0 master
    and a shift register's clock take it, and the bits group into bytes most significant
    first, with the bits before the first whole byte as the row's phase. Each record's phase,
    byte count and hash must match its window's, or it is a verdict. The edges stay, so
    another group of the same sender reads them too, and [`drop_spi_edges`] takes them out
    once every group has. A burst still under way when the run ends has no row yet. So when
    `pin` falls in the run that holds the records after its last row and stays low to the
    end, the window from that fall on is left out too. `sent` is every `spi` row of `part` in
    that run, whatever its `pin`, since a gap between two rows of this group can hold a row of
    another, such as a one-bit row whose `pin` is the clock. Returns the refs of the clock and
    data pins and the windows of the paired records, or `None` when they were not paired."""
    (side, own_logic), (other_side, logic) = own, other
    refs = spi_refs(part, logic, records)
    if refs is None:
        return None
    what = f"{LINK} part={part} pin={pin} spi rows"
    names = " and ".join(ref.rsplit(".", 1)[1] for ref in refs)
    report.notes.append(f"{what} of the {side} are compared with the {other_side}'s edges on {names}")
    windows = [(row["start_ps"], row["t_ps"]) for row in records]
    bad = spi_mismatch(refs, records, logic)
    if bad is not None:
        k, carry = bad
        row = records[k]
        holds = f"{int(row.get('bytes') or 0)} bytes"
        if row.get("phases"):
            holds = f"phase {row['phases']} and {holds}"
        report.verdict(
            f"{what} row {k + 1} holds {holds}, {row.get('hash')}, and the {other_side}'s edges carry {carry}"
        )
        return refs, windows
    latch = own_logic.signals.get(f"#{part}.logic.{pin}") if own_logic is not None else None
    # A run that halts mid-burst, such as when the firmware moves another pin between two
    # bits, ends the row there with its `CS` still held, and shows the data pin at each halt.
    # So a burst's rows leave gaps: from `pin`'s fall to the first row, when the data moved
    # before the first bit, and from a held row to the next row or `pin`'s rise. The edges
    # there carry no bit, only the clock's fall and the data's moves.
    # The run that holds the records shows a move the core made on the bus before `pin` fell,
    # such as its clock settling to its idle level, at the halt that fall lands at. So that gap
    # reaches back to that run's last edge on the bus before the fall.
    edges = latch[1] if latch else []
    falls = [t for t, level, _ in edges if level == "0"]
    rises = [t for t, level, _ in edges if level == "1"]
    own = own_logic.signals if own_logic is not None else {}
    bus = sorted(t for ref in refs if ref in own for t, _, _ in own[ref][1])
    gaps = []
    for k, row in enumerate(records):
        before = records[k - 1]["t_ps"] if k else -math.inf
        n = bisect.bisect_left(falls, row["start_ps"])
        if n and before < falls[n - 1]:
            moved = bisect.bisect_left(bus, falls[n - 1])
            start = max(before, bus[moved - 1]) if moved else falls[n - 1]
            gaps.append((start, row["start_ps"]))
        if row.get("cs") == "held":
            n = bisect.bisect_right(rises, row["t_ps"])
            after = records[k + 1]["start_ps"] if k + 1 < len(records) else math.inf
            end = min(after, rises[n] if n < len(rises) else math.inf)
            if end < math.inf:
                gaps.append((row["t_ps"], end))
    for start, end in gaps:
        bits = "".join(spi_bits(refs, logic, a + 1, b - 1) for a, b in outside(start, end, sent))
        if bits:
            report.verdict(
                f"{what} have no row for the {len(bits)} bits the {other_side}'s edges carry"
                f" from {seconds(start)} to {seconds(end)}"
            )
        windows.append((start, end))
    if latch and latch[1] and latch[1][-1][1] == "0" and latch[1][-1][0] > records[-1]["t_ps"]:
        windows.append((latch[1][-1][0], math.inf))
        report.notes.append(f"{what} leave out the burst under way at the end, from {pin} low at {latch[1][-1][0]} ps")
    return refs, windows


def outside(start, end, rows):
    """The pieces of the window from `start` to `end` that no row of `rows` covers, from its
    `start_ps` to its `t_ps`."""
    pieces = []
    for row in sorted(rows, key=lambda row: row["start_ps"]):
        if row["t_ps"] <= start or row["start_ps"] >= end:
            continue
        if row["start_ps"] > start:
            pieces.append((start, row["start_ps"]))
        start = max(start, row["t_ps"])
    if start < end:
        pieces.append((start, end))
    return pieces


def drop_spi_edges(refs, windows, own_logic, logic):
    """Takes the edges inside a sender's `spi` record `windows` out of both runs, on `refs`,
    its clock and data pins, and every pin with their edges. The run that holds the records
    has none on the clock there, and on the data pin only the last bit of each byte or burst,
    which the edges reach at another time inside the window. So do the edges on the `DIN` of
    each shift register those clocks reach, up to [`SHIFT_OUT_PS`] after a window, since a
    chain passes each bit on through its serial out."""
    # Each shift register those clocks reach, by a `CLK` with the edges of the clock.
    sck = logic.signals[refs[0]]
    chained = [
        ref.rsplit(".", 1)[0] + ".DIN"
        for ref, signal in logic.signals.items()
        if ref.endswith(".logic.CLK") and signal[0] == sck[0] and same_edges(signal[1], sck[1])
    ]
    drop_edges(logic, refs, windows)
    if own_logic is not None and all(ref in own_logic.signals for ref in refs):
        drop_edges(own_logic, refs, windows)
    late = [(start, end + SHIFT_OUT_PS) for start, end in windows]
    for run in (logic, own_logic):
        for ref in chained:
            if ref in run.signals and ref not in refs:
                initial, edges = run.signals[ref]
                run.signals[ref] = (initial, [edge for edge in edges if not inside(edge[0], late)])


def compare_decoded(what, other_side, records, decoded, report):
    ops = [row.get("phases") for row in records]
    found = [phases for _, phases in decoded]
    if ops != found:
        k = next((k for k, (a, b) in enumerate(zip(ops, found, strict=False)) if a != b), min(len(ops), len(found)))
        was = found[k] if k < len(found) else "nothing"
        now = ops[k] if k < len(ops) else "nothing"
        report.verdict(
            f"{what} have {len(ops)} records, and the {other_side}'s edges decode to {len(found)},"
            f" first apart at row {k + 1}, {now} against {was}"
        )
        return
    moved = max((abs(row["t_ps"] - t) for row, (t, _) in zip(records, decoded, strict=True)), default=0)
    report.time(moved, f"{what} against the decoded edges")


def drop_edges(logic, refs, windows):
    """Takes out of `logic` the edges inside `windows` on `refs` and on every signal whose
    level and edges match one of them, which is a pin on the same line."""
    lines = [logic.signals[ref] for ref in refs]
    for ref, (initial, edges) in list(logic.signals.items()):
        if not any(initial == start and same_edges(edges, line) for start, line in lines):
            continue
        logic.signals[ref] = (initial, [edge for edge in edges if not inside(edge[0], windows)])


def same_edges(a, b):
    return len(a) == len(b) and all(x[:2] == y[:2] for x, y in zip(a, b, strict=True))


def inside(t, windows):
    return any(start <= t <= end for start, end in windows)


def decode_i2c(scl, sda):
    """An I2C bus's edges as the rows a master's `i2c` records give, `[(t_ps, phases)]`,
    and the windows from each START to its STOP, `[(start_ps, end_ps)]`. `scl` and `sda` are
    each `(initial level, edges)`. A START joins the row of the event after it. A written byte
    ends at its 8th SCL rise, a read byte starts at the SCL fall that begins it, the master's
    ACK or NACK ends at the 9th SCL rise of a read byte, and a STOP ends at its SDA rise. The
    targets' answer joins the row it answers, as the records write it: `+` or `-` for the ACK
    or NACK SDA reads at a written byte's 9th SCL rise, and after `R` the byte SDA reads at the
    read byte's 8 rises."""
    (clock, scl_edges), (data, sda_edges) = scl, sda
    events = sorted(
        [(t, order, "scl", level) for t, level, order in scl_edges]
        + [(t, order, "sda", level) for t, level, order in sda_edges]
    )
    rows, windows, ops = [], [], []
    busy = None  # when the transfer under way began
    bit = byte = 0
    address = reading = read_next = False
    asked = None  # the row whose answer the bits under way carry

    def answer(text):
        nonlocal asked
        if asked is not None:
            t, phases = rows[asked]
            rows[asked] = (t, phases + text)
        asked = None

    for t, _, line, level in events:
        if line == "sda":
            data = level
            if clock != "1":
                continue
            if level == "0":
                busy = t if busy is None else busy
                ops.append("S")
                asked = None
                bit = byte = 0
                address, reading, read_next = True, False, False
            elif busy is not None:
                rows.append((t, " ".join([*ops, "P"])))
                windows.append((busy, t))
                ops, busy, asked = [], None, None
            continue
        clock = level
        if busy is None:
            continue
        if level == "1":
            bit += 1
            if bit <= 8:
                byte = byte * 2 + (data == "1")
                if bit == 8 and reading:
                    answer(f"{byte:02x}")
                elif bit == 8:
                    rows.append((t, " ".join([*ops, f"W{byte:02x}"])))
                    ops, asked = [], len(rows) - 1
            elif bit == 9:
                ack = data == "0"
                if not reading:
                    answer("+" if ack else "-")
                if reading:
                    rows.append((t, " ".join([*ops, "A" if ack else "N"])))
                    ops = []
                    read_next = ack
                elif address:
                    read_next = ack and bool(byte & 1)
                address = False
        elif bit == 9:
            bit = byte = 0
            reading, read_next = read_next, False
            if reading:
                rows.append((t, " ".join([*ops, "R"])))
                ops, asked = [], len(rows) - 1
    if busy is not None:
        windows.append((busy, math.inf))
    return rows, windows


# Each records kind whose rows a run's edges decode to, by its `kind` in `link.csv`. A
# decoder takes the signals named by the row's `pin` and `lanes` cells.
DECODERS = {"i2c": decode_i2c}


def end_of_run(observations, traces):
    """The last time a run covers, from `end_ps` or its last trace row, or None."""
    if observations and observations.get("end_ps") is not None:
        return observations["end_ps"]
    if traces is not None:
        return traces[0][-1]
    return None


def split_data(data):
    """A warning's data as its exact part and its readings. The readings are every decimal,
    and every time such as `peak_ps` or `over_ps`, which says when or how long and is read
    like a value."""
    exact, values = [], {}
    for key, value in sorted((data or {}).items()):
        if isinstance(value, float) or (is_int(value) and key.endswith("_ps")):
            values[key] = value
        else:
            exact.append((key, json.dumps(value, sort_keys=True)))
    return tuple(exact), values


def diagnostic_key(item):
    exact, _ = split_data(item.get("data"))
    return (item.get("code"), item.get("severity"), tuple(item.get("refs") or ()), exact)


def name_of(item):
    refs = " ".join(item.get("refs") or ())
    return f"{item.get('severity', 'warning')} {item.get('code')}" + (f" {refs}" if refs else "")


def compare_diagnostics(base, branch, report):
    groups = {}
    for side, items in ((0, base), (1, branch)):
        for item in items:
            groups.setdefault(diagnostic_key(item), ([], []))[side].append(item)
    for key in sorted(groups, key=repr):
        olds, news = groups[key]
        for old, new in zip(olds, news, strict=False):
            name = name_of(old)
            _, old_values = split_data(old.get("data"))
            _, new_values = split_data(new.get("data"))
            was, now = old.get("t_ps"), new.get("t_ps")
            if (was is None) != (now is None):
                report.verdict(f"{name} starts at {when(now)}, was {when(was)}")
            elif was is not None:
                report.time(abs(now - was), f"{name} starts")
            for field in sorted(set(old_values) | set(new_values)):
                if field not in old_values or field not in new_values:
                    report.verdict(f"{name} data.{field} is only in one run")
                    continue
                was, now = old_values[field], new_values[field]
                share = relative(was, now)
                if share:
                    report.reading(share, f"{name} data.{field} {number(now)}, was {number(was)}")
        for item in olds[len(news) :]:
            report.verdict(f"{name_of(item)} is gone{at(item)}")
        for item in news[len(olds) :]:
            report.verdict(f"{name_of(item)} is new{at(item)}")


def at(item):
    t = item.get("t_ps")
    return "" if t is None else f" (at {seconds(t)})"


def relative(was, now):
    if was == now:
        return 0.0
    scale = max(abs(was), abs(now))
    return abs(now - was) / scale if scale else math.inf


def compare_observations(base, branch, report, has_vcd, has_trace, gaps):
    """Compares each key both files hold. Returns whether any value was compared."""
    compared = False
    for key in sorted(set(base) | set(branch)):
        if key == "near":
            # A reading near a limit is no verdict. A run from before `near` reads as none.
            near_flips(base.get("near") or [], branch.get("near") or [], report)
            continue
        if key not in base or key not in branch:
            side = "base" if key in base else "branch"
            if gaps:
                report.notes.append(f"observations {key} is only in the {side}, so it is not compared")
                continue
        if key == "logic" and has_vcd:
            continue
        old, new = base.get(key), branch.get(key)
        if key == "end_ps":
            compared = True
            if old != new:
                report.verdict(f"the run ends at {ends(branch)}, was {ends(base)}")
        elif key == "op":
            old, new = old or {}, new or {}
            for ref in sorted(set(old) ^ set(new)):
                report.gap(gaps, f"reading {ref} is only in the {'base' if ref in old else 'branch'}")
            if not has_trace:
                for ref in sorted(set(old) & set(new)):
                    compared = True
                    share = relative(old[ref], new[ref])
                    if share:
                        report.reading(share, f"{ref} {number(new[ref])}, was {number(old[ref])}")
        elif key == "switches":
            compared = compared or bool(set(old or {}) & set(new or {}))
            for ref in sorted(set(old or {}) | set(new or {})):
                edges(f"switch {ref}", (old or {}).get(ref), (new or {}).get(ref), report)
        elif key == "logic":
            compared = compared or bool(set(old or {}) & set(new or {}))
            for ref in sorted(set(old or {}) | set(new or {})):
                summary(ref, (old or {}).get(ref), (new or {}).get(ref), report)
        elif isinstance(old, dict) and isinstance(new, dict):
            compared = True
            for name in sorted(set(old) | set(new)):
                if old.get(name) != new.get(name):
                    report.verdict(f"observations {key}.{name} differs{fields(old.get(name), new.get(name))}")
        else:
            compared = True
            if old != new:
                report.verdict(f"observations {key} differs")
    return compared


def near_flips(old, new, report):
    """Each reading that turned near, or stopped being near, by its code, limit and ref."""

    def keyed(entries):
        return {(e.get("code"), e.get("limit"), e.get("ref")): e for e in entries if isinstance(e, dict)}

    was, now = keyed(old), keyed(new)
    for key in sorted(set(was) | set(now), key=lambda k: tuple(str(part) for part in k)):
        code, limit, ref = key
        if key in now and key not in was:
            e = now[key]
            held = f"{number(e.get('reading'))} {e.get('unit')} against {number(e.get('value'))}"
            report.near.append(f"{ref} now near its {limit} limit ({code}), {held}")
        elif key in was and key not in now:
            e = was[key]
            held = f"{number(e.get('reading'))} {e.get('unit')} against {number(e.get('value'))}"
            report.near.append(f"{ref} no longer near its {limit} limit ({code}), was {held}")


def ends(observations):
    end = observations.get("end_ps")
    return "nothing solved" if end is None else seconds(end)


def fields(old, new):
    if not isinstance(old, dict) or not isinstance(new, dict):
        return ""
    names = sorted(name for name in set(old) | set(new) if old.get(name) != new.get(name))
    return f" ({', '.join(names)})" if names else ""


def edges(what, old, new, report):
    if old is None or new is None:
        report.verdict(f"{what} is only in one run")
        return
    old_states = [edge.get("state") for edge in old]
    new_states = [edge.get("state") for edge in new]
    if old_states != new_states:
        report.verdict(f"{what} has {len(new)} edges, was {len(old)}")
        return
    moved = max((abs(a["t_ps"] - b["t_ps"]) for a, b in zip(old, new, strict=False)), default=0)
    report.time(moved, f"{what} edges")


def summary(ref, old, new, report):
    if old is None or new is None:
        report.verdict(f"pin {ref} is only in one run")
        return
    for key in ("initial", "final", "count"):
        if old.get(key) != new.get(key):
            report.verdict(f"pin {ref} {key} is {new.get(key)}, was {old.get(key)}")
            return
    for key in ("first_ps", "last_ps"):
        if (old.get(key) is None) != (new.get(key) is None):
            report.verdict(f"pin {ref} {key} is {new.get(key)}, was {old.get(key)}")
        elif old.get(key) is not None:
            report.time(abs(new[key] - old[key]), f"pin {ref} {key}")


def compare_logic(base, branch, report, gaps, ends):
    """Compares each pin both files hold, and the order of their edges. Returns whether any
    pin was compared."""
    shared = sorted(set(base.signals) & set(branch.signals))
    for ref in sorted(set(base.signals) ^ set(branch.signals)):
        report.gap(gaps, f"pin {ref} is only in the {'base' if ref in base.signals else 'branch'}")
    if not shared:
        return False
    if gaps:
        windows = []
        for logic, end in zip((base, branch), ends, strict=True):
            if logic.span is not None:
                windows.append((logic.span[0], max(logic.span[1], end if end is not None else logic.span[1])))
        if len(windows) == 2 and (windows[0][1] < windows[1][0] or windows[1][1] < windows[0][0]):
            raise Unreadable(
                f"traces/logic.vcd covers {when(windows[0][0])} to {when(windows[0][1])} in the base and"
                f" {when(windows[1][0])} to {when(windows[1][1])} in the branch, which do not overlap"
            )
    matched = []
    for ref in shared:
        (old_initial, old), (new_initial, new) = base.signals[ref], branch.signals[ref]
        if old_initial != new_initial:
            report.verdict(
                f"pin {ref} starts {LEVELS.get(new_initial, new_initial)}, was {LEVELS.get(old_initial, old_initial)}"
            )
            continue
        old_levels = [edge[1] for edge in old]
        new_levels = [edge[1] for edge in new]
        if old_levels != new_levels:
            first = next(
                (k for k, (a, b) in enumerate(zip(old_levels, new_levels, strict=False)) if a != b),
                min(len(old), len(new)),
            )
            t = old[first][0] if first < len(old) else new[first][0]
            report.verdict(
                f"pin {ref} has {len(new)} edges, was {len(old)}, first apart at edge {first + 1} ({seconds(t)})"
            )
            continue
        matched.append(ref)
        moved = max((abs(a[0] - b[0]) for a, b in zip(old, new, strict=False)), default=0)
        report.time(moved, f"pin {ref} edges")
    # Two engine files order edges at one time as the file gives them. A capture's clock
    # rounds edges onto one time, so there two edges at one time have no order.
    swapped = reorder(base.signals, branch.signals, matched, exact=not gaps)
    if swapped:
        (early, m, _), (late, n, t) = swapped
        report.verdict(f"pin {late} edge {n} now comes before pin {early} edge {m} (at {seconds(t)})")
    return True


def reorder(base, branch, refs, exact):
    """The first two edges on the pins `refs` whose order the branch reverses, as
    `(earlier in the base, later in the base)`, each `(ref, edge number, base t_ps)`, or None.
    An edge's rank is its time, and with `exact` its place in the file too."""

    def rank(edge):
        return (edge[0], edge[2]) if exact else (edge[0],)

    events = []
    for ref in refs:
        for n, (old, new) in enumerate(zip(base[ref][1], branch[ref][1], strict=True), start=1):
            events.append((rank(old), rank(new), ref, n, old[0]))
    events.sort(key=lambda event: (event[0], event[1]))
    latest = None  # the edge with the latest branch rank among those earlier in the base
    k = 0
    while k < len(events):
        j = k
        while j < len(events) and events[j][0] == events[k][0]:
            j += 1
        group = events[k:j]
        if latest is not None:
            for event in group:
                if event[1] < latest[1]:
                    return latest[2:4] + (latest[4],), event[2:4] + (event[4],)
        for event in group:
            if latest is None or event[1] > latest[1]:
                latest = event
        k = j
    return None


def senders(rows, header):
    keys = [name for name in SENDER_COLUMNS if name in header]
    out = {}
    for row in rows:
        out.setdefault(tuple(row.get(name) for name in keys), []).append(row)
    return keys, out


def compare_table(name, base, branch, report, gaps):
    """Compares one CSV on the columns both hold. Returns whether it shares any column."""
    (old_header, old_rows), (new_header, new_rows) = base, branch
    header = [column for column in old_header if column in new_header]
    for column in sorted(set(old_header) ^ set(new_header)):
        report.gap(gaps, f"{name} column {column} is only in the {'base' if column in old_header else 'branch'}")
    if not header:
        return False
    times = [column for column in header if is_time_key(column)]
    keys, old_groups = senders(old_rows, header)
    _, new_groups = senders(new_rows, header)
    for sender in sorted(set(old_groups) | set(new_groups), key=repr):
        who = " ".join(f"{key}={value}" for key, value in zip(keys, sender, strict=False))
        what = f"{name}" + (f" {who}" if who else "")
        olds, news = old_groups.get(sender, []), new_groups.get(sender, [])
        strip = [[row[column] for column in header if column not in times] for row in olds]
        stripped = [[row[column] for column in header if column not in times] for row in news]
        if strip != stripped:
            first = next(
                (k for k, (a, b) in enumerate(zip(strip, stripped, strict=False)) if a != b),
                min(len(strip), len(stripped)),
            )
            report.verdict(f"{what} has {len(news)} rows, was {len(olds)}, first apart at row {first + 1}")
            continue
        moved = moved_times(what, olds, news, times, report)
        if moved is not None:
            report.time(moved, f"{what} rows")
    return True


def moved_times(what, olds, news, keys, report):
    """The most any time of paired rows moved, or None after a time that only one row has,
    which is a verdict. `keys` lists the time keys, or None for every `_ps` key a row has."""
    moved = 0
    for k, (old, new) in enumerate(zip(olds, news, strict=True), start=1):
        names = keys if keys is not None else sorted({key for key in (*old, *new) if is_time_key(key)})
        for key in names:
            was, now = old.get(key), new.get(key)
            if (was is None) != (now is None):
                report.verdict(f"{what} row {k} {key} is {when(now)}, was {when(was)}")
                return None
            if was is not None:
                moved = max(moved, abs(now - was))
    return moved


def compare_rows(name, base, branch, report):
    strip = [{k: v for k, v in row.items() if not is_time_key(k)} for row in base]
    stripped = [{k: v for k, v in row.items() if not is_time_key(k)} for row in branch]
    if strip != stripped:
        first = next(
            (k for k, (a, b) in enumerate(zip(strip, stripped, strict=False)) if a != b), min(len(strip), len(stripped))
        )
        report.verdict(f"{name} has {len(branch)} rows, was {len(base)}, first apart at row {first + 1}")
        return
    moved = moved_times(name, base, branch, None, report)
    if moved is not None:
        report.time(moved, f"{name} rows")


def compare_analog(base, branch, report, gaps):
    """Compares each column both traces hold. Returns whether any column was compared."""
    (old_times, old_columns), (new_times, new_columns) = base, branch
    for ref in sorted(set(old_columns) ^ set(new_columns)):
        report.gap(gaps, f"reading {ref} is only in the {'base' if ref in old_columns else 'branch'}")
    shared = sorted(set(old_columns) & set(new_columns))
    if not shared:
        return False
    same_rows = old_times == new_times
    if not same_rows:
        inside = [t for t in old_times if new_times[0] <= t <= new_times[-1]]
        if not inside:
            raise Unreadable(
                f"traces/analog.f64 samples {when(old_times[0])} to {when(old_times[-1])} in the base and"
                f" {when(new_times[0])} to {when(new_times[-1])} in the branch, which do not overlap"
            )
        report.notes.append(
            "the traces have different rows, so the branch is read as straight lines between its rows,"
            " and the envelopes are not compared"
        )
        if inside[0] != old_times[0] or inside[-1] != old_times[-1]:
            report.notes.append(f"the traces overlap from {when(inside[0])} to {when(inside[-1])} only")
    spans = {ref: span_of(*old_columns[ref][1:]) for ref in old_columns}
    widest = {}
    for ref, span in spans.items():
        unit = old_columns[ref][0]
        widest[unit] = max(widest.get(unit, 0.0), span)
    for ref in shared:
        unit, old, old_lows, old_highs = old_columns[ref]
        new_unit, new, new_lows, new_highs = new_columns[ref]
        if unit != new_unit:
            report.verdict(f"reading {ref} is in {new_unit}, was {unit}")
            continue
        span = spans[ref]
        if same_rows:
            worst, where = deviation(old, new)
            kind = "row"
            if old_lows is not None and new_lows is not None:
                for name, a, b in (("low", old_lows, new_lows), ("high", old_highs, new_highs)):
                    gap, k = deviation(a, b)
                    if gap > worst:
                        worst, where, kind = gap, k, f"{name} between rows"
            t = old_times[where]
        else:
            worst, t = resampled(old_times, old, new_times, new)
            kind = "row"
        if not worst:
            continue
        # A span under RESIDUE of the widest in its unit holds only digits no reading shows,
        # such as nanovolts on an ideal rail, so its share is taken of that floor.
        floor = max(span, RESIDUE * widest[unit])
        share = worst / floor if floor else math.inf
        report.reading(
            share,
            f"{ref} moved {number(worst)} {unit} at the {kind} at {seconds(t)}, {percent(share)} of its span"
            f" {number(span)} {unit}",
        )
    return True


def span_of(values, lows, highs):
    low = min(min(values), min(lows) if lows else math.inf)
    high = max(max(values), max(highs) if highs else -math.inf)
    return high - low


def deviation(old, new):
    worst, where = 0.0, 0
    for k, (a, b) in enumerate(zip(old, new, strict=False)):
        gap = abs(a - b)
        if gap > worst:
            worst, where = gap, k
    return worst, where


def resampled(old_times, old, new_times, new):
    """The worst gap of `old` from `new` read as straight lines, over the times both hold."""
    worst, at_ps, j = 0.0, 0, 0
    for t, value in zip(old_times, old, strict=False):
        if t < new_times[0] or t > new_times[-1]:
            continue
        while j + 1 < len(new_times) and new_times[j + 1] < t:
            j += 1
        if new_times[j] == t or j + 1 == len(new_times):
            guess = new[j]
        else:
            t0, t1 = new_times[j], new_times[j + 1]
            guess = new[j] + (new[j + 1] - new[j]) * (t - t0) / (t1 - t0)
        gap = abs(guess - value)
        if gap > worst:
            worst, at_ps = gap, t
    return worst, at_ps


def percent(share):
    return "all" if math.isinf(share) else f"{share * 100:.3g}%"


def summarize(diagnostics):
    """Each warning by kind, part and pin, with how often and when it first came."""
    out = {}
    for item in diagnostics:
        key = name_of(item)
        count, first = out.get(key, (0, None))
        t = item.get("t_ps")
        out[key] = (count + 1, t if first is None else first)
    return [
        f"{key} x{count}" + ("" if first is None else f", first at {seconds(first)}")
        for key, (count, first) in out.items()
    ]


def pairs(base, branch):
    """`[(label, base run, branch run)]`, and the paths only one side holds."""
    if is_run(base) or is_run(branch):
        for path in (base, branch):
            need(is_run(path), path, "holds no run folder files, so there is nothing to compare")
        return [(str(branch), base, branch)], []
    found, missing = [], []
    for side, root in ((0, base), (1, branch)):
        for folder in runs_under(root):
            rel = folder.relative_to(root)
            other = (branch if side == 0 else base) / rel
            if is_run(other):
                if side == 0:
                    found.append((str(rel), folder, other))
            else:
                missing.append((str(rel), "base" if side == 0 else "branch"))
    return found, missing


def show(report, args):
    lines = []
    status = "verdicts CHANGED" if report.verdicts else "same verdicts"
    timed = [(ps, what) for ps, what in report.times if ps > args.time_ps]
    barred = [(share, text) for share, text in report.readings if args.bar is not None and share > args.bar]
    if not report.verdicts and (timed or barred):
        status = "same verdicts, " + ", ".join(
            part
            for part in (
                f"{len(timed)} time{'s' if len(timed) > 1 else ''} past {args.time_ps} ps" if timed else "",
                f"{len(barred)} reading{'s' if len(barred) > 1 else ''} past the bar" if barred else "",
            )
            if part
        )
    moved = len(report.readings)
    lines.append(f"{report.label}: {status}" + (f", {moved} reading{'s' if moved > 1 else ''} moved" if moved else ""))
    lines += [f"  verdict  {text}" for text in report.verdicts]
    for ps, what in sorted(report.times, key=lambda item: -item[0])[: args.limit]:
        lines.append(f"  time     {what} moved by up to {seconds(ps)}")
    if len(report.times) > args.limit:
        lines.append(f"  time     and {len(report.times) - args.limit} more")
    ranked = sorted(report.readings, key=lambda item: -item[0])
    for _, text in ranked[: args.limit]:
        lines.append(f"  reading  {text}")
    if len(ranked) > args.limit:
        lines.append(f"  reading  and {len(ranked) - args.limit} more")
    lines += [f"  near     {text}" for text in report.near]
    if report.compared is not None:
        lines.append(f"  compared {', '.join(report.compared)}")
    lines += [f"  note     {text}" for text in report.notes]
    if args.warnings:
        lines += [f"  warns    {text}" for text in report.warnings] or ["  warns    none"]
    failed = bool(report.verdicts or timed or barred)
    return lines, failed


def nonnegative(text):
    value = float(text)
    if not math.isfinite(value) or value < 0:
        raise argparse.ArgumentTypeError(f"{text} is not a share of 0 or more")
    return value


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("base", type=Path, help="the run folder, or tree of them, to compare against")
    parser.add_argument("branch", type=Path, help="the run folder, or tree of them, to compare")
    parser.add_argument(
        "--bar",
        type=nonnegative,
        help="fail when a reading moves by more than this share of its span, such as 0.001",
    )
    parser.add_argument(
        "--time-ps",
        type=int,
        default=0,
        help="how far an edge, a row or a warning's start may move, in ps (default 0)",
    )
    parser.add_argument(
        "--limit",
        type=int,
        default=5,
        help="how many times and readings to list for each run, worst first (default 5)",
    )
    parser.add_argument(
        "--warnings",
        action="store_true",
        help="list the warnings each branch run raises, by kind, part and pin",
    )
    args = parser.parse_args(argv)
    for path in (args.base, args.branch):
        if not path.is_dir():
            print(f"compare_runs: {path} is not a folder", file=sys.stderr)
            return 2
    try:
        found, missing = pairs(args.base, args.branch)
    except Unreadable as error:
        print(f"compare_runs: {error}", file=sys.stderr)
        return 2
    failed = errors = 0
    changed = []
    for label, base, branch in found:
        try:
            lines, bad = show(compare(Run(base), Run(branch), label), args)
        except Unreadable as error:
            print(f"compare_runs: {error}", file=sys.stderr)
            errors += 1
            continue
        except Exception as error:  # noqa: BLE001
            # Any other failure still leaves the two runs unread, so it is no answer either.
            print(f"compare_runs: {label} could not be read, {type(error).__name__} {error}", file=sys.stderr)
            errors += 1
            continue
        print("\n".join(lines))
        if bad:
            failed += 1
            changed.append(label)
    for label, side in missing:
        print(f"{label}: only in the {side}")
    if len(found) > 1 or missing:
        total = len(found)
        print(
            f"compared {total} run{'s' if total != 1 else ''}: {total - failed - errors} same, {failed} changed"
            + (f" ({', '.join(changed)})" if changed else "")
            + (f", {len(missing)} only in one tree" if missing else "")
            + (f", {errors} unreadable" if errors else "")
        )
    if errors:
        return 2
    if not found and not missing:
        print("compare_runs: no run folders to compare", file=sys.stderr)
        return 2
    return 1 if failed or missing else 0


if __name__ == "__main__":
    sys.exit(main())
