"""Compare two run folders, or two trees of them, and report what changed.

    uv run packages/engine/scripts/compare_runs.py [options] <base> <branch>

A verdict is what a run decides: each warning's kind, part and pin, each pin's levels in
order, every serial byte, bus phase, record, pixel write, LED latch and network row, each
screen, and where the run ended. A verdict that differs is a change. A reading is a number
the run measures: an analog column of `traces/analog.f64` and its envelope, the operating
point when the run has no trace, and the decimal values inside a warning. The report gives
each reading's worst deviation, as a share of its span. A time is when an edge, a row or a
warning happened. `docs/engine/run-folder.md#comparing-two-runs` says what each file adds.

When <base> holds a run folder's files it is one run, and <branch> is the other. Otherwise
each run folder under <base> is paired with the folder at the same path under <branch>.

Exit status 0 means every verdict is the same, 1 that one changed or a time or reading
went past its option, and 2 a usage error or a folder it cannot read.
"""

import argparse
import csv
import json
import math
import re
import sys
from array import array
from pathlib import Path

RUN_FILES = ("manifest.json", "diagnostics.json", "observations.json", "traces")
# Files of traces/ that carry analog readings or the logic levels. Every other file there
# is compared as a table, as network rows, or byte for byte.
ANALOG_FILES = {"index.json", "time.u64", "analog.f64", "envelope.f64"}
# Columns that name who sent a row. Rows are compared in order within each sender, since
# a time that moves can reorder two senders' rows in the file.
SENDER_COLUMNS = ("part", "usart", "pin")
# The share of the widest span in a unit under which a column's own span holds only digits
# no reading shows. The engine's own model tests use the same floor.
RESIDUE = 1e-6
LEVELS = {"0": "low", "1": "high"}
VCD_UNITS = {"s": 10**12, "ms": 10**9, "us": 10**6, "ns": 10**3, "ps": 1}


class Unreadable(Exception):
    """A folder or file the tool cannot read."""


def is_run(path):
    return any((path / name).exists() for name in RUN_FILES)


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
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


def number(value):
    return f"{value:.4g}"


class Run:
    """One run folder. Every file is optional, so a folder from a capture compares too."""

    def __init__(self, path):
        self.path = Path(path)
        if not self.path.is_dir():
            raise Unreadable(f"{self.path} is not a folder")
        manifest = self.path / "manifest.json"
        self.manifest = read_json(manifest) if manifest.exists() else None
        # The engine wrote this folder, so a file one side lacks is a change, not a gap.
        self.engine = isinstance(self.manifest, dict) and "run_format" in self.manifest
        self.files = sorted(
            str(path.relative_to(self.path))
            for path in self.path.rglob("*")
            if path.is_file() and path.name != "netlist.json" and (path.parent != self.path or path.name in RUN_FILES)
        )

    def has(self, name):
        return name in self.files

    def json(self, name):
        return read_json(self.path / name)

    def diagnostics(self):
        return self.json("diagnostics.json") if self.has("diagnostics.json") else None

    def observations(self):
        return self.json("observations.json") if self.has("observations.json") else None

    def analog(self):
        """`(times, {ref: (unit, rows, lows, highs)})`, or None with no trace."""
        if not self.has("traces/index.json"):
            return None
        index = self.json("traces/index.json")
        try:
            rows = index["rows"]
            columns = index["analog"]["columns"]
            times = load(self.path / "traces" / index["time"]["file"], "Q")
            values = load(self.path / "traces" / index["analog"]["file"], "d")
            envelope_file = index.get("envelope", {}).get("file")
        except (KeyError, TypeError) as error:
            raise Unreadable(f"{self.path}/traces/index.json: no {error}") from error
        if len(times) != rows or len(values) != rows * len(columns):
            raise Unreadable(f"{self.path}/traces: sizes do not match index.json")
        envelope = None
        if envelope_file and rows > 1:
            envelope = load(self.path / "traces" / envelope_file, "d")
            if len(envelope) != 2 * (rows - 1) * len(columns):
                raise Unreadable(f"{self.path}/traces/{envelope_file}: size does not match")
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
        """`{ref: (initial, [(t_ps, level)])}` from `traces/logic.vcd`, or None."""
        if not self.has("traces/logic.vcd"):
            return None
        return read_vcd(self.path / "traces" / "logic.vcd")

    def tables(self):
        """Each CSV of traces/, as `{name: (header, rows)}`."""
        out = {}
        for name in self.files:
            if name.startswith("traces/") and name.endswith(".csv"):
                with open(self.path / name, newline="", encoding="utf-8") as handle:
                    reader = csv.reader(handle)
                    header = next(reader, [])
                    out[name] = (header, [dict(zip(header, row, strict=False)) for row in reader])
        return out

    def network(self):
        if not self.has("traces/network.jsonl"):
            return None
        text = (self.path / "traces" / "network.jsonl").read_text(encoding="utf-8")
        try:
            return [json.loads(line) for line in text.splitlines() if line.strip()]
        except ValueError as error:
            raise Unreadable(f"{self.path}/traces/network.jsonl: {error}") from error

    def others(self):
        """Every file of traces/ compared byte for byte, such as a screen's frame memory."""
        return [
            name
            for name in self.files
            if name.startswith("traces/")
            and name.removeprefix("traces/") not in ANALOG_FILES
            and not name.endswith((".csv", ".vcd", ".jsonl"))
        ]


def load(path, kind):
    data = array(kind)
    try:
        data.frombytes(path.read_bytes())
    except (OSError, ValueError) as error:
        raise Unreadable(f"{path}: {error}") from error
    if sys.byteorder == "big":
        data.byteswap()
    return data


def read_vcd(path):
    """`{"#scope.logic.var": (initial, [(t_ps, level)])}`. Levels are "0", "1", "x" or "z"."""
    tokens = path.read_text(encoding="utf-8").split()
    scale = 1
    names = {}
    out = {}
    scopes = []
    at = None
    k = 0
    while k < len(tokens):
        token = tokens[k]
        if token == "$scope":
            scopes.append(tokens[k + 2])
            k = tokens.index("$end", k) + 1
        elif token == "$upscope":
            scopes.pop()
            k = tokens.index("$end", k) + 1
        elif token == "$var":
            end = tokens.index("$end", k)
            code, name = tokens[k + 3], tokens[k + 4]
            ref = f"#{'.'.join(scopes)}.logic.{name}"
            names.setdefault(code, []).append(ref)
            out[ref] = [None, []]
            k = end + 1
        elif token == "$timescale":
            end = tokens.index("$end", k)
            match = re.fullmatch(r"(1|10|100)\s*(s|ms|us|ns|ps)", " ".join(tokens[k + 1 : end]))
            if not match:
                raise Unreadable(f"{path}: timescale {' '.join(tokens[k + 1 : end])}")
            scale = int(match.group(1)) * VCD_UNITS[match.group(2)]
            k = end + 1
        elif token in ("$enddefinitions", "$dumpvars", "$dumpall", "$dumpon", "$dumpoff", "$end"):
            k += 1
        elif token.startswith("$"):
            # $date, $version, $comment and the rest hold nothing a level needs.
            k = tokens.index("$end", k) + 1
        elif token.startswith("#"):
            at = int(token[1:]) * scale
            k += 1
        else:
            if token[0] in "bBrR":
                raise Unreadable(f"{path}: a vector or real signal is not a pin")
            level, code = token[0].lower(), token[1:]
            for ref in names.get(code, ()):
                signal = out[ref]
                last = signal[1][-1][1] if signal[1] else signal[0]
                if signal[0] is None:
                    signal[0] = level
                elif level != last:
                    signal[1].append((at, level))
            k += 1
    return {ref: (initial, edges) for ref, (initial, edges) in out.items()}


class Report:
    """What changed between two runs."""

    def __init__(self, label):
        self.label = label
        self.verdicts = []
        self.times = []  # (ps, what)
        self.readings = []  # (share, line)
        self.notes = []
        self.warnings = []

    def verdict(self, text):
        self.verdicts.append(text)

    def time(self, moved_ps, what):
        if moved_ps:
            self.times.append((moved_ps, what))

    def reading(self, share, text):
        self.readings.append((share, text))


def compare(base, branch, label):
    report = Report(label)
    gaps = not (base.engine and branch.engine)
    only = sorted(set(base.files) ^ set(branch.files))
    for name in only:
        side = "base" if name in base.files else "branch"
        if gaps:
            report.notes.append(f"{name} is only in the {side}, so it is not compared")
        else:
            report.verdict(f"{name} is only in the {side}")
    if base.engine and branch.engine:
        base_input = base.manifest.get("input", {}).get("sha256")
        if base_input != branch.manifest.get("input", {}).get("sha256"):
            report.notes.append("the two runs read different netlists")
    compare_diagnostics(base.diagnostics(), branch.diagnostics(), report)
    base_traces, branch_traces = base.analog(), branch.analog()
    compare_observations(
        base.observations(),
        branch.observations(),
        report,
        has_vcd=base.has("traces/logic.vcd") and branch.has("traces/logic.vcd"),
        has_trace=base_traces is not None and branch_traces is not None,
    )
    if base_traces is not None and branch_traces is not None:
        compare_analog(base_traces, branch_traces, report)
    base_logic, branch_logic = base.logic(), branch.logic()
    if base_logic is not None and branch_logic is not None:
        compare_logic(base_logic, branch_logic, report, gaps)
    base_tables, branch_tables = base.tables(), branch.tables()
    for name in sorted(set(base_tables) & set(branch_tables)):
        compare_table(name, base_tables[name], branch_tables[name], report)
    base_rows, branch_rows = base.network(), branch.network()
    if base_rows is not None and branch_rows is not None:
        compare_rows("traces/network.jsonl", base_rows, branch_rows, report)
    for name in sorted(set(base.others()) & set(branch.others())):
        if (base.path / name).read_bytes() != (branch.path / name).read_bytes():
            report.verdict(f"{name} differs")
    report.warnings = summarize(branch.diagnostics() or [])
    return report


def split_data(data):
    """A warning's data as its exact part and its readings: every decimal, and every time
    such as `peak_ps` or `over_ps`, which says when or how long and is read like a value."""
    exact, values = [], {}
    for key, value in sorted((data or {}).items()):
        if isinstance(value, float) or (isinstance(value, int) and not isinstance(value, bool) and key.endswith("_ps")):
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
    if base is None or branch is None:
        return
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
            if old.get("t_ps") is not None and new.get("t_ps") is not None:
                report.time(abs(new["t_ps"] - old["t_ps"]), f"{name} starts")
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
    if was == now or (math.isnan(was) and math.isnan(now)):
        return 0.0
    scale = max(abs(was), abs(now))
    return abs(now - was) / scale if scale else math.inf


def compare_observations(base, branch, report, has_vcd, has_trace):
    if base is None or branch is None:
        return
    if base.get("end_ps") != branch.get("end_ps"):
        report.verdict(f"the run ends at {ends(branch)}, was {ends(base)}")
    for key in sorted(set(base) | set(branch)):
        if key == "end_ps" or (key == "logic" and has_vcd):
            continue
        old, new = base.get(key), branch.get(key)
        if key == "op":
            if not has_trace:
                for ref in sorted(set(old or {}) & set(new or {})):
                    share = relative(old[ref], new[ref])
                    if share:
                        report.reading(share, f"{ref} {number(new[ref])}, was {number(old[ref])}")
        elif key == "switches":
            for ref in sorted(set(old or {}) | set(new or {})):
                edges(f"switch {ref}", (old or {}).get(ref), (new or {}).get(ref), report)
        elif key == "logic":
            for ref in sorted(set(old or {}) | set(new or {})):
                summary(ref, (old or {}).get(ref), (new or {}).get(ref), report)
        elif isinstance(old, dict) and isinstance(new, dict):
            for name in sorted(set(old) | set(new)):
                if old.get(name) != new.get(name):
                    report.verdict(f"observations {key}.{name} differs{fields(old.get(name), new.get(name))}")
        elif old != new:
            report.verdict(f"observations {key} differs")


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
        if old.get(key) is not None and new.get(key) is not None:
            report.time(abs(new[key] - old[key]), f"pin {ref} {key}")


def compare_logic(base, branch, report, gaps):
    for ref in sorted(set(base) | set(branch)):
        if ref not in base or ref not in branch:
            side = "base" if ref in base else "branch"
            if gaps:
                report.notes.append(f"pin {ref} is only in the {side}, so it is not compared")
            else:
                report.verdict(f"pin {ref} is only in the {side}")
            continue
        (old_initial, old), (new_initial, new) = base[ref], branch[ref]
        if old_initial != new_initial:
            report.verdict(
                f"pin {ref} starts {LEVELS.get(new_initial, new_initial)}, was {LEVELS.get(old_initial, old_initial)}"
            )
            continue
        old_levels = [level for _, level in old]
        new_levels = [level for _, level in new]
        if old_levels != new_levels:
            first = next(
                (k for k, (a, b) in enumerate(zip(old_levels, new_levels, strict=False)) if a != b),
                min(len(old), len(new)),
            )
            when = old[first][0] if first < len(old) else new[first][0]
            report.verdict(
                f"pin {ref} has {len(new)} edges, was {len(old)}, first apart at edge {first + 1} ({seconds(when)})"
            )
            continue
        moved = max((abs(a[0] - b[0]) for a, b in zip(old, new, strict=False)), default=0)
        report.time(moved, f"pin {ref} edges")


def senders(rows, header):
    keys = [name for name in SENDER_COLUMNS if name in header]
    out = {}
    for row in rows:
        out.setdefault(tuple(row.get(name) for name in keys), []).append(row)
    return keys, out


def compare_table(name, base, branch, report):
    (old_header, old_rows), (new_header, new_rows) = base, branch
    header = [column for column in old_header if column in new_header]
    for column in sorted(set(old_header) ^ set(new_header)):
        report.notes.append(f"{name} column {column} is only in one run, so it is not compared")
    times = [column for column in header if is_time_key(column)]
    keys, old_groups = senders(old_rows, header)
    _, new_groups = senders(new_rows, header)
    for sender in sorted(set(old_groups) | set(new_groups), key=repr):
        who = " ".join(f"{key}={value}" for key, value in zip(keys, sender, strict=False))
        what = f"{name}" + (f" {who}" if who else "")
        olds, news = old_groups.get(sender, []), new_groups.get(sender, [])
        strip = [[row.get(column) for column in header if column not in times] for row in olds]
        stripped = [[row.get(column) for column in header if column not in times] for row in news]
        if strip != stripped:
            first = next(
                (k for k, (a, b) in enumerate(zip(strip, stripped, strict=False)) if a != b),
                min(len(strip), len(stripped)),
            )
            report.verdict(f"{what} has {len(news)} rows, was {len(olds)}, first apart at row {first + 1}")
            continue
        moved = 0
        for old, new in zip(olds, news, strict=False):
            for column in times:
                try:
                    moved = max(moved, abs(int(new[column]) - int(old[column])))
                except (KeyError, TypeError, ValueError):
                    continue
        report.time(moved, f"{what} rows")


def compare_rows(name, base, branch, report):
    strip = [{k: v for k, v in row.items() if not is_time_key(k)} for row in base]
    stripped = [{k: v for k, v in row.items() if not is_time_key(k)} for row in branch]
    if strip != stripped:
        first = next(
            (k for k, (a, b) in enumerate(zip(strip, stripped, strict=False)) if a != b), min(len(strip), len(stripped))
        )
        report.verdict(f"{name} has {len(branch)} rows, was {len(base)}, first apart at row {first + 1}")
        return
    moved = max((abs(b.get("t_ps", 0) - a.get("t_ps", 0)) for a, b in zip(base, branch, strict=False)), default=0)
    report.time(moved, f"{name} rows")


def compare_analog(base, branch, report):
    (old_times, old_columns), (new_times, new_columns) = base, branch
    for ref in sorted(set(old_columns) ^ set(new_columns)):
        side = "base" if ref in old_columns else "branch"
        report.notes.append(f"reading {ref} is only in the {side}, so it is not compared")
    same_rows = old_times == new_times
    if not same_rows:
        report.notes.append(
            "the traces have different rows, so the branch is read as straight lines between its rows,"
            " and the envelopes are not compared"
        )
    spans = {ref: span_of(*old_columns[ref][1:]) for ref in old_columns}
    widest = {}
    for ref, span in spans.items():
        unit = old_columns[ref][0]
        widest[unit] = max(widest.get(unit, 0.0), span)
    for ref in sorted(set(old_columns) & set(new_columns)):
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
            when = old_times[where]
        else:
            worst, when = resampled(old_times, old, new_times, new)
            kind = "row"
        if not worst:
            continue
        # A span under RESIDUE of the widest in its unit holds only digits no reading shows,
        # such as nanovolts on an ideal rail, so its share is taken of that floor.
        floor = max(span, RESIDUE * widest[unit])
        share = worst / floor if floor else math.inf
        where = f"at the {kind} at {seconds(when)}"
        report.reading(
            share, f"{ref} moved {number(worst)} {unit} {where}, {percent(share)} of its span {number(span)} {unit}"
        )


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
    worst, when, j = 0.0, 0, 0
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
            worst, when = gap, t
    return worst, when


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
    if is_run(base):
        return [(str(branch), base, branch)], []
    found, missing = [], []
    for side, root in ((0, base), (1, branch)):
        for manifest in sorted(root.rglob("*")):
            if manifest.is_dir() and is_run(manifest) and not is_run(manifest.parent):
                rel = manifest.relative_to(root)
                other = (branch if side == 0 else base) / rel
                if is_run(other):
                    if side == 0:
                        found.append((str(rel), manifest, other))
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
    lines += [f"  note     {text}" for text in report.notes]
    if args.warnings:
        lines += [f"  warns    {text}" for text in report.warnings] or ["  warns    none"]
    failed = bool(report.verdicts or timed or barred)
    return lines, failed


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("base", type=Path, help="the run folder, or tree of them, to compare against")
    parser.add_argument("branch", type=Path, help="the run folder, or tree of them, to compare")
    parser.add_argument(
        "--bar",
        type=float,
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
        failed = 0
        changed = []
        for label, base, branch in found:
            lines, bad = show(compare(Run(base), Run(branch), label), args)
            print("\n".join(lines))
            if bad:
                failed += 1
                changed.append(label)
    except Unreadable as error:
        print(f"compare_runs: {error}", file=sys.stderr)
        return 2
    for label, side in missing:
        print(f"{label}: only in the {side}")
    if len(found) > 1 or missing:
        total = len(found)
        print(
            f"compared {total} runs: {total - failed} same, {failed} changed"
            + (f" ({', '.join(changed)})" if changed else "")
        )
    if not found:
        print("compare_runs: no run folders to compare", file=sys.stderr)
        return 2
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
