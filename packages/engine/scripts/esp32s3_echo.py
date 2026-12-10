# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Check a run of `packages/engine/tests/circuits/esp32s3-echo` against the USB Serial/JTAG wake, apart from the engine.

    uv run packages/engine/scripts/esp32s3_echo.py --check RUN_DIR

The app installs the USB Serial/JTAG driver, waits one FreeRTOS tick, reads `esp_timer_get_time`
as `t` and prints `ready <t>`. It then echoes each console byte as `got <b>`. `t` is microseconds
from the run's start. The netlist sends bytes at `a = t + n·1000 + 500` µs. With `n` the whole
thousands in `a - t`, the rest must lie from 100 to 700 µs, so a later change that moves `ready`
fails as a misplaced byte. Each `got` packet must come at or after `a`, by at most 100 µs, and before the
earliest the next tick can be, `t - 100 + (n + 1)·1000` µs.

`traces/serial.csv` must hold those lines as `u1`'s `USB_SERIAL_JTAG`. A `UART0`, `UART1` or `UART2` row may share
the file. Other lines may sit between them. The run must hold no error, and its `manifest.json` must list the
netlist's ROM, then each flash region with its offset.
"""

import csv
import io
import json
import re
import sys
from pathlib import Path

from s3_check import check_diagnostics, check_manifest, run_check

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "packages/engine/tests/circuits" / "esp32s3-echo"
READY = re.compile(r"ready (\d+)\r?\n")
GOT = re.compile(r"got (\d+)\r?\n")
US = 10**6
MS = 1000 * US


def lines(serial_csv: str) -> list[tuple[int, str]]:
    """Each console line with the time of its first byte, in picoseconds."""
    rows = list(csv.DictReader(io.StringIO(serial_csv)))
    known = {"USB_SERIAL_JTAG", "UART0", "UART1", "UART2"}
    if any(row["part"] != "u1" or row["usart"] not in known for row in rows):
        raise ValueError("serial.csv holds a byte that is not u1's USB_SERIAL_JTAG or a UART")
    rows = [row for row in rows if row["usart"] == "USB_SERIAL_JTAG"]
    out, line, at = [], "", 0
    for row in rows:
        if not line:
            at = int(row["t_ps"])
        line += chr(int(row["byte"]))
        if line.endswith("\n"):
            out.append((at, line))
            line = ""
    if line:
        out.append((at, line))
    return out


def ready_us(got: list[tuple[int, str]]) -> int:
    """The `t` printed on the first `ready` line, in microseconds."""
    for _, line in got:
        match = READY.fullmatch(line)
        if match:
            return int(match.group(1))
    raise ValueError("the console has no ready line")


def got_packets(got: list[tuple[int, str]]) -> list[tuple[int, int]]:
    """Each `got <b>` packet: the time of its first byte, in picoseconds, and the byte."""
    packets = []
    for at, line in got:
        match = GOT.fullmatch(line)
        if match:
            packets.append((at, int(match.group(1))))
    return packets


def events(netlist: dict) -> list[tuple[int, int]]:
    """Each console byte and the time it is sent, in picoseconds."""
    part = next(part for part in netlist["parts"] if part["kind"] == "esp32s3")
    out = []
    for event in part.get("console", []):
        for byte in event["bytes"]:
            out.append((int(event["t_ps"]), int(byte)))
    return out


def check_timing(t_us: int, sent: list[tuple[int, int]], packets: list[tuple[int, int]]) -> None:
    """Each byte sits 100 to 700 µs after a millisecond, and its echo meets both bounds."""
    if len(packets) != len(sent):
        raise ValueError(f"the console echoed {len(packets)} bytes, not {len(sent)}")
    for (a_ps, byte), (got_ps, echoed) in zip(sent, packets, strict=True):
        if echoed != byte:
            raise ValueError(f"got {echoed}, not {byte}")
        if a_ps % US != 0:
            raise ValueError(f"byte {byte} is sent at {a_ps} ps, not a whole microsecond")
        delta = a_ps // US - t_us
        n, rest = divmod(delta, 1000)
        if not 100 <= rest <= 700:
            raise ValueError(f"byte {byte} is misplaced: {rest} µs past millisecond {n}")
        if got_ps < a_ps or got_ps - a_ps > 100 * US:
            raise ValueError(f"got {byte} is {(got_ps - a_ps) // US} µs from its byte")
        earliest = (t_us - 100 + (n + 1) * 1000) * US
        if got_ps >= earliest:
            raise ValueError(f"got {byte} is at or after the next tick")


def check(run: Path) -> None:
    netlist = json.loads((EXAMPLE / "netlist.json").read_text())
    got = lines((run / "traces" / "serial.csv").read_text())
    check_timing(ready_us(got), events(netlist), got_packets(got))
    check_diagnostics(json.loads((run / "diagnostics.json").read_text()))
    check_manifest(json.loads((run / "manifest.json").read_text()), netlist)
    print(f"esp32s3-echo: ready, then {len(events(netlist))} bytes echoed inside the tick")


def main() -> int:
    return run_check("esp32s3-echo", check, __doc__)


if __name__ == "__main__":
    sys.exit(main())
