# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Check a run of the Arduino octal PSRAM sketch, apart from the engine.

    uv run packages/engine/scripts/esp32s3_arduino_psram.py --check RUN_DIR

The sketch is compiled with `PSRAM=opi` and prints:

- `psramFound 1 size 8388608 free <bytes>`
- `alloc_check bytes 65536 errors 0`
- `ARDUINO PSRAM DONE`

`traces/serial.csv` must hold those lines as `u1`'s `USB_SERIAL_JTAG`. A `UART0`, `UART1` or
`UART2` row may share the file: a flash boot programs UART0, and the early log is sent there
before the console moves. The run must hold no error, and its `manifest.json` must list the
netlist's ROM, then each flash region with its offset.
"""

import argparse
import dataclasses
import json
import re
import sys
from pathlib import Path

from esp32s3_psram import MIN_USABLE_BYTES, PSRAM_BYTES, check_diagnostics, check_manifest, lines

FOUND = re.compile(r"psramFound (\d+) size (\d+) free (\d+)")
ALLOC = re.compile(r"alloc_check bytes (\d+) errors (\d+)")
EXPECTED_ALLOC_BYTES = 65536


@dataclasses.dataclass(frozen=True)
class ArduinoPsramReport:
    found: int
    size: int
    free: int
    alloc_bytes: int
    alloc_errors: int


def parse_console(text: str) -> ArduinoPsramReport:
    """Parse the sketch's output lines in order through `ARDUINO PSRAM DONE`."""
    found = alloc = None
    done = False
    for raw in text.splitlines():
        line = raw.rstrip("\r")
        if done:
            break
        if match := FOUND.fullmatch(line):
            if found is not None:
                raise ValueError("duplicate psramFound line")
            found = tuple(int(group) for group in match.groups())
        elif match := ALLOC.fullmatch(line):
            if found is None or alloc is not None:
                raise ValueError(f"{line} is out of order")
            alloc = tuple(int(group) for group in match.groups())
        elif line == "ARDUINO PSRAM DONE":
            if alloc is None:
                raise ValueError("ARDUINO PSRAM DONE comes before alloc_check")
            done = True
    if not done:
        raise ValueError("the console has no ARDUINO PSRAM DONE line")
    assert found is not None and alloc is not None
    return ArduinoPsramReport(
        found=found[0],
        size=found[1],
        free=found[2],
        alloc_bytes=alloc[0],
        alloc_errors=alloc[1],
    )


def check_console(text: str) -> ArduinoPsramReport:
    report = parse_console(text)
    if report.found != 1 or report.size != PSRAM_BYTES:
        raise ValueError(f"expected psramFound 1 size {PSRAM_BYTES}, got {report.found} size {report.size}")
    if report.free < MIN_USABLE_BYTES or report.free > report.size:
        raise ValueError(f"free PSRAM {report.free} is outside [{MIN_USABLE_BYTES}, {report.size}]")
    if report.alloc_bytes != EXPECTED_ALLOC_BYTES or report.alloc_errors != 0:
        raise ValueError(
            f"alloc_check bytes {report.alloc_bytes} errors {report.alloc_errors}, "
            f"expected {EXPECTED_ALLOC_BYTES} bytes and 0 errors"
        )
    return report


def check(run: Path) -> ArduinoPsramReport:
    netlist = json.loads((run / "netlist.json").read_text())
    report = check_console(lines((run / "traces" / "serial.csv").read_text()))
    check_diagnostics(json.loads((run / "diagnostics.json").read_text()))
    check_manifest(json.loads((run / "manifest.json").read_text()), netlist)
    print(
        f"esp32s3-arduino-psram: psramFound=1 size={report.size} free={report.free} "
        f"alloc_check={report.alloc_bytes}B (0 errors)"
    )
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", type=Path, metavar="RUN_DIR", required=True)
    args = parser.parse_args()
    try:
        check(args.check)
    except (ValueError, OSError, KeyError, json.JSONDecodeError) as error:
        print(f"esp32s3-arduino-psram: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
