import json
import struct
import subprocess
from pathlib import Path

import compare_runs
import pytest

REPO = Path(__file__).resolve().parents[4]

STOP = 4_000_000


def write_run(
    root,
    *,
    vout=(0.0, 1.0, 2.0, 3.0, 3.3),
    rail=(5.0, 5.0, 5.0, 5.0, 5.0),
    times=(0, 1_000_000, 2_000_000, 3_000_000, 4_000_000),
    diagnostics=None,
    edges=((1_000_000, "1"), (3_000_000, "0")),
    serial=(("1000", "u1", "USART0", "65"), ("2000", "u1", "USART0", "66")),
    screen=b"\x00\x01",
    manifest=True,
    vcd_scale="1 ps",
    vcd=None,
):
    """A run folder in the layout docs/engine/run-folder.md gives, with one pin, one UART,
    one screen file and two analog columns."""
    root.mkdir(parents=True)
    traces = root / "traces"
    traces.mkdir()
    if manifest:
        (root / "manifest.json").write_text(
            json.dumps({"run_format": 0, "input": {"file": "netlist.json", "sha256": "ab"}})
        )
    (root / "netlist.json").write_text("{}")
    if diagnostics is None:
        diagnostics = [
            {
                "code": "rating.current",
                "severity": "warning",
                "refs": ["#r1.i"],
                "t_ps": 2_000_000,
                "message": "#r1 carries 30 mA",
                "data": {"limit": 0.02, "peak": 0.03, "peak_ps": 2_500_000, "rule": "max"},
            }
        ]
    (root / "diagnostics.json").write_text(json.dumps(diagnostics))
    (root / "observations.json").write_text(
        json.dumps({"end_ps": times[-1], "op": {"#net.out": vout[0]}, "switches": {}})
    )
    rows = len(times)
    columns = [("#net.out", vout), ("#net.rail", rail)]
    (traces / "index.json").write_text(
        json.dumps(
            {
                "format": 0,
                "rows": rows,
                "grid_ps": 1_000_000,
                "stop_ps": STOP,
                "end_ps": times[-1],
                "time": {"file": "time.u64", "type": "u64le", "unit": "ps"},
                "analog": {
                    "file": "analog.f64",
                    "type": "f64le",
                    "order": "column_major",
                    "columns": [{"ref": ref, "unit": "V"} for ref, _ in columns],
                },
                "envelope": {"file": "envelope.f64", "type": "f64le", "order": "column_major"},
            }
        )
    )
    (traces / "time.u64").write_bytes(struct.pack(f"<{rows}Q", *times))
    (traces / "analog.f64").write_bytes(b"".join(struct.pack(f"<{rows}d", *values) for _, values in columns))
    envelope = b""
    for _, values in columns:
        lows = [min(a, b) for a, b in zip(values, values[1:], strict=False)]
        highs = [max(a, b) for a, b in zip(values, values[1:], strict=False)]
        envelope += struct.pack(f"<{2 * (rows - 1)}d", *lows, *highs)
    (traces / "envelope.f64").write_bytes(envelope)
    if vcd is None:
        scale = {"1 ps": 1, "1 ns": 1000}[vcd_scale]
        lines = [f"$timescale {vcd_scale} $end", "$scope module u1 $end", "$var wire 1 ! PB5 $end"]
        lines += ["$upscope $end", "$enddefinitions $end", "#0", "$dumpvars", "0!", "$end"]
        for t, level in edges:
            lines += [f"#{t // scale}", f"{level}!"]
        vcd = "\n".join(lines) + "\n"
    (traces / "logic.vcd").write_text(vcd)
    (traces / "serial.csv").write_text("t_ps,part,usart,byte\n" + "".join(",".join(row) + "\n" for row in serial))
    (traces / "display-lcd1.rgb565").write_bytes(screen)
    return root


def run(capsys, *args):
    code = compare_runs.main([str(arg) for arg in args])
    return code, capsys.readouterr().out


def test_two_runs_of_the_same_folder_report_no_change(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    code, out = run(capsys, base, branch)
    assert code == 0
    assert out == f"{branch}: same verdicts\n"


def test_a_moved_reading_is_listed_with_its_share_of_the_span(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", vout=(0.0, 1.0, 2.033, 3.0, 3.3))
    code, out = run(capsys, base, branch)
    assert code == 0
    assert "same verdicts, 1 reading moved" in out
    assert "#net.out moved 0.033 V at the row at 2 us, 1% of its span 3.3 V" in out
    code, out = run(capsys, "--bar", "0.001", base, branch)
    assert code == 1
    assert "1 reading past the bar" in out
    code, _ = run(capsys, "--bar", "0.02", base, branch)
    assert code == 0


def test_noise_on_a_rail_ranks_by_the_widest_span_in_its_unit(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", rail=(5.0, 5.0 + 1e-15, 5.0, 5.0, 5.0))
    code, out = run(capsys, base, branch)
    assert code == 0
    # 5 + 1e-15 rounds to 5 + 8.882e-16. The rail's own span is 0, so its share is of a
    # millionth of the 3.3 V the widest column spans.
    assert "#net.rail moved 8.882e-16 V at the row at 1 us, 2.69e-08% of its span 0 V" in out


def test_a_warning_that_goes_or_comes_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", diagnostics=[])
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdicts CHANGED" in out
    assert "verdict  warning rating.current #r1.i is gone (at 2 us)" in out
    code, out = run(capsys, branch, base)
    assert "verdict  warning rating.current #r1.i is new (at 2 us)" in out


def test_a_warning_on_another_pin_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    moved = json.loads((base / "diagnostics.json").read_text())
    moved[0]["refs"] = ["#r2.i"]
    branch = write_run(tmp_path / "b", diagnostics=moved)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "#r1.i is gone" in out and "#r2.i is new" in out


def test_a_warning_that_starts_later_is_a_time_and_its_values_are_readings(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    later = json.loads((base / "diagnostics.json").read_text())
    later[0]["t_ps"] += 40
    later[0]["data"]["peak"] = 0.031
    later[0]["data"]["peak_ps"] += 1000
    later[0]["message"] = "#r1 carries 31 mA"
    branch = write_run(tmp_path / "b", diagnostics=later)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "same verdicts, 1 time past 0 ps" in out
    assert "time     warning rating.current #r1.i starts moved by up to 40 ps" in out
    assert "reading  warning rating.current #r1.i data.peak 0.031, was 0.03" in out
    assert "data.peak_ps 2.501e+06, was 2.5e+06" in out
    code, _ = run(capsys, "--time-ps", "40", base, branch)
    assert code == 0


def test_a_warning_whose_rule_changes_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    other = json.loads((base / "diagnostics.json").read_text())
    other[0]["data"]["rule"] = "sustained"
    branch = write_run(tmp_path / "b", diagnostics=other)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "is gone" in out and "is new" in out


def test_a_pin_with_another_edge_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", edges=((1_000_000, "1"), (3_000_000, "0"), (3_500_000, "1")))
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  pin #u1.logic.PB5 has 3 edges, was 2, first apart at edge 3 (3.5 us)" in out


def test_a_pin_edge_that_moves_is_a_time(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", edges=((1_000_000, "1"), (3_000_250, "0")))
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "time     pin #u1.logic.PB5 edges moved by up to 250 ps" in out


def test_a_serial_byte_that_differs_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", serial=(("1000", "u1", "USART0", "65"), ("2000", "u1", "USART0", "67")))
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  traces/serial.csv part=u1 usart=USART0 has 2 rows, was 2, first apart at row 2" in out


def test_two_ports_whose_rows_swap_by_time_keep_their_verdicts(tmp_path, capsys):
    base = write_run(tmp_path / "a", serial=(("1000", "u1", "USART0", "65"), ("1001", "u1", "UART1", "66")))
    branch = write_run(tmp_path / "b", serial=(("1002", "u1", "UART1", "66"), ("1000", "u1", "USART0", "65")))
    code, out = run(capsys, "--time-ps", "1", base, branch)
    assert code == 0
    assert "traces/serial.csv part=u1 usart=UART1 rows moved by up to 1 ps" in out


def test_a_screen_that_differs_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", screen=b"\x00\x02")
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  traces/display-lcd1.rgb565 differs" in out


def test_a_file_one_engine_run_lacks_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "traces" / "serial.csv").unlink()
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  traces/serial.csv is only in the base" in out


def test_a_capture_compares_on_the_files_it_holds(tmp_path, capsys):
    """A folder without the engine's manifest, such as one a board capture fills, holds only
    what it measured. Its pin edges are in nanoseconds, its samples fall on other times, and
    it has no envelope or serial file."""
    base = write_run(tmp_path / "a")
    capture = write_run(
        tmp_path / "bench",
        manifest=False,
        times=(0, 500_000, 1_500_000, 4_000_000),
        vout=(0.0, 0.5, 1.5, 3.3),
        rail=(5.0, 5.0, 5.0, 5.0),
        vcd_scale="1 ns",
        diagnostics=json.loads((base / "diagnostics.json").read_text()),
    )
    (capture / "traces" / "serial.csv").unlink()
    (capture / "traces" / "envelope.f64").unlink()
    index = json.loads((capture / "traces" / "index.json").read_text())
    del index["envelope"]
    (capture / "traces" / "index.json").write_text(json.dumps(index))
    code, out = run(capsys, base, capture)
    assert code == 0, out
    assert "note     traces/serial.csv is only in the base, so it is not compared" in out
    assert "the traces have different rows" in out
    # At 3 us the capture's line from 1.5 V at 1.5 us to 3.3 V at 4 us reads 2.58 V.
    assert "#net.out moved 0.42 V at the row at 3 us" in out
    assert "pin" not in out.split("note")[0]


def test_a_tree_pairs_each_run_and_names_the_changed_ones(tmp_path, capsys):
    write_run(tmp_path / "base" / "blocks" / "one")
    write_run(tmp_path / "base" / "pack" / "two")
    write_run(tmp_path / "branch" / "blocks" / "one")
    write_run(tmp_path / "branch" / "pack" / "two", diagnostics=[])
    write_run(tmp_path / "branch" / "blocks" / "new")
    code, out = run(capsys, "--warnings", tmp_path / "base", tmp_path / "branch")
    assert code == 1
    lines = out.splitlines()
    assert lines[0] == "blocks/one: same verdicts"
    assert lines[1] == "  warns    warning rating.current #r1.i x1, first at 2 us"
    assert "pack/two: verdicts CHANGED" in out
    assert "  warns    none" in out
    assert "blocks/new: only in the branch" in out
    assert lines[-1] == "compared 2 runs: 1 same, 1 changed (pack/two), 1 only in one tree"


def test_a_folder_that_is_not_there_is_a_usage_error(tmp_path, capsys):
    code = compare_runs.main([str(tmp_path / "a"), str(tmp_path / "b")])
    assert code == 2
    assert "is not a folder" in capsys.readouterr().err


def two_pins(events, dumpvars=True):
    """A logic.vcd with pins PB0 (`!`) and PB1 (`"`) on u1, both low at t = 0, and `events` as
    `(t_ps, code, level)` in file order."""
    lines = ["$timescale 1 ps $end", "$scope module u1 $end"]
    lines += ["$var wire 1 ! PB0 $end", '$var wire 1 " PB1 $end', "$upscope $end", "$enddefinitions $end"]
    if dumpvars:
        lines += ["#0", "$dumpvars", "0!", '0"', "$end"]
    last = None
    for t, code, level in events:
        if t != last:
            lines.append(f"#{t}")
            last = t
        lines.append(f"{level}{code}")
    return "\n".join(lines) + "\n"


def capture(root, *, times=None, vout=None, vcd=None):
    """A folder a bench capture fills, with no manifest and only the files given."""
    traces = root / "traces"
    traces.mkdir(parents=True)
    if times is not None:
        rows = len(times)
        index = {
            "rows": rows,
            "time": {"file": "time.u64"},
            "analog": {"file": "analog.f64", "columns": [{"ref": "#net.out", "unit": "V"}]},
        }
        (traces / "index.json").write_text(json.dumps(index))
        (traces / "time.u64").write_bytes(struct.pack(f"<{rows}Q", *times))
        (traces / "analog.f64").write_bytes(struct.pack(f"<{rows}d", *vout))
    if vcd is not None:
        (traces / "logic.vcd").write_text(vcd)
    return root


def op_run(root, op):
    """An engine folder of an `op` run, which has no traces."""
    root.mkdir(parents=True)
    (root / "manifest.json").write_text(json.dumps({"run_format": 0, "input": {"sha256": "ab"}}))
    (root / "diagnostics.json").write_text("[]")
    (root / "observations.json").write_text(json.dumps({"op": op}))
    return root


def fails(capsys, *args):
    """Runs the tool on input it cannot read, and returns what it printed on stderr."""
    code = compare_runs.main([str(arg) for arg in args])
    captured = capsys.readouterr()
    assert code == 2, captured.out
    assert "same verdicts" not in captured.out
    assert captured.err.startswith("compare_runs: ")
    return captured.err


# A run on one side and nothing comparable on the other is an error, never the same.


def test_an_empty_branch_folder_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    (tmp_path / "empty").mkdir()
    assert "holds no run" in fails(capsys, base, tmp_path / "empty")
    assert "holds no run" in fails(capsys, tmp_path / "empty", base)


def test_a_branch_of_unrelated_files_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    (tmp_path / "other").mkdir()
    (tmp_path / "other" / "foo.txt").write_text("hello")
    assert "holds no run" in fails(capsys, base, tmp_path / "other")


def test_an_empty_logic_vcd_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = capture(tmp_path / "bench", vcd="")
    assert "traces/logic.vcd" in fails(capsys, base, branch)


def test_a_capture_whose_samples_miss_the_run_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = capture(tmp_path / "bench", times=(10_000_000, 20_000_000), vout=(0.0, 3.3))
    assert "overlap" in fails(capsys, base, branch)


def test_a_capture_that_shares_nothing_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    vcd = "$timescale 1 ns $end\n$scope module u9 $end\n$var wire 1 ! PD3 $end\n$upscope $end\n"
    vcd += "$enddefinitions $end\n#0\n$dumpvars\n0!\n$end\n"
    branch = capture(tmp_path / "bench", vcd=vcd)
    assert "nothing" in fails(capsys, base, branch)


def test_a_capture_report_names_the_files_it_compared(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = capture(tmp_path / "bench", times=(0, 2_000_000, 4_000_000), vout=(0.0, 2.0, 3.3))
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "  compared traces/analog.f64\n" in out


def test_a_run_only_one_tree_holds_is_a_change(tmp_path, capsys):
    write_run(tmp_path / "base" / "blocks" / "one")
    write_run(tmp_path / "branch" / "blocks" / "one")
    write_run(tmp_path / "branch" / "blocks" / "new")
    code, out = run(capsys, tmp_path / "base", tmp_path / "branch")
    assert code == 1
    assert "blocks/new: only in the branch" in out
    assert out.splitlines()[-1] == "compared 1 run: 1 same, 0 changed, 1 only in one tree"


def test_an_engine_run_without_its_diagnostics_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "diagnostics.json").unlink()
    assert "diagnostics.json" in fails(capsys, base, branch)


# Input the tool cannot read in full is an error, never the same.


def test_a_time_that_is_not_an_integer_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", serial=(("abc", "u1", "USART0", "65"), ("2000", "u1", "USART0", "66")))
    assert "traces/serial.csv" in fails(capsys, base, branch)


def test_a_csv_row_cut_short_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", serial=(("1000", "u1", "USART0", "65"), ("2000", "u1")))
    assert "traces/serial.csv" in fails(capsys, base, branch)


def test_a_csv_that_is_not_utf8_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "traces" / "serial.csv").write_bytes(b"\xff\xfe" + b"t_ps,part,usart,byte\n")
    assert "traces/serial.csv" in fails(capsys, base, branch)


def test_an_empty_csv_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "traces" / "serial.csv").write_bytes(b"")
    assert "traces/serial.csv" in fails(capsys, base, branch)


def test_a_not_a_number_reading_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", vout=(0.0, 1.0, float("nan"), 3.0, 3.3))
    assert "not finite" in fails(capsys, "--bar", "0.0001", base, branch)


def test_a_vcd_cut_in_its_header_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", vcd="$timescale 1 ps $end\n$scope module u1 $end\n$var wire 1 ! PB5\n")
    assert "traces/logic.vcd" in fails(capsys, base, branch)


def test_a_vcd_time_that_is_not_a_number_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    vcd = (base / "traces" / "logic.vcd").read_text().replace("#1000000", "#abc")
    branch = write_run(tmp_path / "b", vcd=vcd)
    assert "traces/logic.vcd" in fails(capsys, base, branch)


def test_a_trace_with_no_rows_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    index = json.loads((branch / "traces" / "index.json").read_text())
    index["rows"] = 0
    (branch / "traces" / "index.json").write_text(json.dumps(index))
    (branch / "traces" / "time.u64").write_bytes(b"")
    (branch / "traces" / "analog.f64").write_bytes(b"")
    assert "rows" in fails(capsys, base, branch)


def test_observations_that_are_not_an_object_is_an_error(tmp_path, capsys):
    base = op_run(tmp_path / "a", {"#net.a": 1.0})
    branch = op_run(tmp_path / "b", {"#net.a": 1.0})
    (branch / "observations.json").write_text("[]")
    assert "observations.json" in fails(capsys, base, branch)


def test_diagnostics_that_are_not_a_list_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "diagnostics.json").write_text("{}")
    assert "diagnostics.json" in fails(capsys, base, branch)


# A column, a reading or a pin one engine run lacks is a change.


def test_a_csv_column_one_engine_run_lacks_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", serial=(("1000", "u1", "USART0", "99"), ("2000", "u1", "USART0", "99")))
    text = (branch / "traces" / "serial.csv").read_text().replace("byte", "by", 1)
    (branch / "traces" / "serial.csv").write_text(text)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  traces/serial.csv column byte is only in the base" in out
    assert "verdict  traces/serial.csv column by is only in the branch" in out


def test_an_analog_column_one_engine_run_lacks_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    index = json.loads((branch / "traces" / "index.json").read_text())
    index["analog"]["columns"] = index["analog"]["columns"][:1]
    (branch / "traces" / "index.json").write_text(json.dumps(index))
    (branch / "traces" / "analog.f64").write_bytes((branch / "traces" / "analog.f64").read_bytes()[: 5 * 8])
    (branch / "traces" / "envelope.f64").write_bytes((branch / "traces" / "envelope.f64").read_bytes()[: 8 * 8])
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  reading #net.rail is only in the base" in out


def test_an_operating_point_one_engine_run_lacks_is_a_verdict(tmp_path, capsys):
    base = op_run(tmp_path / "a", {"#net.a": 1.0, "#net.b": 2.0})
    branch = op_run(tmp_path / "b", {"#net.a": 1.0})
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  reading #net.b is only in the base" in out


# Edge order, warning times, network times and capture first edges.


def test_two_pins_that_swap_at_one_time_are_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=two_pins([(1_000_000, "!", "1"), (1_000_000, '"', "1")]))
    branch = write_run(tmp_path / "b", vcd=two_pins([(1_000_000, '"', "1"), (1_000_000, "!", "1")]))
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdicts CHANGED" in out
    assert "verdict  pin #u1.logic.PB1 edge 1 now comes before pin #u1.logic.PB0 edge 1 (at 1 us)" in out


def test_two_pins_whose_edges_change_order_are_a_verdict_at_any_time_option(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=two_pins([(1_000_000, "!", "1"), (1_000_001, '"', "1")]))
    branch = write_run(tmp_path / "b", vcd=two_pins([(1_000_000, '"', "1"), (1_000_001, "!", "1")]))
    for option in ([], ["--time-ps", "1"], ["--time-ps", "1000000"]):
        code, out = run(capsys, *option, base, branch)
        assert code == 1
        assert "verdicts CHANGED" in out
        assert "edge 1 now comes before pin #u1.logic.PB0 edge 1" in out


def test_two_pins_whose_edges_keep_their_order_are_a_time(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=two_pins([(1_000_000, "!", "1"), (1_000_010, '"', "1")]))
    branch = write_run(tmp_path / "b", vcd=two_pins([(1_000_005, "!", "1"), (1_000_008, '"', "1")]))
    code, out = run(capsys, "--time-ps", "5", base, branch)
    assert code == 0, out
    assert "same verdicts" in out


def test_a_warning_that_loses_its_time_is_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    timeless = json.loads((base / "diagnostics.json").read_text())
    timeless[0]["t_ps"] = None
    branch = write_run(tmp_path / "b", diagnostics=timeless)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdict  warning rating.current #r1.i starts at no time, was 2 us" in out


def test_every_time_of_a_network_row_is_compared(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    row = {"t_ps": 12, "event": "http", "rtt_ps": 5000}
    (base / "traces" / "network.jsonl").write_text(json.dumps(row) + "\n")
    (branch / "traces" / "network.jsonl").write_text(json.dumps(row | {"rtt_ps": 999_999_999}) + "\n")
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "time     traces/network.jsonl rows moved by up to" in out
    (branch / "traces" / "network.jsonl").write_text(json.dumps(row | {"rtt_ps": None}) + "\n")
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "verdicts CHANGED" in out


def test_a_capture_first_edge_without_dumpvars_is_a_time(tmp_path, capsys):
    one = "$timescale 1 ps $end\n$scope module u1 $end\n$var wire 1 ! PB5 $end\n$upscope $end\n"
    one += "$enddefinitions $end\n"
    base = capture(tmp_path / "a", vcd=one + "#1000000\n1!\n#3000000\n0!\n")
    branch = capture(tmp_path / "b", vcd=one + "#2000000\n1!\n#3000000\n0!\n")
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "time     pin #u1.logic.PB5 edges moved by up to 1 us" in out


def test_a_bad_option_prints_the_usage_line(tmp_path):
    result = subprocess.run(
        ["bash", str(REPO / "scripts" / "compare-runs.sh"), "--bogus"], capture_output=True, text=True, check=False
    )
    assert result.returncode == 2
    assert result.stderr.startswith("Usage: scripts/compare-runs.sh [--base <ref>]")


# Links are followed, and a link the tool cannot follow is an error.


def linked_traces(root):
    """Moves a run's traces/ to .store/traces inside the run and links traces/ to it."""
    (root / ".store").mkdir()
    (root / "traces").rename(root / ".store" / "traces")
    (root / "traces").symlink_to(Path(".store") / "traces")
    return root


def test_a_linked_traces_folder_is_read_through_its_link(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = linked_traces(write_run(tmp_path / "b"))
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert out == f"{branch}: same verdicts\n"
    other = linked_traces(write_run(tmp_path / "c", serial=(("1000", "u1", "USART0", "99"),)))
    code, out = run(capsys, branch, other)
    assert code == 1
    assert "verdict  traces/serial.csv part=u1 usart=USART0 has 1 rows, was 2" in out


def test_a_link_that_leaves_the_run_folder_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "traces").rename(tmp_path / "shared")
    (branch / "traces").symlink_to(tmp_path / "shared")
    assert "outside the run folder" in fails(capsys, base, branch)


def test_a_dangling_link_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    for root in (base, branch):
        (root / "traces" / "serial.csv").unlink()
        (root / "traces" / "serial.csv").symlink_to(tmp_path / "missing.csv")
    assert "traces/serial.csv links to nothing" in fails(capsys, base, branch)


def test_a_link_that_loops_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "traces" / "again").symlink_to("..")
    assert "links back to a folder that holds it" in fails(capsys, base, branch)
    (branch / "traces" / "again").unlink()
    (branch / "traces" / "self").symlink_to("self")
    assert "traces/self links to nothing" in fails(capsys, base, branch)


def test_a_tree_follows_a_linked_folder(tmp_path, capsys):
    write_run(tmp_path / "base" / "blocks" / "one")
    write_run(tmp_path / "elsewhere" / "one")
    write_run(tmp_path / "elsewhere" / "extra")
    (tmp_path / "branch").mkdir()
    (tmp_path / "branch" / "blocks").symlink_to(tmp_path / "elsewhere")
    code, out = run(capsys, tmp_path / "base", tmp_path / "branch")
    assert code == 1
    assert "blocks/one: same verdicts" in out
    assert "blocks/extra: only in the branch" in out
    (tmp_path / "again").mkdir()
    (tmp_path / "again" / "blocks").symlink_to(tmp_path / "elsewhere")
    code, out = run(capsys, tmp_path / "again", tmp_path / "branch")
    assert code == 0, out
    assert out.splitlines()[-1] == "compared 2 runs: 2 same, 0 changed"


def test_a_tree_that_loops_is_an_error(tmp_path, capsys):
    write_run(tmp_path / "base" / "blocks" / "one")
    write_run(tmp_path / "branch" / "blocks" / "one")
    (tmp_path / "branch" / "blocks" / "again").symlink_to(tmp_path / "branch")
    assert "links back to a folder that holds it" in fails(capsys, tmp_path / "base", tmp_path / "branch")


# A run only one tree holds is a change, even when no run pairs.


def test_two_trees_whose_runs_were_all_renamed_are_a_change(tmp_path, capsys):
    write_run(tmp_path / "base" / "blocks" / "one")
    write_run(tmp_path / "branch" / "blocks" / "one_renamed")
    code, out = run(capsys, tmp_path / "base", tmp_path / "branch")
    assert code == 1
    assert "blocks/one: only in the base" in out
    assert "blocks/one_renamed: only in the branch" in out
    assert out.splitlines()[-1] == "compared 0 runs: 0 same, 0 changed, 2 only in one tree"


def test_two_trees_without_runs_are_an_error(tmp_path, capsys):
    (tmp_path / "base" / "blocks").mkdir(parents=True)
    (tmp_path / "branch" / "blocks").mkdir(parents=True)
    assert "no run folders" in fails(capsys, tmp_path / "base", tmp_path / "branch")


# A file is compared only when a value in it was.


@pytest.mark.parametrize("observations", [{}, {"unrelated": 1}])
def test_capture_observations_that_share_no_value_are_an_error(tmp_path, capsys, observations):
    base = write_run(tmp_path / "a")
    branch = tmp_path / "bench"
    branch.mkdir()
    (branch / "observations.json").write_text(json.dumps(observations))
    assert "nothing both can compare" in fails(capsys, base, branch)


def test_capture_observations_that_share_a_value_are_compared(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = tmp_path / "bench"
    branch.mkdir()
    (branch / "observations.json").write_text(json.dumps({"end_ps": STOP}))
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "  compared observations.json\n" in out


def test_a_manifest_that_is_not_an_object_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (branch / "manifest.json").write_text("[]")
    (branch / "diagnostics.json").unlink()
    assert "manifest.json is not an object" in fails(capsys, base, branch)


# A number JSON does not allow, and a bar that is no share, are errors.


@pytest.mark.parametrize("value", ["NaN", "Infinity", "-Infinity", "1e999"])
def test_an_operating_point_that_is_not_finite_is_an_error(tmp_path, capsys, value):
    base = op_run(tmp_path / "a", {"#net.a": 1.0})
    branch = op_run(tmp_path / "b", {"#net.a": 1.0})
    (branch / "observations.json").write_text('{"op": {"#net.a": %s}}' % value)
    assert "observations.json" in fails(capsys, "--bar", "0.0001", base, branch)


def test_a_warning_value_that_is_not_finite_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    text = (branch / "diagnostics.json").read_text().replace('"peak": 0.03', '"peak": NaN')
    (branch / "diagnostics.json").write_text(text)
    assert "diagnostics.json" in fails(capsys, "--bar", "0.0001", base, branch)


def test_a_network_time_that_is_not_finite_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    (base / "traces" / "network.jsonl").write_text('{"t_ps": 12, "rtt": 1.0}\n')
    (branch / "traces" / "network.jsonl").write_text('{"t_ps": 12, "rtt": NaN}\n')
    assert "network.jsonl" in fails(capsys, base, branch)


@pytest.mark.parametrize("bar", ["nan", "inf", "-0.1"])
def test_a_bar_that_is_no_share_is_a_usage_error(tmp_path, capsys, bar):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b", vout=(0.0, 1.0, 2.5, 3.0, 3.3))
    with pytest.raises(SystemExit) as stop:
        compare_runs.main(["--bar", bar, str(base), str(branch)])
    assert stop.value.code == 2
    assert "--bar" in capsys.readouterr().err


# A VCD cut short or with a malformed scope is an error.


def test_a_vcd_cut_inside_its_dumpvars_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a", edges=())
    vcd = "$timescale 1 ps $end\n$scope module u1 $end\n$var wire 1 ! PB5 $end\n$upscope $end\n"
    branch = write_run(tmp_path / "b", vcd=vcd + "$enddefinitions $end\n#0\n$dumpvars\n0!\n")
    assert "inside $dumpvars" in fails(capsys, base, branch)
    two = write_run(tmp_path / "c", vcd=two_pins([]))
    cut = write_run(tmp_path / "d", vcd=two_pins([]).removesuffix('0"\n$end\n'))
    assert "inside $dumpvars" in fails(capsys, two, cut)


@pytest.mark.parametrize("scope", ["$scope $end", "$scope module $end"])
def test_a_scope_without_a_name_is_an_error(tmp_path, capsys, scope):
    base = write_run(tmp_path / "a")
    vcd = (base / "traces" / "logic.vcd").read_text().replace("$scope module u1 $end", scope)
    branch = write_run(tmp_path / "b", vcd=vcd)
    assert "$scope without a name" in fails(capsys, base, branch)


def test_a_vcd_that_leaves_a_scope_open_is_an_error(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    vcd = (base / "traces" / "logic.vcd").read_text().replace("$upscope $end\n", "")
    branch = write_run(tmp_path / "b", vcd=vcd)
    assert "leaves a scope open" in fails(capsys, base, branch)


# Every file the tool reads is compared.


def test_every_other_file_of_traces_is_compared_byte_for_byte(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    for name in ("extra.vcd", "extra.jsonl", "deep/frame.bin"):
        for root, text in ((base, "one"), (branch, "two")):
            (root / "traces" / name).parent.mkdir(exist_ok=True)
            (root / "traces" / name).write_text(text)
    code, out = run(capsys, base, branch)
    assert code == 1
    for name in ("extra.vcd", "extra.jsonl", "deep/frame.bin"):
        assert f"verdict  traces/{name} differs" in out


def test_a_folder_outside_traces_is_not_read(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = write_run(tmp_path / "b")
    for root, text in ((base, "one"), (branch, "two")):
        (root / "extra").mkdir()
        (root / "extra" / "data.bin").write_text(text)
    (branch / "extra" / "only.bin").write_text("three")
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert out == f"{branch}: same verdicts\n"


def test_trace_files_index_json_names_are_read_as_readings(tmp_path, capsys):
    roots = []
    for name, vout in (("a", (0.0, 1.0, 2.0, 3.0, 3.3)), ("b", (0.0, 1.0, 2.001, 3.0, 3.3))):
        root = write_run(tmp_path / name, vout=vout)
        index = json.loads((root / "traces" / "index.json").read_text())
        index["analog"]["file"] = "custom.f64"
        (root / "traces" / "index.json").write_text(json.dumps(index))
        (root / "traces" / "analog.f64").rename(root / "traces" / "custom.f64")
        roots.append(root)
    code, out = run(capsys, *roots)
    assert code == 0, out
    assert "same verdicts, 1 reading moved" in out
    assert "differs" not in out


def with_near(root, near):
    """`root`'s observations with `near` as its near readings."""
    observations = json.loads((root / "observations.json").read_text())
    observations["near"] = near
    (root / "observations.json").write_text(json.dumps(observations))
    return root


NEAR = {
    "code": "rating.supply_low",
    "limit": "supply_min",
    "ref": "#u1.pin.VCC",
    "reading": 4.2,
    "value": 4.0,
    "unit": "V",
    "share": 0.05,
    "t_ps": 1_000_000,
}


def test_a_near_flip_is_listed_and_is_no_verdict(tmp_path, capsys):
    base = with_near(write_run(tmp_path / "a"), [])
    branch = with_near(write_run(tmp_path / "b"), [NEAR])
    code, out = run(capsys, base, branch)
    assert code == 0
    assert "same verdicts" in out
    assert "  near     #u1.pin.VCC now near its supply_min limit (rating.supply_low), 4.2 V against 4" in out
    code, out = run(capsys, branch, base)
    assert code == 0
    assert "  near     #u1.pin.VCC no longer near its supply_min limit (rating.supply_low), was 4.2 V against 4" in out


def test_a_near_reading_that_moves_and_a_run_from_before_near_flip_nothing(tmp_path, capsys):
    base = with_near(write_run(tmp_path / "a"), [NEAR])
    branch = with_near(write_run(tmp_path / "b"), [dict(NEAR, reading=4.25, share=0.0625)])
    code, out = run(capsys, base, branch)
    assert code == 0
    assert "near " not in out
    old = write_run(tmp_path / "c")
    code, out = run(capsys, old, with_near(write_run(tmp_path / "d"), []))
    assert (code, out) == (0, f"{tmp_path / 'd'}: same verdicts\n")


def i2c_bus(transfer, t=1_000_000, half=5_000):
    """A logic.vcd of u1's SCL on PC5 (`!`) and SDA on PC4 (`"`), with a target's SCL (`#`)
    on the same line, all high at t = 0. With a `transfer` of `(byte, ack)` pairs, a master
    sends a START, each byte and its 9th bit, and a STOP, SDA moving a quarter period after
    each SCL fall."""
    lines = ["$timescale 1 ps $end", "$scope module u1 $end", "$var wire 1 ! PC5 $end"]
    lines += ['$var wire 1 " PC4 $end', "$upscope $end", "$scope module oled $end", "$var wire 1 # SCL $end"]
    lines += ["$upscope $end", "$enddefinitions $end", "#0", "$dumpvars", "1!", '1"', "1#", "$end"]
    levels = {"scl": 1, "sda": 1}

    def put(at, line, level):
        if levels[line] != level:
            levels[line] = level
            lines.append(f"#{at}")
            lines.extend([f"{level}!", f"{level}#"] if line == "scl" else [f'{level}"'])

    if transfer:
        put(t, "sda", 0)
        put(t + half, "scl", 0)
        t += half
        for byte, ack in transfer:
            for bit in [*((byte >> (7 - k)) & 1 for k in range(8)), ack]:
                put(t + half // 2, "sda", bit)
                put(t + half, "scl", 1)
                put(t + 2 * half, "scl", 0)
                t += 2 * half
        put(t + half // 2, "sda", 0)
        put(t + half, "scl", 1)
        put(t + 2 * half, "sda", 1)
    return "\n".join(lines) + "\n"


# A master reads two bytes from 0x3c, the first with an ACK and the second with a NACK.
READ = [(0x79, 0), (0x5A, 0), (0xA5, 1)]
READ_ROWS = [(1_080_000, "S W79+"), (1_095_000, "R5a"), (1_180_000, "A"), (1_185_000, "Ra5"), (1_270_000, "N")]
READ_ROWS += [(1_285_000, "P")]


def records(root, rows):
    """`root` with a `link.csv` holding `rows` as u1's I2C records, `(t_ps, phases)`."""
    text = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"
    text += "".join(f"{t},{t},u1,PC5,i2c,,{phases},,,PC4\n" for t, phases in rows)
    (root / "traces" / "link.csv").write_text(text)
    return root


def test_i2c_records_compare_with_the_edges_they_stand_for(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=i2c_bus(READ))
    branch = records(write_run(tmp_path / "b", vcd=i2c_bus([])), READ_ROWS)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out
    assert "i2c rows of the branch are compared with the base's edges on PC5 and PC4" in out
    code, out = run(capsys, branch, base)
    assert code == 0, out
    late = records(write_run(tmp_path / "c", vcd=i2c_bus([])), [(t + 2, phases) for t, phases in READ_ROWS])
    code, out = run(capsys, base, late)
    assert code == 1
    assert "i2c rows against the decoded edges moved by up to 2 ps" in out
    code, _ = run(capsys, "--time-ps", "2", base, late)
    assert code == 0


def test_i2c_records_that_differ_from_the_edges_are_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=i2c_bus(READ))
    rows = [(1_080_000, "S W78+"), *READ_ROWS[1:]]
    branch = records(write_run(tmp_path / "b", vcd=i2c_bus([])), rows)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "first apart at row 1, S W78+ against S W79+" in out
    short = records(write_run(tmp_path / "c", vcd=i2c_bus([])), READ_ROWS[:-1])
    code, out = run(capsys, base, short)
    assert code == 1
    assert "have 5 records, and the base's edges decode to 6, first apart at row 6, nothing against P" in out


def test_a_target_answer_that_differs_from_the_edges_is_a_verdict(tmp_path, capsys):
    # A target NACKs its address on the edges, and the records say it ACKed.
    base = write_run(tmp_path / "a", vcd=i2c_bus([(0x78, 1)]))
    nack = records(write_run(tmp_path / "b", vcd=i2c_bus([])), [(1_080_000, "S W78-"), (1_105_000, "P")])
    code, out = run(capsys, base, nack)
    assert code == 0, out
    ack = records(write_run(tmp_path / "c", vcd=i2c_bus([])), [(1_080_000, "S W78+"), (1_105_000, "P")])
    code, out = run(capsys, base, ack)
    assert code == 1
    assert "first apart at row 1, S W78+ against S W78-" in out
    # A byte the master reads is 0x5a on the edges and 0x5b in the records.
    base = write_run(tmp_path / "d", vcd=i2c_bus(READ))
    rows = [READ_ROWS[0], (1_095_000, "R5b"), *READ_ROWS[2:]]
    branch = records(write_run(tmp_path / "e", vcd=i2c_bus([])), rows)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "first apart at row 2, R5b against R5a" in out


def spi_bus(bursts, half=500):
    """A logic.vcd of u1's SCK on PB5 (`!`) and MOSI on PB3 (`"`), with two chained shift
    registers' CLK (`#`, `$`) on SCK, the head's DIN (`%`) on MOSI and the next one's DIN
    (`&`) on the head's serial out, all low at t = 0. Each burst `(t, data)` sends its bytes
    in mode 0 from `t`, MOSI set a quarter period before each SCK rise. The serial out moves
    to each bit the head shifts out, 16 bits behind."""
    lines = ["$timescale 1 ps $end", "$scope module u1 $end", "$var wire 1 ! PB5 $end"]
    lines += ['$var wire 1 " PB3 $end', "$upscope $end", "$scope module m0 $end", "$var wire 1 # CLK $end"]
    lines += ["$var wire 1 % DIN $end", "$upscope $end", "$scope module m1 $end", "$var wire 1 $ CLK $end"]
    lines += ["$var wire 1 & DIN $end", "$upscope $end", "$enddefinitions $end", "#0", "$dumpvars"]
    lines += ["0!", '0"', "0#", "0$", "0%", "0&", "$end"]
    levels = {"mosi": 0, "out": 0}
    shifted = []
    for t, data in bursts:
        for byte in data:
            for k in range(8):
                bit = (byte >> (7 - k)) & 1
                if bit != levels["mosi"]:
                    levels["mosi"] = bit
                    lines += [f"#{t + half // 2}", f'{bit}"', f"{bit}%"]
                lines += [f"#{t + half}", "1!", "1#", "1$", f"#{t + 2 * half}", "0!", "0#", "0$"]
                shifted.append(bit)
                out = shifted[-17] if len(shifted) > 16 else 0
                if out != levels["out"]:
                    levels["out"] = out
                    lines += [f"#{t + 2 * half + 25}", f"{out}&"]
                t += 2 * half
    return "\n".join(lines) + "\n"


SPI_BURSTS = [(1_000_000, b"\x01\x0f\x02\xf0"), (1_100_000, b"\x0c\x01\x0c\x01")]


def spi_records(root, bursts, half=500):
    """`root` with a `link.csv` holding `bursts` as u1's SPI records on its latch PB2, each
    ending 1 ns after its last byte."""
    text = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"
    for t, data in bursts:
        end = t + len(data) * 16 * half + 1_000
        digest = compare_runs.hashlib.sha256(data).hexdigest()[:16]
        text += f"{end},{t},u1,PB2,spi,released,,{len(data)},{digest},1\n"
    (root / "traces" / "link.csv").write_text(text)
    return root


def test_spi_records_compare_with_the_bytes_their_edges_carry(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=spi_bus(SPI_BURSTS))
    branch = spi_records(write_run(tmp_path / "b", vcd=spi_bus([])), SPI_BURSTS)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out
    assert "spi rows of the branch are compared with the base's edges on PB5 and PB3" in out
    code, out = run(capsys, branch, base)
    assert code == 0, out


def test_spi_records_whose_bytes_differ_from_the_edges_are_a_verdict(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=spi_bus(SPI_BURSTS))
    wrong = [SPI_BURSTS[0], (1_100_000, b"\x0c\x01\x0c\x00")]
    branch = spi_records(write_run(tmp_path / "b", vcd=spi_bus([])), wrong)
    code, out = run(capsys, base, branch)
    assert code == 1
    assert "spi rows row 2 holds 4 bytes" in out
    assert "the base's edges carry 32 bits there" in out


def bang_bus(bursts, half=500):
    """A logic.vcd of u1's clock on PB0 (`!`) and data on PB1 (`"`), as a sketch toggles them
    by hand, with a shift register's SRCLK (`#`) on the clock and its SER (`%`) on the data,
    all low at t = 0. Each burst `(t, bits)` sends its bits, data set a quarter period before
    each clock rise."""
    lines = ["$timescale 1 ps $end", "$scope module u1 $end", "$var wire 1 ! PB0 $end"]
    lines += ['$var wire 1 " PB1 $end', "$upscope $end", "$scope module u2 $end", "$var wire 1 # SRCLK $end"]
    lines += ["$var wire 1 % SER $end", "$upscope $end", "$enddefinitions $end", "#0", "$dumpvars"]
    lines += ["0!", '0"', "0#", "0%", "$end"]
    data = 0
    for t, bits in bursts:
        for bit in bits:
            if bit != data:
                data = bit
                lines += [f"#{t + half // 2}", f'{bit}"', f"{bit}%"]
            lines += [f"#{t + half}", "1!", "1#", f"#{t + 2 * half}", "0!", "0#"]
            t += 2 * half
    return "\n".join(lines) + "\n"


def test_bit_banged_records_compare_with_the_bits_their_edges_carry(tmp_path, capsys):
    # Three bits, then a whole byte, on two port pins that are not the SPI master's.
    bits = [1, 0, 1] + [0, 1, 1, 0, 1, 0, 0, 1]
    start = 1_000_000
    base = write_run(tmp_path / "a", vcd=bang_bus([(start, bits)]))
    branch = write_run(tmp_path / "b", vcd=bang_bus([]))
    digest = compare_runs.hashlib.sha256(b"\x69").hexdigest()[:16]
    end = start + len(bits) * 1_000 + 1_000
    row = f"{end},{start},u1,PB0,spi,held,3/1:5,1,{digest},1\n"
    header = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"
    (branch / "traces" / "link.csv").write_text(header + row)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "spi rows of the branch are compared with the base's edges on PB0 and PB1" in out
    wrong = branch.parent / "c"
    write_run(wrong, vcd=bang_bus([]))
    (wrong / "traces" / "link.csv").write_text(header + row.replace("3/1:5", "3/1:4"))
    code, out = run(capsys, base, wrong)
    assert code == 1
    assert "holds phase 3/1:4 and 1 bytes" in out


def held_bus(bursts, half=500):
    """`spi_bus`'s pins as a run that holds `bursts` as records leaves them: `SCK` still, and
    `MOSI` and the head's `DIN` at each byte's last bit from the byte's end."""
    lines = spi_bus([]).splitlines()
    mosi = 0
    for t, data in bursts:
        for byte in data:
            t += 16 * half
            if byte & 1 != mosi:
                mosi = byte & 1
                lines += [f"#{t}", f'{mosi}"', f"{mosi}%"]
    return "\n".join(lines) + "\n"


def test_spi_records_compare_where_mosi_shows_each_bytes_last_bit(tmp_path, capsys):
    base = write_run(tmp_path / "a", vcd=spi_bus(SPI_BURSTS))
    branch = spi_records(write_run(tmp_path / "b", vcd=held_bus(SPI_BURSTS)), SPI_BURSTS)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out


def test_spi_records_on_two_latch_pins_each_read_the_untouched_edges(tmp_path, capsys):
    # Two chains share `SCK` and `MOSI`, one latched by PB1 and one by PB2. The second burst
    # starts with `MOSI` high, which the first burst left there.
    bursts = [(1_000_000, b"\x01\xff", "PB1"), (1_100_000, b"\xff\x01", "PB2")]
    sent = [(t, data) for t, data, _ in bursts]
    base = write_run(tmp_path / "a", vcd=spi_bus(sent))
    branch = write_run(tmp_path / "b", vcd=held_bus(sent))
    text = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"
    for t, data, pin in bursts:
        digest = compare_runs.hashlib.sha256(data).hexdigest()[:16]
        text += f"{t + len(data) * 16 * 500 + 1_000},{t},u1,{pin},spi,released,,{len(data)},{digest},1\n"
    (branch / "traces" / "link.csv").write_text(text)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "pin=PB1 spi rows of the branch" in out
    assert "pin=PB2 spi rows of the branch" in out


def with_latch(vcd, edges):
    """`vcd` with u1's latch PB2 (`'`), high at t = 0 and then at each of `edges`, `(t, level)`."""
    vcd = vcd.replace('$var wire 1 " PB3 $end', "$var wire 1 \" PB3 $end\n$var wire 1 ' PB2 $end")
    vcd = vcd.replace("0&\n$end", "0&\n1'\n$end")
    split = vcd.index("$end\n", vcd.index("$dumpvars")) + len("$end\n")
    times, t = {}, 0
    for line in vcd[split:].split():
        if line[0] == "#" and line[1:].isdigit():
            t = int(line[1:])
        else:
            times.setdefault(t, []).append(line)
    for t, level in edges:
        times.setdefault(t, []).append(f"{level}'")
    return vcd[:split] + "".join(f"#{t}\n" + "".join(f"{c}\n" for c in times[t]) for t in sorted(times))


def test_spi_records_leave_out_a_burst_still_under_way_at_the_end(tmp_path, capsys):
    # The base's edges carry a third burst that starts after PB2 falls at 1.2 us. The run
    # ends with PB2 low, before the burst ends, so the branch has no row for it.
    tail = (1_200_000, b"\xa5")
    latch = [(1_199_000, "0")]
    base = write_run(tmp_path / "a", vcd=with_latch(spi_bus([*SPI_BURSTS, tail]), latch))
    branch = spi_records(write_run(tmp_path / "b", vcd=with_latch(held_bus(SPI_BURSTS), latch)), SPI_BURSTS)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "leave out the burst under way at the end, from PB2 low at 1199000 ps" in out
    # A burst that ended, PB2 high again, has a row to show for it.
    latch = [(1_199_000, "0"), (1_300_000, "1")]
    base = write_run(tmp_path / "c", vcd=with_latch(spi_bus([*SPI_BURSTS, tail]), latch))
    branch = spi_records(write_run(tmp_path / "d", vcd=with_latch(held_bus(SPI_BURSTS), latch)), SPI_BURSTS)
    code, out = run(capsys, base, branch)
    assert code == 1, out


def test_spi_records_split_mid_byte_with_the_cs_held_compare_with_their_edges(tmp_path, capsys):
    # PB2 falls, MOSI rises for the first bit, and the run halts before that bit and after
    # the third, as when the firmware moves another pin there, so 0xa5 is two rows. The
    # branch shows MOSI at the first halt. The base's edges carry the clock's fall between
    # the rows.
    latch = [(999_000, "0"), (1_100_000, "1")]
    base = write_run(tmp_path / "a", vcd=with_latch(spi_bus([(1_000_000, b"\xa5")]), latch))
    shown = spi_bus([]) + '#1000400\n1"\n1%\n'
    empty = compare_runs.hashlib.sha256(b"").hexdigest()[:16]
    header = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"

    def branch(name, rows):
        root = write_run(tmp_path / name, vcd=with_latch(shown, latch))
        text = "".join(f"{end},{start},u1,PB2,spi,{cs},{phases},0,{empty},1\n" for start, end, cs, phases in rows)
        (root / "traces" / "link.csv").write_text(header + text)
        return root

    split = branch("b", [(1_000_500, 1_002_700, "held", "3/1:5"), (1_003_500, 1_009_000, "released", "5/1:05")])
    code, out = run(capsys, base, split)
    assert code == 0, out
    assert "same verdicts" in out
    # The second row leaves out the fourth bit, which the base's edges carry between the rows.
    short = branch("c", [(1_000_500, 1_002_700, "held", "3/1:5"), (1_004_500, 1_009_000, "released", "4/1:5")])
    code, out = run(capsys, base, short)
    assert code == 1
    assert "have no row for the 1 bits the base's edges carry" in out


def with_changes(vcd, changes):
    """`vcd` with each of `changes`, `(t, value-and-code)` such as `(998_000, "0!")`, merged
    into its time order."""
    split = vcd.index("$end\n", vcd.index("$dumpvars")) + len("$end\n")
    times, t = {}, 0
    for line in vcd[split:].split():
        if line[0] == "#" and line[1:].isdigit():
            t = int(line[1:])
        else:
            times.setdefault(t, []).append(line)
    for t, change in changes:
        times.setdefault(t, []).append(change)
    return vcd[:split] + "".join(f"#{t}\n" + "".join(f"{c}\n" for c in times[t]) for t in sorted(times))


def test_spi_records_split_by_a_row_on_the_clock_compare_with_their_edges(tmp_path, capsys):
    # As above, but the fourth bit is a row of its own whose `pin` is the clock, as when a
    # released clock is driven again inside a burst. The gap between PB2's rows holds that
    # row, so its bit is no bit without a row.
    latch = [(999_000, "0"), (1_100_000, "1")]
    base = write_run(tmp_path / "a", vcd=with_latch(spi_bus([(1_000_000, b"\xa5")]), latch))
    branch = write_run(tmp_path / "b", vcd=with_latch(spi_bus([]) + '#1000400\n1"\n1%\n', latch))
    empty = compare_runs.hashlib.sha256(b"").hexdigest()[:16]
    rows = [
        (1_000_500, 1_002_700, "PB2", "held", "3/1:5"),
        (1_003_400, 1_003_600, "PB5", "held", "1/1:0"),
        (1_004_400, 1_009_000, "PB2", "released", "4/1:5"),
    ]
    text = "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n"
    text += "".join(f"{end},{start},u1,{pin},spi,{cs},{phases},0,{empty},1\n" for start, end, pin, cs, phases in rows)
    (branch / "traces" / "link.csv").write_text(text)
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out


def test_a_clock_move_the_records_show_at_the_latch_fall_compares_with_the_edges(tmp_path, capsys):
    # The clock idles high from 0.9 us. The core lowers it at 0.998 us, before PB2 falls,
    # and the run that holds the records shows that fall at the halt PB2's fall lands at.
    data = b"\xa5"
    latch = [(999_000, "0"), (1_100_000, "1")]
    level = lambda t, v: [(t, v + "!"), (t, v + "#"), (t, v + "$")]  # noqa: E731
    idle = level(900_000, "1")
    edges = with_changes(spi_bus([(1_000_000, data)]), idle + level(998_000, "0"))
    base = write_run(tmp_path / "a", vcd=with_latch(edges, latch))
    shown = with_changes(held_bus([(1_000_000, data)]), idle + level(999_000, "0"))
    branch = spi_records(write_run(tmp_path / "b", vcd=with_latch(shown, latch)), [(1_000_000, data)])
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out
    # A clock rise there is a bit, and still one the records lack.
    rise = level(990_000, "0") + level(994_000, "1") + level(998_000, "0")
    early = with_changes(spi_bus([(1_000_000, data)]), idle + rise)
    base = write_run(tmp_path / "c", vcd=with_latch(early, latch))
    code, out = run(capsys, base, branch)
    assert code == 1, out
    assert "have no row for the 1 bits the base's edges carry" in out


def test_spi_records_both_runs_hold_compare_as_rows_beside_the_bit_banged_ones(tmp_path, capsys):
    # The firmware bit-bangs one burst on PB2's chain and sends the next on the SPI master,
    # whose records both runs hold.
    bang, master = (1_000_000, b"\x01\x0f"), (1_100_000, b"\x0c\x01")
    base = spi_records(write_run(tmp_path / "a", vcd=spi_bus([bang])), [master])
    branch = spi_records(write_run(tmp_path / "b", vcd=held_bus([bang])), [bang, master])
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "same verdicts" in out
    assert "spi rows of the branch are compared with the base's edges on PB5 and PB3" in out
    other = spi_records(write_run(tmp_path / "c", vcd=held_bus([bang])), [bang, (1_100_000, b"\x0c\x02")])
    code, out = run(capsys, base, other)
    assert code == 1


def test_held_only_matches_rows_by_what_they_carry(tmp_path):
    def rows(*hashes):
        return [{"cs": "released", "phases": "", "bytes": "2", "hash": h, "t_ps": k} for k, h in enumerate(hashes)]

    mine = rows("a", "b", "c", "d")
    assert compare_runs.held_only(mine, []) == mine
    assert compare_runs.held_only(mine, rows("a", "b", "c", "d")) == []
    assert [row["hash"] for row in compare_runs.held_only(mine, rows("b", "d"))] == ["a", "c"]
    assert [row["hash"] for row in compare_runs.held_only(mine, rows("a", "x", "d"))] == ["b", "c"]


def test_a_link_csv_with_no_row_is_no_change(tmp_path, capsys):
    base = write_run(tmp_path / "a")
    branch = spi_records(write_run(tmp_path / "b"), [])
    code, out = run(capsys, base, branch)
    assert code == 0, out
    assert "link.csv" not in out
