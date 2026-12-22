"""Bake the label glyphs orbe draws from DejaVu Sans Mono Bold: font.bin, and the larger
font22.bin of `orbe draw`.

uv run --no-project --python 3.11 --with pillow==9.5.0 packages/render/font/bake.py FONT.ttf

FONT.ttf is DejaVuSansMono-Bold.ttf of DejaVu 2.37, whose SHA-256 the script checks. Each
glyph of ASCII 32 to 126 is drawn from the top left of its cell, at 14 px in 9 by 17 for
font.bin and at 22 px in 14 by 28 for font22.bin, and written as one byte of coverage per
pixel, rows top to bottom, glyph after glyph.
"""

import hashlib
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONT_SHA256 = "3a3c502eeff669a231549e80df9f7c49de109bafe303170409e905d0b31a38fe"
# Each file's size in pixels and its cell.
FILES = {"font.bin": (14, (9, 17)), "font22.bin": (22, (14, 28))}


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    ttf = Path(sys.argv[1])
    digest = hashlib.sha256(ttf.read_bytes()).hexdigest()
    if digest != FONT_SHA256:
        sys.exit(f"{ttf} has SHA-256 {digest}, not DejaVu 2.37's {FONT_SHA256}")
    for name, (size, box) in FILES.items():
        font = ImageFont.truetype(str(ttf), size)
        out = bytearray()
        for code in range(32, 127):
            cell = Image.new("L", box, 0)
            ImageDraw.Draw(cell).text((0, 0), chr(code), font=font, fill=255)
            out += cell.tobytes()
        (Path(__file__).parent / name).write_bytes(bytes(out))


if __name__ == "__main__":
    main()
