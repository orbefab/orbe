# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Check a run of `packages/engine/tests/circuits/esp32s3-dualcore` against its two tasks, apart from the engine.

    uv run packages/engine/scripts/esp32s3_dualcore.py --check RUN_DIR

The app of `packages/engine/tests/firmware/esp32s3/idf/dualcore` pins one task to each core. Each prints
`core <c> tick <k>` twenty times, `k` from 0, and then `done`. The two tasks may interleave.
A `done` line names no core. The check gives it to a core that has already printed tick 19
and has no `done` yet. A line may end with `\\n` or `\\r\\n`.

`traces/serial.csv` must hold those lines as `u1`'s `USB_SERIAL_JTAG`. The run must hold no
error, and its `manifest.json` must list the netlist's ROM, then each flash region with its
offset.
"""

import csv
import io
import json
import re
import sys
from pathlib import Path

from s3_check import check_diagnostics, check_manifest, run_check

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "packages/engine/tests/circuits" / "esp32s3-dualcore"
TICK = re.compile(r"core ([01]) tick (\d+)\r?\n")
DONE = re.compile(r"done\r?\n")
CORES = (0, 1)
TICKS = 20


def lines(serial_csv: str) -> list[str]:
    """Each console line."""
    rows = list(csv.DictReader(io.StringIO(serial_csv)))
    known = {"USB_SERIAL_JTAG", "UART0", "UART1", "UART2"}
    if any(row["part"] != "u1" or row["usart"] not in known for row in rows):
        raise ValueError("serial.csv holds a byte that is not u1's USB_SERIAL_JTAG or a UART")
    rows = [row for row in rows if row["usart"] == "USB_SERIAL_JTAG"]
    out, line = [], ""
    for row in rows:
        line += chr(int(row["byte"]))
        if line.endswith("\n"):
            out.append(line)
            line = ""
    if line:
        out.append(line)
    return out


def check_console(got: list[str]) -> None:
    """Each core's twenty ticks in order, and a `done` after that core's last tick.

    A `done` line names no core, so it is given to the lowest-numbered core that has already
    printed ticks 0 to 19 and has no `done` yet. Other lines may sit between them.
    """
    ticks = {core: [] for core in CORES}
    done = {core: False for core in CORES}
    for line in got:
        match = TICK.fullmatch(line)
        if match:
            core = int(match.group(1))
            if done[core]:
                raise ValueError(f"core {core} printed a tick after done")
            ticks[core].append(int(match.group(2)))
        elif DONE.fullmatch(line):
            ready = [core for core in CORES if ticks[core] == list(range(TICKS)) and not done[core]]
            if not ready:
                raise ValueError("a done line before a core's last tick")
            done[ready[0]] = True
    for core in CORES:
        if ticks[core] != list(range(TICKS)):
            raise ValueError(f"core {core} printed {ticks[core]}, not ticks 0 to {TICKS - 1}")
        if not done[core]:
            raise ValueError(f"core {core} has no done line after its last tick")


def check(run: Path) -> None:
    netlist = json.loads((EXAMPLE / "netlist.json").read_text())
    got = lines((run / "traces" / "serial.csv").read_text())
    check_console(got)
    check_diagnostics(json.loads((run / "diagnostics.json").read_text()))
    check_manifest(json.loads((run / "manifest.json").read_text()), netlist)
    print(f"esp32s3-dualcore: each core printed {TICKS} ticks, then done")


def main() -> int:
    return run_check("esp32s3-dualcore", check, __doc__)


if __name__ == "__main__":
    sys.exit(main())
