#!/usr/bin/env python3
"""Keeps the compiled ESP32 programs that only tests read small in the repo.

    scripts/esp32_programs.py put BUILT.bin PROGRAM.bin   keep BUILT.bin as the test program PROGRAM.bin
    scripts/esp32_programs.py cat PROGRAM.bin             write the program's bytes to stdout

Two Arduino programs for one chip are mostly the same core and Wi-Fi libraries. So the repo holds
the programs of BASES whole, and any other PROGRAM.bin as PROGRAM.bin.delta: how it differs from
the base for the same chip whose length is nearest. `put` writes that file, and a new base also
rewrites each delta made from the old one. A test reads either kind with `orbe_scratch::program`,
and a program put there whole, as PROGRAM.bin, works too.

To add a program, compile it with the script or the command its folder's NOTICE names, then `put`
it. packages/socs/espressif/scripts/esp32-arduino.sh does both. `orbe` itself reads no delta, so to
open such a scene by hand, `cat` its program to a file and name that file in a copy of the scene.

A delta is a line with the base's path from the delta's folder, the program's SHA-256 (32 bytes),
then a zlib stream of steps. A step is three little-endian u32 `new`, `start` and `same`, then
`new` bytes of the program, then `same` bytes to add, modulo 256, to the base's from `start`.
"""

import hashlib
import os
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDERS = ("packages/scene/tests/fixtures", "packages/socs/espressif/tests/fixtures")
BASES = [
    ROOT / FOLDERS[0] / "esp32s3-stock-blink/app.bin",
    ROOT / FOLDERS[0] / "esp32s3-stock-station/app.bin",
    ROOT / FOLDERS[1] / "esp32/blink/blink.ino.bin",
    ROOT / FOLDERS[1] / "esp32/station/station.ino.bin",
]
KEY = 12  # The bytes that must agree for a match to start.
SLACK = 24  # How many more bytes may differ than agree before a match ends.


def delta_path(program: Path) -> Path:
    return program.with_name(program.name + ".delta")


def read(program: Path) -> bytes:
    if program.is_file():
        return program.read_bytes()
    line, rest = delta_path(program).read_bytes().split(b"\n", 1)
    base = (program.parent / line.decode()).read_bytes()
    body, out, at = zlib.decompress(rest[32:]), bytearray(), 0
    while at < len(body):
        new, start, same = struct.unpack_from("<III", body, at)
        sums = at + 12 + new
        at = sums + same
        out += body[at - same - new : sums]
        out += bytes((a + b) & 255 for a, b in zip(body[sums:at], base[start : start + same], strict=True))
    if hashlib.sha256(out).digest() != rest[:32]:
        raise ValueError(f"{delta_path(program)} does not give its program: its base has changed")
    return bytes(out)


def reach(new: bytes, at: int, base: bytes, start: int) -> int:
    """How far `new` from `at` keeps mostly agreeing with `base` from `start`."""
    length = best = score = top = 0
    for a, b in zip(memoryview(new)[at:], memoryview(base)[start:], strict=False):
        length += 1
        score += 1 if a == b else -1
        if score > top:
            top, best = score, length
        elif score < top - SLACK:
            break
    return best


def pack(new: bytes, base: bytes) -> bytes:
    starts: dict[bytes, int] = {}
    for start in range(0, len(base) - KEY + 1, 4):
        starts.setdefault(base[start : start + KEY], start)
    steps, done, at = bytearray(), 0, 0
    while at < len(new):
        start = starts.get(new[at : at + KEY])
        if start is None:
            at += 1
            continue
        while at > done and start > 0 and new[at - 1] == base[start - 1]:
            at, start = at - 1, start - 1
        same = reach(new, at, base, start)
        steps += struct.pack("<III", at - done, start, same) + new[done:at]
        steps += bytes((a - b) & 255 for a, b in zip(new[at : at + same], base[start : start + same], strict=True))
        done = at = at + same
    return zlib.compress(steps + struct.pack("<III", len(new) - done, 0, 0) + new[done:], 9)


def put(new: bytes, program: Path) -> None:
    program = program.resolve()
    delta = delta_path(program)
    if program in BASES:
        if new == program.read_bytes():
            return
        deltas = [path for folder in FOLDERS for path in (ROOT / folder).rglob("*.bin.delta")]
        users = [p for p in deltas if (p.parent / p.read_bytes().split(b"\n", 1)[0].decode()).resolve() == program]
        kept = [(path.with_suffix(""), read(path.with_suffix(""))) for path in users]
        program.write_bytes(new)
        for path, held in kept:
            write(held, path)
    elif not delta.is_file() or read(program) != new:
        write(new, program)


def write(new: bytes, program: Path) -> None:
    # Bytes 12 and 13 of an ESP image name its chip.
    bases = [path for path in BASES if path.read_bytes()[12:14] == new[12:14]]
    base = min(bases, key=lambda path: abs(path.stat().st_size - len(new)))
    line = Path(os.path.relpath(base, program.parent)).as_posix().encode()
    delta_path(program).write_bytes(line + b"\n" + hashlib.sha256(new).digest() + pack(new, base.read_bytes()))
    program.unlink(missing_ok=True)
    if read(program) != new:
        raise ValueError(f"{delta_path(program)} does not give {program.name} back")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["put", built, program]:
            put(Path(built).read_bytes(), Path(program))
        case ["cat", program]:
            sys.stdout.buffer.write(read(Path(program)))
        case _:
            sys.exit(__doc__)
