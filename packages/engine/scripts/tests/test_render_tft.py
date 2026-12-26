"""What `render_tft` expects of a controller, and what its check refuses."""

import hashlib
import json
import struct
import zlib
from pathlib import Path

import pytest
from render_tft import MS, TABLES, Controller, compare, effective, expected_csv, expected_diagnostics, render

CIRCUITS = Path(__file__).resolve().parents[4] / "packages/engine/tests/circuits"
EXAMPLES = ["st7789-adafruit", "st7789-tft-espi", "st7789-faults"]
TABLE = TABLES["st7789"]
WHOLE = {"x": 0, "y": 0, "width": 240, "height": 320}
# A MADCTL bit a wrong entry flips.
BIT = 0x40


def png(width, height, pixels):
    """An 8-bit RGBA PNG of `pixels`, each row with no filter."""
    stride = width * 4
    raw = b"".join(b"\x00" + pixels[row * stride : (row + 1) * stride] for row in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


class Run:
    """The files a run that matches `rendered` holds, each one free to change."""

    def __init__(self, rendered):
        self.csv = expected_csv("lcd1", rendered.rows)
        self.frame = rendered.frame
        self.png = png(*rendered.size, rendered.glass)
        self.entry = {
            "kind": "st7789",
            "width": rendered.size[0],
            "height": rendered.size[1],
            "format": "rgb565",
            **rendered.state,
            "brightness": None,
            "image": "traces/display-lcd1.rgb565",
            "sha256": hashlib.sha256(rendered.frame).hexdigest(),
        }
        self.diagnostics = [
            {
                "code": d["code"],
                "severity": "warning",
                "refs": d["refs"],
                "t_ps": d["t_ps"],
                "data": {"feature" if d["code"] == "chip.unmodeled_feature" else "rule": d["rule"]},
            }
            for d in expected_diagnostics("lcd1", rendered.broken)
        ]

    def problems(self, rendered):
        return compare("lcd1", rendered, self.csv, self.frame, self.png, self.entry, self.diagnostics)


def example(name):
    return render(json.loads((CIRCUITS / name / "netlist.json").read_text()), "lcd1")


@pytest.mark.parametrize("name", EXAMPLES)
def test_a_run_that_matches_passes_and_one_change_fails(name) -> None:
    rendered = example(name)
    assert rendered.rows
    assert Run(rendered).problems(rendered) == []

    run = Run(rendered)
    run.csv = "\n".join(run.csv.splitlines()[:-1]) + "\n"
    assert run.problems(rendered), "a missing row fails"
    run = Run(rendered)
    first = run.csv.splitlines()[1]
    run.csv = run.csv.replace(first, str(int(first.split(",")[0]) + 1) + first[first.index(",") :])
    assert run.problems(rendered), "a row at another time fails"
    run = Run(rendered)
    run.frame = bytes([run.frame[0] ^ 1]) + run.frame[1:]
    assert run.problems(rendered), "a changed frame memory byte fails"
    run = Run(rendered)
    glass = bytearray(rendered.glass)
    glass[-2] ^= 0x80
    run.png = png(*rendered.size, bytes(glass))
    assert run.problems(rendered), "a changed glass pixel fails"
    for key, value in [("madctl", rendered.state["madctl"] ^ BIT), ("lcmctrl", 0), ("registers", 99), ("height", 1)]:
        run = Run(rendered)
        run.entry[key] = value
        assert run.problems(rendered), f"a wrong {key} fails"
    run = Run(rendered)
    run.entry["flags"] = {**rendered.state["flags"], "sleep": not rendered.state["flags"]["sleep"]}
    assert run.problems(rendered), "a wrong sleep flag fails"
    run = Run(rendered)
    run.diagnostics = run.diagnostics + [
        {"code": "chip.protocol", "refs": ["#lcd1"], "t_ps": 1, "data": {"rule": "unheard"}}
    ]
    assert run.problems(rendered), "an extra warning fails"


def test_the_faults_example_breaks_each_rule_once_and_a_moved_time_fails() -> None:
    rendered = example("st7789-faults")
    assert set(rendered.broken) == {"timing", "read", "scroll", "command", "pixel_format", "bus"}
    assert rendered.broken["timing"] < 5 * MS
    run = Run(rendered)
    run.diagnostics = [
        {**d, "t_ps": d["t_ps"] + 1} if d["data"].get("feature") == "read" else d for d in run.diagnostics
    ]
    assert run.problems(rendered), "a warning at another time fails"
    run = Run(rendered)
    run.diagnostics = run.diagnostics[1:]
    assert run.problems(rendered), "a missing warning fails"


def test_a_blank_frame_memory_or_no_row_fails() -> None:
    rendered = example("st7789-adafruit")
    blank = rendered._replace(frame=bytes(len(rendered.frame)))
    assert Run(blank).problems(blank), "a blank expected frame memory fails"
    none = rendered._replace(rows=[])
    assert Run(none).problems(none), "no expected row fails"


def powered(glass=WHOLE):
    controller = Controller(TABLE, glass)
    controller.input(0, 3.3, False, True)
    return controller


def send(controller, at, dc, data, cs="released", phases=()):
    controller.input(at - 1000, 3.3, dc, True)
    controller.reach(at)
    event = {"phases": list(phases), "lanes": 1, "bytes": list(data), "cs": cs}
    controller.transaction(at, event)


def command(controller, at, cmd, params=()):
    send(controller, at, False, [cmd], "held" if params else "released")
    if params:
        send(controller, at + 10_000_000, True, params)


def test_lcmctrl_flips_the_madctl_bits_that_differ_from_its_reset_value() -> None:
    assert effective(0x00, 0x2C, 0x2C) == 0x00
    assert effective(0x00, 0x0C, 0x2C) == 0x08, "XBGR clear flips BGR"
    assert effective(0x08, 0x0C, 0x2C) == 0x00
    assert effective(0x00, 0x2C ^ 0x40 ^ 0x08 ^ 0x02, 0x2C) == 0x80 | 0x40 | 0x20


def test_mv_exchanges_then_mx_and_my_mirror_the_frame_memory() -> None:
    controller = powered()
    assert controller.place(0x00, 3, 5) == (3, 5)
    assert controller.place(0x20, 300, 10) == (10, 300), "MV puts a column on a frame memory row"
    assert controller.place(0x60, 300, 10) == (229, 300), "MX mirrors the frame memory column after MV"
    assert controller.place(0xA0, 300, 10) == (10, 19), "MY mirrors the frame memory row after MV"
    assert controller.place(0x00, 240, 0) is None, "a column past the frame memory is dropped"


def test_the_glass_waits_for_its_wake_and_a_command_inside_5_ms_still_runs() -> None:
    controller = powered()
    command(controller, 1 * MS, 0x29)
    assert controller.broken == {"timing": 1 * MS}
    assert controller.regs.display_on, "an early command still runs"
    command(controller, 120 * MS, 0x11)
    controller.reach(124 * MS)
    assert not controller.awake
    controller.reach(125 * MS)
    assert controller.awake, "the glass leaves sleep 5 ms after SLPOUT"


def test_swreset_keeps_madctl_and_colmod_and_power_loss_clears_the_frame_memory() -> None:
    controller = powered()
    command(controller, 10 * MS, 0x36, [0x20])
    command(controller, 20 * MS, 0x3A, [0x55])
    command(controller, 30 * MS, 0x2C)
    send(controller, 31 * MS, True, [0x12, 0x34])
    assert controller.frame[:2] == bytes([0x12, 0x34])
    command(controller, 40 * MS, 0x01)
    assert (controller.regs.madctl, controller.regs.colmod) == (0x20, 0x55)
    assert controller.regs.window == [0, 0, 319, 239], "the window is the frame memory as MV lays it out"
    controller.input(50 * MS, 0.0, False, False)
    controller.input(60 * MS, 3.3, False, True)
    assert controller.frame == bytes(len(controller.frame))
    assert (controller.regs.madctl, controller.regs.colmod) == (0x00, 0x06)


def test_swreset_in_the_sleep_out_sequence_breaks_timing_and_still_resets() -> None:
    controller = powered()
    command(controller, 120 * MS, 0x11)
    command(controller, 130 * MS, 0x36, [0x40])
    command(controller, 200 * MS, 0x01)
    assert controller.broken == {"timing": 200 * MS}
    assert controller.regs.sleep and controller.regs.madctl == 0x40
    late = powered()
    command(late, 120 * MS, 0x11)
    command(late, 240 * MS, 0x01)
    assert late.broken == {}


def test_madctl_ml_or_mh_uses_panel_mode_and_moves_no_pixel() -> None:
    for bit in (0x10, 0x04):
        controller = powered()
        command(controller, 10 * MS, 0x36, [bit])
        assert controller.broken == {"panel_mode": 10 * MS + 10_000_000}
        assert controller.regs.madctl == bit
        assert controller.place(controller.madctl(), 3, 5) == (3, 5)


def test_a_cut_short_register_runs_with_what_it_took() -> None:
    controller = powered()
    command(controller, 10 * MS, 0x2A, [0x00, 0x0A])
    command(controller, 20 * MS, 0x00)
    assert controller.broken == {"command": 20 * MS}
    assert controller.regs.window[0] == 10 and controller.regs.window[2] == 239


def boot(kind):
    table = TABLES[kind]
    glass = {"x": 0, "y": 0, "width": table.width, "height": table.height}
    controller = Controller(table, glass)
    controller.input(0, 3.3, False, True)
    return controller


def awake(kind):
    controller = boot(kind)
    command(controller, 200 * MS, 0x11)
    command(controller, 210 * MS, 0x3A, [0x55])
    command(controller, 210 * MS, 0x29)
    controller.reach(210 * MS)
    return controller


def mem(frame, width, x, y):
    at = (y * width + x) * 2
    return bytes(frame[at : at + 2])


def glass_pixel(controller, x, y):
    shown = controller.shown()
    width = controller.glass["width"]
    at = (y * width + x) * 4
    return bytes(shown[at : at + 4])


def paint(controller, at, area, pixels):
    def span(cmd, start, end):
        command(controller, at, cmd, list(start.to_bytes(2, "big") + end.to_bytes(2, "big")))

    span(0x2A, area[0], area[2])
    span(0x2B, area[1], area[3])
    command(controller, at, 0x2C)
    send(controller, at, True, pixels)


def test_an_ili9341_red_pixel_matches_the_engine_cases() -> None:
    controller = awake("ili9341")
    paint(controller, 220 * MS, (10, 20, 10, 20), [0xF8, 0x00])
    assert len(controller.frame) == 240 * 320 * 2
    assert mem(controller.frame, 240, 10, 20) == bytes([0xF8, 0x00])
    assert glass_pixel(controller, 10, 20) == bytes([255, 0, 0, 255])
    command(controller, 230 * MS, 0x21)
    assert mem(controller.frame, 240, 10, 20) == bytes([0xF8, 0x00])
    assert glass_pixel(controller, 10, 20) == bytes([0, 255, 255, 255])
    assert controller.broken == {}


def test_a_gc9a01_corner_is_off_the_glass_and_the_centre_is_red() -> None:
    controller = awake("gc9a01")
    paint(controller, 220 * MS, (0, 0, 0, 0), [0xF8, 0x00])
    paint(controller, 230 * MS, (120, 120, 120, 120), [0xF8, 0x00])
    assert len(controller.frame) == 240 * 240 * 2
    assert mem(controller.frame, 240, 0, 0) == bytes([0xF8, 0x00])
    assert mem(controller.frame, 240, 120, 120) == bytes([0xF8, 0x00])
    assert glass_pixel(controller, 0, 0) == bytes(4)
    assert glass_pixel(controller, 120, 120) == bytes([255, 0, 0, 255])


def test_row_300_is_kept_on_the_ili9341_and_dropped_on_the_gc9a01() -> None:
    ili = awake("ili9341")
    paint(ili, 220 * MS, (0, 300, 0, 300), [0xF8, 0x00])
    assert mem(ili.frame, 240, 0, 300) == bytes([0xF8, 0x00])
    assert ili.broken == {}

    round_panel = awake("gc9a01")
    paint(round_panel, 220 * MS, (0, 300, 0, 300), [0xF8, 0x00])
    assert round_panel.frame == bytearray(len(round_panel.frame))
    assert set(round_panel.broken) == {"command"}


def test_madctl_28h_lands_the_3_by_2_window_as_the_column_counter_steps() -> None:
    """ILI9341 9.3 and GC9A01 5.2. Columns 10 to 12, pages 20 to 21, eight pixels, MV set."""
    pixels = [0xF8, 0x00, 0x07, 0xE0, 0x00, 0x1F, 0xFF, 0xFF, 0xF8, 0x1F, 0x07, 0xFF, 0xFF, 0xE0, 0x84, 0x10]
    landed = {
        (20, 10): bytes([0xFF, 0xE0]),
        (21, 10): bytes([0xFF, 0xFF]),
        (20, 11): bytes([0x84, 0x10]),
        (21, 11): bytes([0xF8, 0x1F]),
        (20, 12): bytes([0x00, 0x1F]),
        (21, 12): bytes([0x07, 0xFF]),
    }
    for kind in ("ili9341", "gc9a01"):
        controller = awake(kind)
        command(controller, 220 * MS, 0x36, [0x28])
        paint(controller, 220 * MS, (10, 20, 12, 21), pixels)
        for (x, y), pixel in landed.items():
            assert mem(controller.frame, 240, x, y) == pixel


def test_ili9341_ramwrc_in_sleep_does_not_write_and_the_other_rows_do() -> None:
    ili = awake("ili9341")
    command(ili, 400 * MS, 0x10)
    command(ili, 410 * MS, 0x3C)
    send(ili, 410 * MS, True, [0x00, 0x1F, 0xFF, 0xFF])
    assert ili.frame == bytearray(len(ili.frame))
    assert ili.rows == []
    assert set(ili.broken) == {"command"}
    command(ili, 420 * MS, 0x2C)
    send(ili, 420 * MS, True, [0xF8, 0x00])
    assert mem(ili.frame, 240, 0, 0) == bytes([0xF8, 0x00])
    assert set(ili.broken) == {"command"}

    for kind in ("gc9a01", "st7789"):
        controller = awake(kind)
        command(controller, 400 * MS, 0x10)
        command(controller, 410 * MS, 0x3C)
        send(controller, 410 * MS, True, [0xF8, 0x00])
        width = controller.table.width
        assert mem(controller.frame, width, 0, 0) == bytes([0xF8, 0x00])
        assert controller.broken == {}


def test_a_round_glass_whose_sides_differ_is_refused() -> None:
    with pytest.raises(ValueError, match="round glass"):
        Controller(TABLES["gc9a01"], {"x": 0, "y": 0, "width": 240, "height": 120})


def test_my_mirrors_inside_each_rows_height() -> None:
    ili = awake("ili9341")
    command(ili, 220 * MS, 0x36, [0x80])
    paint(ili, 220 * MS, (0, 0, 0, 0), [0x12, 0x34])
    assert mem(ili.frame, 240, 0, 319) == bytes([0x12, 0x34])

    round_panel = awake("gc9a01")
    command(round_panel, 220 * MS, 0x36, [0x80])
    paint(round_panel, 220 * MS, (0, 0, 0, 0), [0x12, 0x34])
    assert mem(round_panel.frame, 240, 0, 239) == bytes([0x12, 0x34])


def test_ili9341_swreset_holds_slpout_only_when_awake_and_gc9a01_stores_01h() -> None:
    asleep = boot("ili9341")
    command(asleep, 200 * MS, 0x36, [0x80])
    command(asleep, 200 * MS, 0x3A, [0x55])
    command(asleep, 200 * MS, 0x01)
    command(asleep, 210 * MS, 0x11)
    assert asleep.broken == {}
    assert (asleep.regs.madctl, asleep.regs.colmod) == (0x80, 0x55)

    awake_ili = awake("ili9341")
    command(awake_ili, 300 * MS, 0x36, [0x80])
    command(awake_ili, 400 * MS, 0x01)
    command(awake_ili, 410 * MS, 0x11)
    assert set(awake_ili.broken) == {"timing"}
    assert (awake_ili.regs.madctl, awake_ili.regs.colmod) == (0x80, 0x55)
    assert not awake_ili.regs.display_on

    round_panel = awake("gc9a01")
    command(round_panel, 300 * MS, 0x36, [0x80])
    command(round_panel, 300 * MS, 0x01)
    assert round_panel.broken == {}
    assert round_panel.regs.madctl == 0x80
    assert round_panel.regs.display_on
    assert 0x01 in round_panel.regs.stored


def test_gc9a01_powers_on_past_column_239_and_takes_a_command_at_1_ms() -> None:
    early = boot("gc9a01")
    command(early, 1 * MS, 0x36, [0x80])
    command(early, 1 * MS, 0x11)
    assert early.broken == {}
    command(early, 2 * MS, 0x3A, [0x55])
    command(early, 3 * MS, 0x29)
    assert set(early.broken) == {"timing"}
    assert early.regs.colmod == 0x55 and early.regs.display_on

    controller = boot("gc9a01")
    command(controller, 1 * MS, 0x3A, [0x55])
    pixels = [0] * (241 * 2)
    pixels[239 * 2] = 0xF8
    pixels[240 * 2] = 0x07
    pixels[240 * 2 + 1] = 0xE0
    command(controller, 1 * MS, 0x2C)
    send(controller, 1 * MS, True, pixels)
    assert mem(controller.frame, 240, 239, 0) == bytes([0xF8, 0x00])
    assert mem(controller.frame, 240, 0, 1) == bytes(2)
    assert set(controller.broken) == {"command"}
