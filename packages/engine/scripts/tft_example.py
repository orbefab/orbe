# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Write the `st7789` replay examples under packages/engine/tests/circuits: each one's netlist.

    uv run packages/engine/scripts/tft_example.py           write each netlist.json
    uv run packages/engine/scripts/tft_example.py --check   exit 1 unless each is what it would write

Each example puts an `st7789` on a `spi_replay` at 40 MHz, with `DC` on a `steps` source that
changes halfway through the gap before each transaction whose level differs, and `BL` on the
3.3 V rail. Only `D0` of the replay reaches `DIN`, and every transaction uses one lane.

- `st7789-adafruit`: a 240 by 240 glass at the top of the frame memory, `RST` pulsed low on a
  `steps` source, then the start-up Adafruit's ST7789 library sends, its `CASET` and `RASET` ending
  one past the frame memory. Then a rectangle in each of the four rotations that library sets,
  with its row and column offsets for this glass. Each rectangle is one pixel write under one
  chip select with its address window, its pixels in one to three transactions.
- `st7789-tft-espi`: a 240 by 320 glass, `RST` pulsed low, then the start-up TFT_eSPI's ST7789
  driver sends, one chip select a byte, with `LCMCTRL` 0x0C and the colour order bit set. Then
  three rectangles in two rotations.
- `st7789-faults`: a 240 by 320 glass whose supply is a `steps` source, with `RST` on that
  supply. Each command is an 8-bit phase, as ESP-IDF's LCD driver sends it, and each pixel
  transaction releases chip select. It sends `SWRESET` 2 ms after power-on and `SLPOUT` 20 ms
  after that, both inside a wait, then a start-up and a rectangle, a read, a scroll, a cut-short
  `CASET`, pixels in 18-bit colour, a 9-bit transaction, and a second rectangle. Then the
  supply drops under the lit glass and comes back, and a short start-up with the colour order
  bit set draws a third rectangle.

`packages/engine/scripts/render_tft.py` reads a netlist and gives the rows, the frame memory,
the glass and the warnings the run must give.
"""

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CIRCUITS = ROOT / "packages/engine/tests/circuits"
CLOCK_HZ = 40_000_000
GAP_PS = 2_000_000
MS = 1_000_000_000
STEP_PS = 5 * MS
VOLTS = 3.3

SWRESET, SLPOUT, NORON, INVOFF, INVON, DISPON = 0x01, 0x11, 0x13, 0x20, 0x21, 0x29
CASET, RASET, RAMWR, VSCRDEF, MADCTL, VSCRSADD, COLMOD = 0x2A, 0x2B, 0x2C, 0x33, 0x36, 0x37, 0x3A
RDDID, LCMCTRL = 0x04, 0xC0


def rgb565(r, g, b):
    """Two bytes, high first, of 5-bit red, 6-bit green and 5-bit blue."""
    value = (r & 0x1F) << 11 | (g & 0x3F) << 5 | (b & 0x1F)
    return [value >> 8, value & 0xFF]


def gradient(w, h):
    return [byte for y in range(h) for x in range(w) for byte in rgb565(x * 31 // (w - 1), y * 63 // (h - 1), 8)]


def checker(w, h):
    def tile(x, y):
        return (x // 8 + y // 8) % 2

    return [
        byte for y in range(h) for x in range(w) for byte in (rgb565(31, 63, 0) if tile(x, y) else rgb565(0, 16, 31))
    ]


def stripes(w, h):
    return [byte for y in range(h) for x in range(w) for byte in rgb565((x + y) % 32, 63 - (x + y) % 64, 31 - y % 32)]


def bars(w, h):
    return [byte for y in range(h) for x in range(w) for byte in rgb565(y % 32, x * 2, 31 - x)]


def span(start, end):
    return [start >> 8, start & 0xFF, end >> 8, end & 0xFF]


def cycles(event):
    def over(bits, lanes):
        return -(-bits // lanes)

    return sum(over(p["bits"], p["lanes"]) for p in event["phases"]) + over(8 * len(event["bytes"]), event["lanes"])


class Script:
    """Transactions on one lane from `at`, each `GAP_PS` after the last ends, and the `DC` level
    each one needs, set halfway through the gap before it."""

    def __init__(self, at):
        self.at = at
        self.events = []
        self.dc = []
        self.level = 1

    def wait(self, ms):
        self.at += ms * MS

    def send(self, dc, data, cs, phases=()):
        if dc != self.level:
            self.dc.append((self.at - GAP_PS // 2, dc))
            self.level = dc
        event = {"t_ps": self.at, "phases": list(phases), "lanes": 1, "bytes": list(data), "cs": cs}
        self.events.append(event)
        self.at += cycles(event) * 10**12 // CLOCK_HZ + GAP_PS

    def command(self, command, cs):
        self.send(0, [command], cs)

    def data(self, data, cs):
        self.send(1, data, cs)

    def phase(self, command):
        """A command as an 8-bit phase with no data, chip select released."""
        self.send(0, [], "released", [{"bits": 8, "lanes": 1, "value": command}])


def adafruit_command(script, command, params=(), wait=0):
    """Adafruit's `sendCommand`: one chip select over the command and its parameters."""
    script.command(command, "held" if params else "released")
    if params:
        script.data(params, "released")
    script.wait(wait)


def adafruit_rect(script, madctl, x, y, pixels, chunks):
    """`setRotation`, then a `startWrite`, `setAddrWindow` and `writePixels`, with the offset
    already in `x` and `y`."""
    w, h, data = pixels
    adafruit_command(script, MADCTL, [madctl])
    for command, value in [(CASET, span(x, x + w - 1)), (RASET, span(y, y + h - 1)), (RAMWR, None)]:
        script.command(command, "held")
        if value is not None:
            script.data(value, "held")
    assert sum(chunks) == len(data)
    first = 0
    for k, size in enumerate(chunks):
        script.data(data[first : first + size], "released" if k + 1 == len(chunks) else "held")
        first += size


def adafruit():
    script = Script(12 * MS)
    script.wait(200)
    adafruit_command(script, SWRESET, wait=150)
    adafruit_command(script, SLPOUT, wait=10)
    adafruit_command(script, COLMOD, [0x55], wait=10)
    adafruit_command(script, MADCTL, [0x08])
    adafruit_command(script, CASET, span(0, 240))
    adafruit_command(script, RASET, span(0, 320))
    adafruit_command(script, INVON, wait=10)
    adafruit_command(script, NORON, wait=10)
    adafruit_command(script, DISPON, wait=10)
    # Rotations 0 to 3 on a 240 by 240 glass: rows start 80 down in rotation 0, and columns 80
    # across in rotation 1, as the library's offsets for that size put them.
    adafruit_rect(script, 0xC0, 20, 30 + 80, (60, 40, gradient(60, 40)), [2400, 2400])
    adafruit_rect(script, 0xA0, 100 + 80, 50, (48, 32, checker(48, 32)), [3072])
    adafruit_rect(script, 0x00, 30, 150, (64, 48, stripes(64, 48)), [2048, 2048, 2048])
    adafruit_rect(script, 0x60, 10, 180, (40, 30, bars(40, 30)), [2400])
    rst = [(1 * MS, 0.0), (11 * MS, VOLTS)]
    return script, {"rst": rst, "vcc": [], "glass": {"x": 0, "y": 0, "width": 240, "height": 240}}


def espi_command(script, command, params=(), wait=0):
    """TFT_eSPI's `writecommand` and `writedata`: one chip select a byte."""
    script.command(command, "released")
    for byte in params:
        script.data([byte], "released")
    script.wait(wait)


def espi_rect(script, x, y, pixels, chunks):
    """`setWindow` and the pixels under one chip select."""
    w, h, data = pixels
    for command, value in [(CASET, span(x, x + w - 1)), (RASET, span(y, y + h - 1)), (RAMWR, None)]:
        script.command(command, "held")
        if value is not None:
            script.data(value, "held")
    assert sum(chunks) == len(data)
    first = 0
    for k, size in enumerate(chunks):
        script.data(data[first : first + size], "released" if k + 1 == len(chunks) else "held")
        first += size


def tft_espi():
    script = Script(26 * MS)
    script.wait(150)
    bgr = 0x08
    espi_command(script, SLPOUT, wait=120)
    espi_command(script, NORON)
    espi_command(script, MADCTL, [bgr])
    espi_command(script, 0xB6, [0x0A, 0x82])
    espi_command(script, 0xB0, [0x00, 0xE0])
    espi_command(script, COLMOD, [0x55], wait=10)
    espi_command(script, 0xB2, [0x0C, 0x0C, 0x00, 0x33, 0x33])
    espi_command(script, 0xB7, [0x35])
    espi_command(script, 0xBB, [0x28])
    espi_command(script, LCMCTRL, [0x0C])
    espi_command(script, 0xC2, [0x01, 0xFF])
    espi_command(script, 0xC3, [0x10])
    espi_command(script, 0xC4, [0x20])
    espi_command(script, 0xC6, [0x0F])
    espi_command(script, 0xD0, [0xA4, 0xA1])
    espi_command(script, 0xE0, [0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x32, 0x44, 0x42, 0x06, 0x0E, 0x12, 0x14, 0x17])
    espi_command(script, 0xE1, [0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x31, 0x54, 0x47, 0x0E, 0x1C, 0x17, 0x1B, 0x1E])
    espi_command(script, INVON)
    espi_command(script, CASET, span(0, 0xE5))
    espi_command(script, RASET, span(0, 0x13F), wait=120)
    espi_command(script, DISPON, wait=120)
    # Rotation 1, then rotation 0.
    espi_command(script, MADCTL, [0x60 | bgr])
    espi_rect(script, 10, 20, (60, 30, gradient(60, 30)), [1800, 1800])
    espi_rect(script, 250, 150, (40, 40, checker(40, 40)), [3200])
    espi_command(script, MADCTL, [bgr])
    espi_rect(script, 180, 260, (40, 40, stripes(40, 40)), [1600, 1600])
    rst = [(1 * MS, 0.0), (21 * MS, VOLTS)]
    return script, {"rst": rst, "vcc": [], "glass": {"x": 0, "y": 0, "width": 240, "height": 320}}


def idf_command(script, command, params=()):
    script.phase(command)
    if params:
        script.data(params, "released")


def idf_rect(script, x, y, pixels, chunk):
    w, h, data = pixels
    idf_command(script, CASET, span(x, x + w - 1))
    idf_command(script, RASET, span(y, y + h - 1))
    script.phase(RAMWR)
    for first in range(0, len(data), chunk):
        script.data(data[first : first + chunk], "released")


def faults():
    on, off, back = 1 * MS, 150 * MS, 170 * MS
    script = Script(3 * MS)
    idf_command(script, SWRESET)
    script.wait(20)
    idf_command(script, SLPOUT)
    script.wait(100)
    idf_command(script, MADCTL, [0x00])
    idf_command(script, COLMOD, [0x55])
    idf_command(script, INVON)
    idf_command(script, CASET, span(0, 239))
    idf_command(script, RASET, span(0, 319))
    idf_command(script, DISPON)
    idf_rect(script, 20, 40, (60, 40, gradient(60, 40)), 1600)
    idf_command(script, RDDID)
    idf_command(script, VSCRDEF, [0x00, 0x00, 0x01, 0x40, 0x00, 0x00])
    idf_command(script, VSCRSADD, [0x00, 0x28])
    script.phase(CASET)
    script.data([0x00, 0x0A], "released")
    idf_command(script, COLMOD, [0x66])
    script.phase(RAMWR)
    script.data([0xFC, 0x00, 0x00, 0x00, 0xFC, 0x00], "released")
    idf_command(script, COLMOD, [0x55])
    script.send(0, [], "released", [{"bits": 9, "lanes": 1, "value": 0x12C}])
    idf_rect(script, 140, 200, (40, 40, checker(40, 40)), 1600)
    assert script.at < off
    script.at = back + 120 * MS
    idf_command(script, SLPOUT)
    script.wait(10)
    idf_command(script, COLMOD, [0x55])
    idf_command(script, MADCTL, [0x08])
    idf_command(script, DISPON)
    idf_rect(script, 60, 100, (80, 30, stripes(80, 30)), 1600)
    vcc = [(on, VOLTS), (off, 0.0), (back, VOLTS)]
    return script, {"rst": None, "vcc": vcc, "glass": {"x": 0, "y": 0, "width": 240, "height": 320}}


EXAMPLES = {"st7789-adafruit": adafruit, "st7789-tft-espi": tft_espi, "st7789-faults": faults}


def events_text(items):
    return "[\n" + ",\n".join("  " + json.dumps(event, separators=(", ", ": ")) for event in items) + "\n]"


def steps(initial, changes):
    volts = lambda value: {"value": value, "unit": "V"}  # noqa: E731
    return {
        "kind": "steps",
        "initial": volts(initial),
        "events": [{"t_ps": t, "level": volts(value)} for t, value in changes],
    }


def netlist_text(script, wiring):
    def stage(volts, ohms):
        return {
            "high_drop": {"value": volts, "unit": "V"},
            "high_resistance": {"value": ohms, "unit": "ohm"},
            "low_drop": {"value": volts, "unit": "V"},
            "low_resistance": {"value": ohms, "unit": "ohm"},
        }

    stop = script.at + 10 * MS
    stop -= stop % STEP_PS
    stop += STEP_PS
    vcc = wiring["vcc"]
    panel_vcc = "vlcd" if vcc else "v3v3"
    rst = wiring["rst"]
    nets = ["gnd", "cs", "d0", "d1", "d2", "d3", "dc", "sclk", "v3v3"]
    if rst is not None:
        nets.append("rst")
    if vcc:
        nets.append("vlcd")
    sources = [
        {
            "name": "v1",
            "kind": "voltage_source",
            "pins": {"p": "v3v3", "n": "gnd"},
            "voltage": {"value": VOLTS, "unit": "V"},
        },
        {
            "name": "vdc",
            "kind": "voltage_source",
            "pins": {"p": "dc", "n": "gnd"},
            "voltage": steps(VOLTS, [(t, VOLTS if level else 0.0) for t, level in script.dc]),
        },
    ]
    if rst is not None:
        sources.append(
            {"name": "vrst", "kind": "voltage_source", "pins": {"p": "rst", "n": "gnd"}, "voltage": steps(VOLTS, rst)}
        )
    if vcc:
        sources.append(
            {"name": "vlcd", "kind": "voltage_source", "pins": {"p": "vlcd", "n": "gnd"}, "voltage": steps(0.0, vcc)}
        )
    netlist = {
        "version": 1,
        "seed": 0,
        "analysis": {"transient": {"stop_ps": stop, "max_step_ps": STEP_PS, "grid_ps": STEP_PS}},
        "ground": "gnd",
        "nets": sorted(nets),
        "parts": [
            {
                "name": "lcd1",
                "kind": "st7789",
                "pins": {
                    "VCC": panel_vcc,
                    "GND": "gnd",
                    "CS": "cs",
                    "SCLK": "sclk",
                    "DIN": "d0",
                    "DC": "dc",
                    "RST": "rst" if rst is not None else panel_vcc,
                    "BL": "v3v3",
                },
                "input_threshold": {
                    "low": {"value": 0.3, "unit": "1"},
                    "high": {"value": 0.7, "unit": "1"},
                },
                "glass": wiring["glass"],
            },
            {
                "name": "rp1",
                "kind": "spi_replay",
                "pins": {
                    "VCC": "v3v3",
                    "GND": "gnd",
                    "CS": "cs",
                    "SCLK": "sclk",
                    "D0": "d0",
                    "D1": "d1",
                    "D2": "d2",
                    "D3": "d3",
                },
                "clock_hz": {"value": CLOCK_HZ, "unit": "Hz"},
                "output": stage(0.0, 25.0),
                "events": "EVENTS",
            },
            *sources,
        ],
    }
    text = json.dumps(netlist, indent=2)
    listed = events_text(script.events).replace("\n", "\n      ")
    return text.replace('"EVENTS"', listed) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="exit 1 unless the files are current")
    args = parser.parse_args()
    files = {}
    for name, build in EXAMPLES.items():
        script, wiring = build()
        files[CIRCUITS / name / "netlist.json"] = (netlist_text(script, wiring), len(script.events))
    if args.check:
        stale = [path for path, (text, _) in files.items() if not path.is_file() or path.read_text() != text]
        if stale:
            print("stale: " + ", ".join(str(path.relative_to(ROOT)) for path in stale))
            sys.exit(1)
        print(f"ok: {len(files)} netlists")
        return
    for path, (text, count) in files.items():
        path.parent.mkdir(exist_ok=True)
        path.write_text(text)
        print(f"wrote {path.relative_to(ROOT)}: {count} events")


if __name__ == "__main__":
    main()
