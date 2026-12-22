# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Render a TFT controller from a replay netlist, apart from the engine.

    uv run packages/engine/scripts/render_tft.py NETLIST [--part NAME] [--out DIR]
    uv run packages/engine/scripts/render_tft.py NETLIST --check RUN_DIR [--part NAME]

NETLIST is a netlist such as `packages/engine/tests/circuits/st7789-adafruit/netlist.json`: one
`st7789` part, `lcd1` by default, on one `spi_replay`, with each of its `VCC`, `DC` and `RST`
nets on a voltage source, a value or `steps`, or `RST` on the `VCC` net. The script plays the
replay's events and the sources' changes into one controller and never reads a run's files to do
so. `--out` writes `display.csv`, the rows the run must write, `display-<part>.rgb565`, the frame
memory it must end with, and `diagnostics.json`, the warnings it must give.

`--check` compares RUN_DIR with them. `traces/display.csv` must hold the expected rows in order,
`t_ps` included. `traces/display-<part>.rgb565` must equal the expected frame memory byte for
byte, and `traces/display-<part>.png` must decode to the expected glass pixel for pixel.
`observations.json`'s `displays` entry must name that file and its SHA-256, and its size, flags,
settings and stored register count must equal the controller's. `diagnostics.json` must hold the
expected warnings and no other, each a `chip.protocol` on the part with
its rule, or a `chip.unmodeled_feature` with its feature, and its first
time. The check fails when the expected rows are none, and when the expected frame memory is
blank.

The controller covers three chips, each from its own sheet. An `st7789` is an ST7789V v1.6 with
frame memory 240 by 320. An `ili9341` is an ILI9341 V1.11 with the same 240 by 320. A `gc9a01`
is a GC9A01A rev 1.0 with frame memory 240 by 240. On every chip a completed pixel increments
the column counter and leaves the page counter. Past the end column the column returns to its
start and the page increments. Past the end page both return to their starts. That is the
ST7789V 8.12 table, where 8.12's prose and 9.1.33 step the page first. It is the ILI9341
section 9.3 counter table for every MADCTL B7, B6 and B5 setting, where 8.2.24 and 8.2.34 step
the page first when B5 is set. It is the GC9A01A section 5.2 counter table, where 6.2.23 steps
the page first when B5 is set. The script follows those tables.

The shared behavior below is the ST7789V sheet, and a row below names where its chip differs.

- The frame memory is two bytes a pixel, 240 by 320 on an `st7789` and an `ili9341`, and 240 by
  240 on a `gc9a01`. The glass shows the window the part's `glass` places, the whole frame
  memory without one. A `gc9a01` glass is the circle of that square's diameter about its centre.
  A round glass whose width and height differ is refused.
- The controller runs while `VCC` is at least 1.65 V over `GND` (7.2). Power-on is a hardware
  reset, and power loss clears the frame memory. `RST` low resets the registers and drops the
  open command, and its waits start when it goes high. A transaction while `RST` is low or the
  supply is under 1.65 V does nothing.
- Each byte is a command while `DC` is low and a parameter or pixel byte while it is high, at the
  level `DC` has when the transaction ends. A phase streams its bits most significant first. A
  transaction with a phase or data on more than one lane, or with phase bits that are not whole
  bytes, does nothing and breaks rule `bus`.
- A command closes the open one. A register command runs once its last parameter comes. One the
  next command cuts short breaks rule `command` and, when it took any, runs with them and its old
  values for the rest (8.5).
- `SWRESET` resets the registers but keeps MADCTL and COLMOD (9.1.28, 9.1.32), and the window is
  the whole frame memory as MV lays it out. A hardware reset also sets MADCTL to 0 and COLMOD
  to 06h (9.1.7). LCMCTRL goes to 2Ch on either.
- A command within 5 ms of a reset ending, of `SWRESET`, `SLPIN` or `SLPOUT`, an `SLPOUT` within
  120 ms of a reset ending or of `SWRESET` in sleep, and an `SLPIN` or `SWRESET` within 120 ms
  of `SLPOUT`, break rule `timing` and still run (9.1.2, 9.1.11, 9.1.12). The glass leaves its sleep picture
  5 ms after `SLPOUT`, and no sooner than 120 ms after the reset ended.
- `CASET` and `RASET` take a start and an end, both ends included, big-endian. A start past its
  end breaks rule `command` and keeps the window. An end past the frame memory is kept, and the
  pixels that land past it break rule `command`.
- `RAMWR` starts at the window's corner and `RAMWRC` goes on from the last pixel, while COLMOD's
  low three bits are 5. Otherwise they use feature `pixel_format`, which is not modelled, and
  their bytes do nothing.
  The column counter steps first on every chip, as the tables named above have it, and the wrap
  is those tables' wrap. MV exchanges column and row, then MX mirrors the frame memory column
  and MY its row (ST7789V Figure 33). Each of LCMCTRL's XMY, XBGR, XMX and XMV that differs from
  2Ch flips that MADCTL bit (9.2.10). ILI9341 8.2.34 marks `RAMWRC` unavailable in Sleep In, so
  those bytes are not written and the script breaks rule `command`. ST7789V 9.1.33 and GC9A01A
  6.2.23 mark it available, and those chips write.
- A pixel write that took bytes since its last row makes one at each release of chip select and
  when it closes, with its window and the first 16 hex digits of the SHA-256 of those bytes.
- A read command uses feature `read`, which is not modelled. `VSCRSADD` uses feature `scroll`
  when its start differs from `VSCRDEF`'s top fixed area. `PTLON`, `IDMON`, a MADCTL with ML or
  MH set and an LCMCTRL that flips XGS use feature `panel_mode`. A command the model does not run
  is stored, and a reset forgets them.
- The glass is lit when the display is on, the controller is awake and `RST` is high. Each pixel
  is RGB565, each channel widened by repeating its top bits. The effective BGR bit swaps red
  and blue, and INVON, flipped by LCMCTRL's XINV, inverts each channel. A dark glass is black.
- A transaction or input breaks at most one rule and uses at most one feature that is not
  modelled, its first of each, and each keeps its first time.
"""

import argparse
import csv
import hashlib
import io
import json
import struct
import sys
import zlib
from pathlib import Path
from typing import NamedTuple

MS = 1_000_000_000
BUSY = 5 * MS
SETTLE = 120 * MS
VDDI_MIN = 1.65
HEADER = ["t_ps", "part", "x0", "y0", "x1", "y1", "bytes", "hash"]
MY, MX, MV, BGR = 0x80, 0x40, 0x20, 0x08
ML, MH = 0x10, 0x04
FLIPS = [(0x40, MY), (0x20, BGR), (0x08, MX), (0x02, MV)]
XINV, XGS = 0x10, 0x01


class Table(NamedTuple):
    width: int
    height: int
    colmod: int
    lcmctrl: int | None
    reads: frozenset
    nop: bool
    swreset: bool
    swreset_settle_awake: bool
    round: bool
    reset_command: int
    reset_sleep_out: int
    power_on_x1: int | None


_ST7789_READS = frozenset(
    [0x04, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x2E, 0x3E, 0x45, 0x52, 0x54, 0x56, 0x5F, 0x68, 0xDA, 0xDB, 0xDC]
)
_ILI9341_READS = frozenset(
    [0x04, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x2E, 0x3E, 0x45, 0x52, 0x54, 0x56, 0x5F, 0xDA, 0xDB, 0xDC]
)
_GC9A01_READS = frozenset([0x04, 0x09, 0x45, 0xDA, 0xDB, 0xDC])

TABLES = {
    "st7789": Table(240, 320, 0x06, 0x2C, _ST7789_READS, True, True, False, False, BUSY, SETTLE, None),
    # ILI9341 V1.11: COLMOD 66h (8.2.33), column counter first (9.3), reset waits (15.4 note 7).
    "ili9341": Table(240, 320, 0x66, None, _ILI9341_READS, True, True, True, False, BUSY, SETTLE, None),
    # GC9A01A rev 1.0: 240 by 240 (5.3.1), no 00h or 01h (6.1), column end 013Fh at power-on (6.2.11),
    # no reset wait (6.2.3 and 6.2.4 name the sleep commands only), round glass of that square.
    "gc9a01": Table(240, 240, 0x66, None, _GC9A01_READS, False, False, False, True, 0, 0, 0x013F),
}


def effective(madctl, lcmctrl, reset):
    for flip, bit in FLIPS:
        if (lcmctrl ^ reset) & flip:
            madctl ^= bit
    return madctl


class Registers:
    def __init__(self, table, madctl, colmod, power_on=False):
        mv = madctl & MV
        self.sleep = True
        self.display_on = False
        self.inverted = False
        self.madctl = madctl
        self.colmod = colmod
        self.lcmctrl = 0 if table.lcmctrl is None else table.lcmctrl
        x1 = (table.height if mv else table.width) - 1
        y1 = (table.width if mv else table.height) - 1
        if power_on and table.power_on_x1 is not None and not mv:
            x1 = table.power_on_x1
        self.window = [0, 0, x1, y1]
        self.cursor = (0, 0)
        self.tfa = 0
        self.vsp = 0
        self.stored = set()


class Controller:
    def __init__(self, table, glass):
        if table.round and glass["width"] != glass["height"]:
            raise ValueError(
                f"glass is {glass['width']} by {glass['height']}. A round glass is a circle about its centre, "
                "so its width and height are equal"
            )
        self.table = table
        self.glass = glass
        self.frame = bytearray(table.width * table.height * 2)
        self.powered = False
        self.rst_low = False
        self.dc = False
        self.regs = Registers(table, 0, table.colmod, power_on=True)
        self.open = None
        self.after_reset(0)
        self.awake = False
        self.rows = []
        self.broken = {}
        self.first = None
        self.first_feature = None

    def after_reset(self, at):
        self.command_at = at + self.table.reset_command
        self.sleep_out_at = at + self.table.reset_sleep_out
        self.sleep_in_at = 0
        self.wake = None

    def hardware_reset(self, power_on=False):
        self.regs = Registers(self.table, 0, self.table.colmod, power_on)
        self.open = None
        self.awake = False

    def broke(self, rule):
        if self.first is None:
            self.first = rule

    def unmodeled(self, feature):
        if self.first_feature is None:
            self.first_feature = feature

    def settle(self, at):
        """Ends the call at `at`: its first rule, if any, keeps its first time."""
        if self.first is not None:
            self.broken.setdefault(self.first, at)
        if self.first_feature is not None:
            self.broken.setdefault(self.first_feature, at)
        self.first = None
        self.first_feature = None

    def reach(self, at):
        if self.wake is not None and self.wake <= at:
            self.awake = True
            self.wake = None

    def input(self, at, vcc, dc, rst):
        powered = vcc > VDDI_MIN - 1e-6
        if powered != self.powered:
            if self.powered:
                self.frame = bytearray(len(self.frame))
            self.powered = powered
            self.hardware_reset(power_on=True)
            self.rst_low = False
            self.after_reset(at)
        if not powered:
            return
        self.dc = dc
        if not rst and not self.rst_low:
            self.hardware_reset()
            self.wake = None
        if rst and self.rst_low:
            self.after_reset(at)
        self.rst_low = not rst

    def transaction(self, at, event):
        if not self.powered or self.rst_low:
            return
        phases = event["phases"]
        bits = sum(phase["bits"] for phase in phases)
        one_lane = all(phase["lanes"] == 1 for phase in phases) and (not event["bytes"] or event["lanes"] == 1)
        if not one_lane or bits % 8:
            self.broke("bus")
        else:
            word = 0
            for phase in phases:
                word = word << phase["bits"] | phase["value"]
            stream = list(word.to_bytes(bits // 8, "big")) + list(event["bytes"])
            if self.dc:
                self.feed(at, stream)
            else:
                for command in stream:
                    self.command(at, command)
        if event["cs"] == "released":
            self.pause(at)
        self.settle(at)

    def command(self, at, command):
        table, regs = self.table, self.regs
        self.close(at)
        if at < self.command_at:
            self.broke("timing")
        self.open = None
        if command == 0x01 and table.swreset:
            if not regs.sleep and at < self.sleep_in_at:
                self.broke("timing")
            hold = (not regs.sleep) if table.swreset_settle_awake else regs.sleep
            if hold:
                self.sleep_out_at = at + SETTLE
            self.regs = Registers(table, regs.madctl, regs.colmod)
            self.command_at = at + BUSY
            self.wake = None
            self.awake = False
        elif command == 0x10:
            if not regs.sleep:
                if at < self.sleep_in_at:
                    self.broke("timing")
                regs.sleep = True
                self.command_at = at + BUSY
                self.wake = None
                self.awake = False
        elif command == 0x11:
            if regs.sleep:
                if at < self.sleep_out_at:
                    self.broke("timing")
                regs.sleep = False
                self.command_at = at + BUSY
                self.sleep_in_at = at + SETTLE
                self.wake = max(self.command_at, self.sleep_out_at)
        elif command in (0x20, 0x21):
            regs.inverted = command == 0x21
        elif command in (0x28, 0x29):
            regs.display_on = command == 0x29
        elif command in (0x2A, 0x2B):
            x0, y0, x1, y1 = regs.window
            start, end = (x0, x1) if command == 0x2A else (y0, y1)
            self.register(command, list(start.to_bytes(2, "big") + end.to_bytes(2, "big")))
        elif command in (0x36, 0x3A) or (command == 0xC0 and table.lcmctrl is not None):
            value = {0x36: regs.madctl, 0x3A: regs.colmod, 0xC0: regs.lcmctrl}[command]
            self.register(command, [value])
        elif command == 0x33:
            regs.stored.add(command)
            self.register(command, list(regs.tfa.to_bytes(2, "big")) + [0] * 4)
        elif command == 0x37:
            regs.stored.add(command)
            self.register(command, list(regs.vsp.to_bytes(2, "big")))
        elif command in (0x2C, 0x3C):
            if regs.colmod & 0x07 != 0x05:
                self.unmodeled("pixel_format")
                self.open = {"kind": "skip"}
                return
            # ILI9341 V1.11 8.2.34 marks 3Ch unavailable in Sleep In. The bytes are not written.
            # ST7789V 9.1.33 and GC9A01A 6.2.23 mark it available, and those chips write.
            if command == 0x3C and regs.sleep and table is TABLES["ili9341"]:
                self.broke("command")
                self.open = {"kind": "skip"}
                return
            if command == 0x2C:
                regs.cursor = (regs.window[0], regs.window[1])
            window = list(regs.window)
            self.open = {"kind": "pixels", "window": window, "madctl": self.madctl(), "data": bytearray(), "half": None}
        elif command in table.reads:
            self.unmodeled("read")
            self.open = {"kind": "skip"}
        elif command != 0x00 or not table.nop:
            if command in (0x12, 0x39):
                self.unmodeled("panel_mode")
            regs.stored.add(command)
            self.open = {"kind": "skip"}

    def madctl(self):
        reset = self.regs.lcmctrl if self.table.lcmctrl is None else self.table.lcmctrl
        return effective(self.regs.madctl, self.regs.lcmctrl, reset)

    def register(self, command, old):
        self.open = {"kind": "register", "command": command, "bytes": old, "taken": 0}

    def feed(self, at, data):
        write = self.open
        if write is None or write["kind"] == "skip":
            return
        if write["kind"] == "register":
            for byte in data:
                if write["taken"] == len(write["bytes"]):
                    break
                write["bytes"][write["taken"]] = byte
                write["taken"] += 1
            if write["taken"] == len(write["bytes"]):
                self.open = None
                self.run(at, write["command"], write["bytes"])
            return
        write["data"] += bytes(data)
        for byte in data:
            if write["half"] is None:
                write["half"] = byte
                continue
            spot = self.place(write["madctl"], *self.regs.cursor)
            if spot is None:
                self.broke("command")
            else:
                x, y = spot
                at_byte = (y * self.table.width + x) * 2
                self.frame[at_byte : at_byte + 2] = bytes([write["half"], byte])
            write["half"] = None
            self.regs.cursor = step_column_counter(write["window"], *self.regs.cursor)

    def place(self, madctl, column, row):
        x, y = (row, column) if madctl & MV else (column, row)
        if x >= self.table.width or y >= self.table.height:
            return None
        if madctl & MX:
            x = self.table.width - 1 - x
        if madctl & MY:
            y = self.table.height - 1 - y
        return x, y

    def row(self, at, write):
        digest = hashlib.sha256(write["data"]).hexdigest()[:16]
        self.rows.append([at, *write["window"], len(write["data"]), digest])
        write["data"] = bytearray()

    def pause(self, at):
        write = self.open
        if write is not None and write["kind"] == "pixels" and write["data"]:
            self.row(at, write)

    def close(self, at):
        write, self.open = self.open, None
        if write is None:
            return
        if write["kind"] == "register":
            self.broke("command")
            if write["taken"]:
                self.run(at, write["command"], write["bytes"])
        elif write["kind"] == "pixels" and write["data"]:
            self.row(at, write)

    def run(self, at, command, data):
        regs = self.regs
        if command in (0x2A, 0x2B):
            start, end = data[0] << 8 | data[1], data[2] << 8 | data[3]
            if start > end:
                self.broke("command")
                return
            k = 0 if command == 0x2A else 1
            regs.window[k], regs.window[k + 2] = start, end
        elif command == 0x36:
            regs.madctl = data[0]
            if data[0] & (ML | MH):
                self.unmodeled("panel_mode")
        elif command == 0x3A:
            regs.colmod = data[0]
        elif command == 0xC0:
            regs.lcmctrl = data[0]
            reset = 0 if self.table.lcmctrl is None else self.table.lcmctrl
            if (data[0] ^ reset) & XGS:
                self.unmodeled("panel_mode")
        elif command == 0x33:
            regs.tfa = data[0] << 8 | data[1]
        elif command == 0x37:
            regs.vsp = data[0] << 8 | data[1]
            if regs.vsp != regs.tfa:
                self.unmodeled("scroll")

    def state(self):
        regs = self.regs
        return {
            "flags": {
                "display_on": self.powered and regs.display_on,
                "inverted": regs.inverted,
                "reset": self.rst_low,
                "sleep": not self.awake,
            },
            "madctl": regs.madctl,
            "colmod": regs.colmod,
            "lcmctrl": regs.lcmctrl,
            "glass_x": self.glass["x"],
            "glass_y": self.glass["y"],
            "registers": len(regs.stored),
        }

    def shown(self):
        """The glass as red, green, blue and alpha bytes, rows top to bottom."""
        state = self.state()
        flags = state["flags"]
        lit = flags["display_on"] and not flags["sleep"] and not flags["reset"]
        bgr = self.madctl() & BGR
        reset = self.regs.lcmctrl if self.table.lcmctrl is None else self.table.lcmctrl
        inverted = flags["inverted"] != bool((self.regs.lcmctrl ^ reset) & XINV)
        out = bytearray()
        side = self.glass["width"]
        for y in range(self.glass["height"]):
            for x in range(self.glass["width"]):
                if self.table.round:
                    dx = 2 * x + 1 - side
                    dy = 2 * y + 1 - side
                    if dx * dx + dy * dy > side * side:
                        out += bytes(4)
                        continue
                if not lit:
                    out += bytes([0, 0, 0, 255])
                    continue
                at = ((self.glass["y"] + y) * self.table.width + self.glass["x"] + x) * 2
                pixel = self.frame[at] << 8 | self.frame[at + 1]
                r, g, b = pixel >> 11, pixel >> 5 & 0x3F, pixel & 0x1F
                rgb = [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
                if bgr:
                    rgb.reverse()
                if inverted:
                    rgb = [255 - c for c in rgb]
                out += bytes([*rgb, 255])
        return bytes(out)


def step_column_counter(window, column, row):
    """One completed pixel, from the counter tables.

    ST7789V v1.6 section 8.12, ILI9341 V1.11 section 9.3 and GC9A01A rev 1.0 section 5.2 each
    say a completed pixel increments the column counter and leaves the page counter. When the
    column is past the end column, the column returns to its start and the page increments.
    When the page is past the end page, both return to their starts. ILI9341 9.3 gives that
    for every MADCTL B7, B6 and B5 setting. The prose of ST7789V 8.12 and 9.1.33, of ILI9341
    8.2.24 and 8.2.34, and of GC9A01A 6.2.23 steps the page first instead.
    """
    x0, y0, x1, y1 = window
    column += 1
    if column > x1:
        column = x0
        row += 1
        if row > y1:
            row = y0
    return column, row


def level(source):
    """The changes of a voltage source's level: its first, at 0, then each event's."""
    voltage = source["voltage"]
    if "kind" not in voltage:
        return [(0, voltage["value"])]
    assert voltage["kind"] == "steps", voltage["kind"]
    return [(0, voltage["initial"]["value"])] + [(e["t_ps"], e["level"]["value"]) for e in voltage["events"]]


def cycles(event):
    def over(bits, lanes):
        return -(-bits // lanes)

    return sum(over(p["bits"], p["lanes"]) for p in event["phases"]) + over(8 * len(event["bytes"]), event["lanes"])


class Rendered(NamedTuple):
    rows: list
    frame: bytes
    glass: bytes
    size: tuple
    state: dict
    broken: dict


def render(netlist, part):
    """Plays `netlist` into its `part` controller to the run's stop."""
    parts = {p["name"]: p for p in netlist["parts"]}
    panel = parts[part]
    table = TABLES[panel["kind"]]
    glass = panel.get("glass") or {"x": 0, "y": 0, "width": table.width, "height": table.height}
    if table.round and glass["width"] != glass["height"]:
        raise ValueError(
            f"{part} glass is {glass['width']} by {glass['height']}. A round glass is a circle about its centre, "
            "so its width and height are equal"
        )
    pins = panel["pins"]
    sources = {p["pins"]["p"]: p for p in netlist["parts"] if p["kind"] == "voltage_source"}
    assert all(p["pins"]["n"] == netlist["ground"] for p in sources.values())
    assert pins["GND"] == netlist["ground"]
    nets = {pin: level(sources[pins[pin]]) for pin in ("VCC", "DC", "RST")}
    replay = next(p for p in netlist["parts"] if p["kind"] == "spi_replay")
    assert (replay["pins"]["CS"], replay["pins"]["SCLK"], replay["pins"]["D0"]) == (
        pins["CS"],
        pins["SCLK"],
        pins["DIN"],
    )
    clock = replay["clock_hz"]["value"]
    stop = netlist["analysis"]["transient"]["stop_ps"]

    changes = sorted({t for changes in nets.values() for t, _ in changes})
    ends = [(event["t_ps"] + cycles(event) * 10**12 // clock, event) for event in replay["events"]]
    assert not {t for t, _ in ends} & set(changes), "a transaction ends on a source change"
    assert all(p["lanes"] == 1 for _, e in ends for p in e["phases"]) and all(e["lanes"] == 1 for _, e in ends)

    def at(pin, t):
        return [value for when, value in nets[pin] if when <= t][-1]

    timeline = [(t, 0, None) for t in changes if t <= stop] + [(t, 1, e) for t, e in ends if t <= stop]
    controller = Controller(table, glass)
    for t, kind, event in sorted(timeline, key=lambda item: (item[0], item[1])):
        assert controller.wake != t, "an event lands on the glass's wake"
        controller.reach(t)
        if kind == 0:
            vcc = at("VCC", t)
            controller.input(t, vcc, at("DC", t) > vcc / 2, at("RST", t) > vcc / 2)
            controller.settle(t)
        else:
            controller.transaction(t, event)
    controller.reach(stop)
    size = (glass["width"], glass["height"])
    return Rendered(
        controller.rows, bytes(controller.frame), controller.shown(), size, controller.state(), controller.broken
    )


def expected_csv(part, rows):
    text = io.StringIO()
    writer = csv.writer(text, lineterminator="\n")
    writer.writerow(HEADER)
    for at, *rest in rows:
        writer.writerow([at, part, *rest])
    return text.getvalue()


# What a controller has and the model does not run. Any other name is a rule the host broke.
UNMODELED = {"pixel_format", "read", "scroll", "panel_mode"}


def warned(diagnostic):
    """The rule or feature a warning names."""
    data = diagnostic.get("data", {})
    return data.get("feature") if diagnostic["code"] == "chip.unmodeled_feature" else data.get("rule")


def expected_diagnostics(part, broken):
    return sorted(
        (
            {
                "code": "chip.unmodeled_feature" if rule in UNMODELED else "chip.protocol",
                "refs": [f"#{part}"],
                "t_ps": at,
                "rule": rule,
            }
            for rule, at in broken.items()
        ),
        key=lambda d: (d["t_ps"], d["rule"]),
    )


def png_pixels(data):
    """The width, height and RGBA bytes of a PNG of 8-bit RGBA rows with no filter."""
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    at, chunks = 8, {}
    while at < len(data):
        (length,) = struct.unpack(">I", data[at : at + 4])
        kind = data[at + 4 : at + 8]
        chunks.setdefault(kind, b"")
        chunks[kind] += data[at + 8 : at + 8 + length]
        at += 12 + length
    width, height, depth, colour = struct.unpack(">IIBB", chunks[b"IHDR"][:10])
    assert (depth, colour) == (8, 6), "not 8-bit RGBA"
    raw = zlib.decompress(chunks[b"IDAT"])
    stride = width * 4 + 1
    assert len(raw) == stride * height
    assert all(raw[row * stride] == 0 for row in range(height)), "a row has a filter"
    pixels = b"".join(raw[row * stride + 1 : (row + 1) * stride] for row in range(height))
    return width, height, pixels


def compare(part, rendered, run_csv, run_frame, run_png, entry, diagnostics):
    problems = []
    if not rendered.rows:
        problems.append("the netlist gives no row")
    if rendered.frame == bytes(len(rendered.frame)):
        problems.append("the expected frame memory is blank")
    want = list(csv.reader(io.StringIO(expected_csv(part, rendered.rows))))
    got = list(csv.reader(io.StringIO(run_csv)))
    if got != want:
        at = next((k for k, (g, w) in enumerate(zip(got, want, strict=False)) if g != w), min(len(got), len(want)))
        have = ",".join(got[at]) if at < len(got) else "no row"
        need = ",".join(want[at]) if at < len(want) else "no row"
        problems.append(
            f"display.csv has {len(got)} lines for {len(want)} expected, and line {at} is {have}, not {need}"
        )
    if run_frame != rendered.frame:
        problems.append("the frame memory differs from the expected one")
    width, height, pixels = png_pixels(run_png)
    if (width, height) != rendered.size:
        problems.append(f"the glass is {width} by {height}, not {rendered.size[0]} by {rendered.size[1]}")
    elif pixels != rendered.glass:
        first = next(k for k in range(0, len(pixels), 4) if pixels[k : k + 4] != rendered.glass[k : k + 4]) // 4
        problems.append(f"the glass differs first at pixel ({first % width}, {first // width})")
    if entry.get("sha256") != hashlib.sha256(rendered.frame).hexdigest():
        problems.append("observations.json names another SHA-256")
    if entry.get("image") != f"traces/display-{part}.rgb565":
        problems.append("observations.json names another image file")
    if (entry.get("width"), entry.get("height")) != rendered.size:
        problems.append("observations.json names another glass size")
    for key, value in rendered.state.items():
        if entry.get(key) != value:
            problems.append(f"{key} is {entry.get(key)}, not {value}")
    got = sorted(
        ({"code": d["code"], "refs": d["refs"], "t_ps": d["t_ps"], "rule": warned(d)} for d in diagnostics),
        key=lambda d: (d["t_ps"], str(d["rule"])),
    )
    want = expected_diagnostics(part, rendered.broken)
    if got != want:
        problems.append(f"diagnostics.json holds {got}, not {want}")
    return problems


def check(netlist, part, run_dir):
    rendered = render(netlist, part)
    traces = run_dir / "traces"
    observations = json.loads((run_dir / "observations.json").read_text())
    problems = compare(
        part,
        rendered,
        (traces / "display.csv").read_text(),
        (traces / f"display-{part}.rgb565").read_bytes(),
        (traces / f"display-{part}.png").read_bytes(),
        observations.get("displays", {}).get(part, {}),
        json.loads((run_dir / "diagnostics.json").read_text()),
    )
    return rendered, problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("netlist", type=Path)
    parser.add_argument("--part", default="lcd1")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--check", type=Path, metavar="RUN_DIR")
    args = parser.parse_args()
    netlist = json.loads(args.netlist.read_text())
    rendered = render(netlist, args.part)
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "display.csv").write_text(expected_csv(args.part, rendered.rows))
        (args.out / f"display-{args.part}.rgb565").write_bytes(rendered.frame)
        diagnostics = expected_diagnostics(args.part, rendered.broken)
        (args.out / "diagnostics.json").write_text(json.dumps(diagnostics, indent=2) + "\n")
    rules = ", ".join(f"{rule} at {at} ps" for rule, at in sorted(rendered.broken.items(), key=lambda item: item[1]))
    print(f"expected: {len(rendered.rows)} rows, frame sha256 {hashlib.sha256(rendered.frame).hexdigest()}")
    print(f"expected warnings: {rules or 'none'}")
    if args.check:
        _, problems = check(netlist, args.part, args.check)
        for problem in problems:
            print(f"FAIL {problem}")
        if problems:
            sys.exit(1)
        print(f"ok: {args.check} matches on {len(rendered.rows)} rows, the frame memory, the glass and the warnings")


if __name__ == "__main__":
    main()
