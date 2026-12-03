# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Check a run of `packages/engine/tests/circuits/esp32s3-psram` apart from the engine.

    uv run packages/engine/scripts/esp32s3_psram.py --check RUN_DIR

The app boots with ESP-IDF's octal PSRAM initialization and full 8 MB memory test enabled, waits
for `g`, and prints:

- `init 1 size 8388608`
- `heap spiram_total <bytes> spiram_free <bytes> spiram_largest <bytes> internal_free <bytes>`
- `pattern bytes <bytes> pages <pages> errors 0`
- `timing sram_seq <cyc> sram_rand <cyc> psram_hit <cyc> psram_seq <cyc> psram_rand <cyc> psram_wr <cyc> sum <hex>`
- `regs dcache <hex> core_clk <hex> sram_clk <hex> sctrl <hex> smem_ac <hex> smem_cali <hex> smem_ddr <hex>`
- `PSRAM DONE`

`traces/serial.csv` must hold those lines as `u1`'s `USB_SERIAL_JTAG`. A `UART0`, `UART1` or
`UART2` row may share the file: a flash boot programs UART0, and the early log is sent there before
the console moves. The run must hold no error, and `manifest.json` must list the ROM, then each
flash region with its offset.

When `board.txt` sits beside the netlist, it holds the same lines captured from a board. The check
verifies the board capture's functional lines, register configuration, pattern checksum, and that
each PSRAM timing loop matches the board within `BOARD_RATIO_TOLERANCE`. Without `board.txt`, that
comparison is skipped.
"""

import argparse
import csv
import dataclasses
import io
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EXAMPLE = ROOT / "packages/engine/tests/circuits" / "esp32s3-psram"
BOARD = EXAMPLE / "board.txt"

PSRAM_BYTES = 8 * 1024 * 1024
MIN_USABLE_BYTES = 8_000_000
EXPECTED_SUM = 0xFE54AE87
BOARD_RATIO_TOLERANCE = 0.25

INIT = re.compile(r"init (\d+) size (\d+)")
HEAP = re.compile(r"heap spiram_total (\d+) spiram_free (\d+) spiram_largest (\d+) internal_free (\d+)")
PATTERN = re.compile(r"pattern bytes (\d+) pages (\d+) errors (\d+)")
TIMING = re.compile(
    r"timing sram_seq (\d+) sram_rand (\d+) psram_hit (\d+) psram_seq (\d+) "
    r"psram_rand (\d+) psram_wr (\d+) sum ([0-9a-fA-F]+)"
)
REGS = re.compile(
    r"regs dcache ([0-9a-fA-F]{8}) core_clk ([0-9a-fA-F]{8}) sram_clk ([0-9a-fA-F]{8}) "
    r"sctrl ([0-9a-fA-F]{8}) smem_ac ([0-9a-fA-F]{8}) smem_cali ([0-9a-fA-F]{8}) smem_ddr ([0-9a-fA-F]{8})"
)


@dataclasses.dataclass(frozen=True)
class ProbeReport:
    init_ok: int
    psram_size: int
    spiram_total: int
    spiram_free: int
    spiram_largest: int
    internal_free: int
    pattern_bytes: int
    pattern_pages: int
    pattern_errors: int
    sram_seq: int
    sram_rand: int
    psram_hit: int
    psram_seq: int
    psram_rand: int
    psram_wr: int
    checksum: int
    regs: dict[str, int]


def lines(serial_csv: str) -> str:
    """The console text, from `u1`'s `USB_SERIAL_JTAG` bytes."""
    rows = list(csv.DictReader(io.StringIO(serial_csv)))
    known = {"USB_SERIAL_JTAG", "UART0", "UART1", "UART2"}
    if any(row["part"] != "u1" or row["usart"] not in known for row in rows):
        raise ValueError("serial.csv holds a byte that is not u1's USB_SERIAL_JTAG or a UART")
    rows = [row for row in rows if row["usart"] == "USB_SERIAL_JTAG"]
    return "".join(chr(int(row["byte"])) for row in rows)


def parse_console(text: str) -> ProbeReport:
    """Parse the probe's structured lines in order through `PSRAM DONE`."""
    init = heap = pattern = timing = regs = None
    done = False
    for raw in text.splitlines():
        line = raw.rstrip("\r")
        if done:
            break
        if match := INIT.fullmatch(line):
            if init is not None:
                raise ValueError("duplicate init line")
            init = (int(match.group(1)), int(match.group(2)))
        elif match := HEAP.fullmatch(line):
            if init is None or heap is not None:
                raise ValueError(f"{line} is out of order")
            heap = tuple(int(group) for group in match.groups())
        elif match := PATTERN.fullmatch(line):
            if heap is None or pattern is not None:
                raise ValueError(f"{line} is out of order")
            pattern = tuple(int(group) for group in match.groups())
        elif match := TIMING.fullmatch(line):
            if pattern is None or timing is not None:
                raise ValueError(f"{line} is out of order")
            groups = match.groups()
            timing = (*[int(g) for g in groups[:-1]], int(groups[-1], 16))
        elif match := REGS.fullmatch(line):
            if timing is None or regs is not None:
                raise ValueError(f"{line} is out of order")
            names = ("dcache", "core_clk", "sram_clk", "sctrl", "smem_ac", "smem_cali", "smem_ddr")
            regs = {name: int(value, 16) for name, value in zip(names, match.groups(), strict=True)}
        elif line == "PSRAM DONE":
            if regs is None:
                raise ValueError("PSRAM DONE comes before all probe lines")
            done = True
    if not done:
        raise ValueError("the console has no PSRAM DONE line")
    assert init is not None and heap is not None and pattern is not None and timing is not None and regs is not None
    return ProbeReport(
        init_ok=init[0],
        psram_size=init[1],
        spiram_total=heap[0],
        spiram_free=heap[1],
        spiram_largest=heap[2],
        internal_free=heap[3],
        pattern_bytes=pattern[0],
        pattern_pages=pattern[1],
        pattern_errors=pattern[2],
        sram_seq=timing[0],
        sram_rand=timing[1],
        psram_hit=timing[2],
        psram_seq=timing[3],
        psram_rand=timing[4],
        psram_wr=timing[5],
        checksum=timing[6],
        regs=regs,
    )


def check_report(report: ProbeReport) -> None:
    """Validate PSRAM init, heap sizes, 8 MB pattern integrity, timing relationships, and registers."""
    if report.init_ok != 1 or report.psram_size != PSRAM_BYTES:
        raise ValueError(f"expected init 1 size {PSRAM_BYTES}, got init {report.init_ok} size {report.psram_size}")
    if report.spiram_total != PSRAM_BYTES:
        raise ValueError(f"spiram_total is {report.spiram_total}, expected {PSRAM_BYTES}")
    if report.spiram_free < MIN_USABLE_BYTES or report.spiram_free > report.spiram_total:
        raise ValueError(f"spiram_free {report.spiram_free} is outside [{MIN_USABLE_BYTES}, {report.spiram_total}]")
    if report.spiram_largest < MIN_USABLE_BYTES or report.spiram_largest > report.spiram_free:
        raise ValueError(
            f"spiram_largest {report.spiram_largest} is outside [{MIN_USABLE_BYTES}, {report.spiram_free}]"
        )
    if report.internal_free == 0:
        raise ValueError("internal_free is 0")
    if report.pattern_bytes < MIN_USABLE_BYTES or report.pattern_pages != report.pattern_bytes // 4096:
        raise ValueError(f"pattern covered {report.pattern_bytes} bytes ({report.pattern_pages} pages)")
    if report.pattern_errors != 0:
        raise ValueError(f"8 MB pattern check had {report.pattern_errors} errors")
    if report.checksum != EXPECTED_SUM:
        raise ValueError(f"timing checksum is {report.checksum:#010x}, expected {EXPECTED_SUM:#010x}")
    if report.sram_seq <= 0 or report.sram_rand <= 0 or report.psram_hit <= 0:
        raise ValueError("benchmark cycle counts must be positive")
    # 16 KB DCache-warm PSRAM read hits in cache (no miss penalty over 16 KB internal SRAM).
    if report.psram_hit > report.sram_seq * 2:
        raise ValueError(f"psram_hit {report.psram_hit} is more than 2x sram_seq {report.sram_seq}")
    # Cold 64 KB sequential PSRAM read must be slower than 4x the 16 KB SRAM read (misses charge time).
    if report.psram_seq <= report.sram_seq * 4:
        raise ValueError(f"psram_seq {report.psram_seq} is not slower than 4x sram_seq ({report.sram_seq * 4})")
    # Cold 4096-step random PSRAM read across 256 KB must be much slower than internal SRAM random read.
    if report.psram_rand <= report.sram_rand * 2:
        raise ValueError(f"psram_rand {report.psram_rand} is not more than 2x sram_rand ({report.sram_rand})")
    # Cold 64 KB sequential write pays write-allocate misses plus dirty evictions past 32 KB DCache.
    if report.psram_wr <= report.psram_seq:
        raise ValueError(f"psram_wr {report.psram_wr} is not slower than psram_seq {report.psram_seq}")
    if (report.regs["dcache"] & 1) == 0:
        raise ValueError(f"DCache is not enabled in EXTMEM_DCACHE_CTRL_REG ({report.regs['dcache']:#010x})")
    if (report.regs["smem_ddr"] & 1) == 0:
        raise ValueError(f"DDR mode is not enabled in SPI_MEM_SPI_SMEM_DDR_REG ({report.regs['smem_ddr']:#010x})")


def check_console(text: str) -> ProbeReport:
    report = parse_console(text)
    check_report(report)
    return report


def compare(model: str, board: str, tolerance: float = BOARD_RATIO_TOLERANCE) -> None:
    """Compare model console against a real board capture."""
    left = check_console(model)
    right = check_console(board)
    for key in ("dcache", "core_clk", "sram_clk", "smem_ddr"):
        if left.regs[key] != right.regs[key]:
            raise ValueError(f"reg {key} is {left.regs[key]:#010x}, board is {right.regs[key]:#010x}")
    for field in ("psram_seq", "psram_rand", "psram_wr"):
        got = getattr(left, field)
        want = getattr(right, field)
        if abs(got - want) / want > tolerance:
            raise ValueError(f"{field} is {got}, board is {want} (tolerance {tolerance:.0%})")


def check_manifest(manifest: dict, netlist: dict) -> None:
    part = next(part for part in netlist["parts"] if part["kind"] == "esp32s3")
    want = [{"role": "rom", **part["rom"]}]
    want += [
        {"role": "flash", "sha256": region["sha256"], "bytes": region["bytes"], "offset": region["offset"]}
        for region in part["firmware"]["flash"]
    ]
    if manifest["blobs"] != want:
        raise ValueError(f"manifest.json lists {manifest['blobs']}, not {want}")


def check_diagnostics(diagnostics: list[dict]) -> None:
    errors = [item["code"] for item in diagnostics if item["severity"] == "error"]
    if errors:
        raise ValueError(f"the run holds errors {errors}")


def check(run: Path) -> ProbeReport:
    netlist = json.loads((EXAMPLE / "netlist.json").read_text())
    text = lines((run / "traces" / "serial.csv").read_text())
    report = check_console(text)
    if BOARD.is_file():
        compare(text, BOARD.read_text())
    check_diagnostics(json.loads((run / "diagnostics.json").read_text()))
    check_manifest(json.loads((run / "manifest.json").read_text()), netlist)
    print(
        f"esp32s3-psram: 8 MB octal PSRAM initialized, {report.pattern_pages} pages verified (0 errors), "
        f"cycles sram_seq={report.sram_seq} psram_hit={report.psram_hit} "
        f"psram_seq={report.psram_seq} psram_rand={report.psram_rand} psram_wr={report.psram_wr}"
    )
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", type=Path, metavar="RUN_DIR", required=True)
    args = parser.parse_args()
    try:
        check(args.check)
    except (ValueError, OSError, KeyError, json.JSONDecodeError) as error:
        print(f"esp32s3-psram: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
