import json
import struct

import compare_runs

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
    scale = {"1 ps": 1, "1 ns": 1000}[vcd_scale]
    vcd = [f"$timescale {vcd_scale} $end", "$scope module u1 $end", "$var wire 1 ! PB5 $end"]
    vcd += ["$upscope $end", "$enddefinitions $end", "#0", "$dumpvars", "0!", "$end"]
    for t, level in edges:
        vcd += [f"#{t // scale}", f"{level}!"]
    (traces / "logic.vcd").write_text("\n".join(vcd) + "\n")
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
    assert lines[-1] == "compared 2 runs: 1 same, 1 changed (pack/two)"


def test_a_folder_that_is_not_there_is_a_usage_error(tmp_path, capsys):
    code = compare_runs.main([str(tmp_path / "a"), str(tmp_path / "b")])
    assert code == 2
    assert "is not a folder" in capsys.readouterr().err
