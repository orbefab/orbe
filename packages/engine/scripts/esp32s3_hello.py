# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Check a run of `packages/engine/tests/circuits/esp32s3-hello` against the board's console, apart from the engine.

    uv run packages/engine/scripts/esp32s3_hello.py --check RUN_DIR

`packages/engine/tests/circuits/esp32s3-hello/console.json` holds the console text a board printed
for the example's app, from its first log line through `Restarting now.`, with each IDF log time
masked to `T`. The
board's log times count from its power-on, which the run starts after, so only the masked text
compares.

`traces/serial.csv` must hold that text, byte for byte once masked, as `u1`'s `USB_SERIAL_JTAG`.
The app then restarts the chip, so the same text must begin again after it, up to the run's stop.
The app prints `Restarting in N seconds...` once a second, through FreeRTOS ticks of 10 ms, so
every adjacent pair of those lines, the first pair included, must lie one second apart, within a
tick. The restart must come one second after the last such line, within a tick. It is the second
boot's first line, less the time the first boot took to its own. The run must hold no error and
no `chip.restart`, which names a restart the model does not run on from.
Its `manifest.json` must list the netlist's ROM, then each flash region with its offset.
"""

import csv
import io
import json
import re
import sys
from pathlib import Path

from s3_check import check_manifest, run_check

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "packages/engine/tests/circuits" / "esp32s3-hello"
CONSOLE = EXAMPLE / "console.json"
LOG_TIME = re.compile(r"^([IWE]) \(\d+\) ", re.M)
COUNTDOWN = re.compile(r"Restarting in \d+ seconds\.\.\.\r\n")
SECOND_PS = 10**12
TICK_PS = 10**10


def masked(text: str) -> str:
    return LOG_TIME.sub(r"\1 (T) ", text)


def lines(serial_csv: str) -> list[tuple[int, str]]:
    """Each console line with the time of its first byte."""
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


def boots(got: list[tuple[int, str]], want: str) -> tuple[list[tuple[int, str]], list[tuple[int, str]]]:
    """The lines of the first boot, as many as `want` has, and those after it."""
    count = len(want.splitlines())
    return got[:count], got[count:]


def check_text(got: list[tuple[int, str]], want: str) -> None:
    first, second = ("".join(masked(line) for _, line in boot) for boot in boots(got, want))
    if not second:
        raise ValueError("the chip does not boot again")
    for text, board in ((first, want), (second, want[: len(second)])):
        if text == board:
            continue
        at = next((i for i, (a, b) in enumerate(zip(text, board, strict=False)) if a != b), min(len(text), len(board)))
        raise ValueError(f"the console differs from the board's at byte {at}: {text[at : at + 60]!r}")


def check_times(got: list[tuple[int, str]], want: str, diagnostics: list[dict]) -> int:
    """The countdown lines a second apart, then the restart. Returns the countdown's length."""
    first, second = boots(got, want)
    stamps = [at for at, line in first if COUNTDOWN.fullmatch(line)]
    errors = [d["code"] for d in diagnostics if d["severity"] == "error"]
    if errors:
        raise ValueError(f"the run holds errors {errors}")
    if any(d["code"] == "chip.restart" for d in diagnostics):
        raise ValueError("the chip stays in reset after its restart")
    if not second:
        raise ValueError("the chip does not boot again")
    stamps.append(second[0][0] - first[0][0])
    for before, after in zip(stamps, stamps[1:], strict=False):
        if abs(after - before - SECOND_PS) > TICK_PS:
            raise ValueError(f"{after - before} ps between two countdown steps, not a second")
    return len(stamps) - 1


def check(run: Path) -> None:
    want = json.loads(CONSOLE.read_text())["transcript"]
    got = lines((run / "traces" / "serial.csv").read_text())
    check_text(got, want)
    steps = check_times(got, want, json.loads((run / "diagnostics.json").read_text()))
    check_manifest(json.loads((run / "manifest.json").read_text()), json.loads((EXAMPLE / "netlist.json").read_text()))
    print(
        f"esp32s3-hello: {len(want)} console bytes as the board printed them, "
        f"{steps} countdown lines a second apart, then a second boot"
    )


def main() -> int:
    return run_check("esp32s3-hello", check, __doc__)


if __name__ == "__main__":
    sys.exit(main())
