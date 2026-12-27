"""Writes `ring-on-foot`, the catalog's 16 pixel ring for the desk lamp: turned to stand on its header,
as `on` turns a part about Z only, and as one chain of 16 LEDs that all show the first one's colour,
as 16 parts of one LED each run at a fifth of real time while the colour changes.
usage: python3 -I try/stand-ring.py"""

import copy
import json
import math
import re
import struct
from pathlib import Path

here = Path(__file__).parent / "parts"
parts, out = here.parent.parent / "parts", here / "ring-on-foot"
out.mkdir(parents=True, exist_ok=True)
UP = 26.0  # its pins reach 6 mm into the holes
S = math.sqrt(0.5)


def turn(v):  # a quarter turn about Y takes the header from -X to -Z, then one about Z the light to -Y
    x, y, z = v
    x, z = -z, x
    return [-y + 0.0, x + 0.0, z + 0.0]


def mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]


ring = (parts / "neopixel-ring-16/part.jsonc").read_text()
pixel = (parts / "ws2812b-5050/part.jsonc").read_text()
places = [(json.loads(a), json.loads(r)[2]) for a, r in re.findall(r'"px\d+": \{ "at": (\[[^\]]*\]), "rotate": (\[[^\]]*\])', ring)]
assert len(places) == 16


def block(text, key):
    start = text.index(f'\n  "{key}": ') + 1
    end = re.compile(r"^  [\]}],\n", re.M).search(text, start).end()
    return text[start:end]


head = ring[ring.index("{") : ring.index('  "uses"')]
head = head.replace('"format": 6', '"format": 14').replace('"part": "neopixel-ring-16"', '"part": "ring-on-foot"')
head = re.sub(r'("title": )"[^"]*"', r'\1"NeoPixel ring, standing on its pins"', head, count=1)
model = block(pixel, "model").replace('"leds": 1,', '"leds": 16,').replace('"VCC": "VDD", "GND": "VSS"', '"VCC": "5V", "GND": "GND"')
glow = ", ".join(f'{{ "node": "lens-{k}", "by": "color" }}' for k in range(1, 17))
(out / "part.jsonc").write_text(
    "// Written by try/stand-ring.py.\n" + head + '  "pins": { "GND": [1], "5V": [2], "DIN": [3], "DOUT": [4] },\n  "open": ["DOUT"],\n'
    + model + '  "readings": { "color": { "of": "rgb" } },\n' + f'  "view": {{ "glow": [{glow}] }},\n' + block(ring, "not_simulated") + "}\n"
)

anchors = json.loads((parts / "neopixel-ring-16/neopixel-ring-16.anchors.json").read_text())
anchors["part"] = "ring-on-foot"
for a in anchors["anchors"]:
    at = turn(a["at"])
    a["at"], a["axis"] = [at[0], at[1], at[2] + UP], turn(a["axis"])
(out / "ring-on-foot.anchors.json").write_text(json.dumps(anchors) + "\n")


def glb(path):
    data = path.read_bytes()
    size = struct.unpack("<I", data[12:16])[0]
    doc = json.loads(data[20 : 20 + size])
    return doc, data[28 + size :][: doc["buffers"][0]["byteLength"]]


doc, body = glb(parts / "neopixel-ring-16/neopixel-ring-16.glb")
led, light = glb(parts / "ws2812b-5050/ws2812b-5050.glb")
body += b"\0" * (-len(body) % 4)
base = {k: len(doc.get(k, [])) for k in ("bufferViews", "accessors", "materials", "meshes")}
for view in led["bufferViews"]:
    doc["bufferViews"].append({**view, "byteOffset": view.get("byteOffset", 0) + len(body)})
for accessor in led["accessors"]:
    doc["accessors"].append({**accessor, "bufferView": accessor["bufferView"] + base["bufferViews"]})
doc.setdefault("materials", []).extend(led.get("materials", []))
for mesh in led["meshes"]:
    mesh = copy.deepcopy(mesh)
    for shape in mesh["primitives"]:
        shape["attributes"] = {k: v + base["accessors"] for k, v in shape["attributes"].items()}
        if "indices" in shape:
            shape["indices"] += base["accessors"]
        if "material" in shape:
            shape["material"] += base["materials"]
    doc["meshes"].append(mesh)
body += light
root = doc["nodes"][0]
for k, (at, angle) in enumerate(places, 1):
    first = len(doc["nodes"])
    for n, node in enumerate(copy.deepcopy(led["nodes"])):
        if n == led["scenes"][0]["nodes"][0]:
            node["translation"] = [v / 1000 for v in at]
            node["rotation"] = [0, 0, math.sin(math.radians(angle / 2)), math.cos(math.radians(angle / 2))]
        if "mesh" in node:
            node["mesh"] += base["meshes"]
        if "children" in node:
            node["children"] = [c + first for c in node["children"]]
        if "name" in node:
            node["name"] = f"{node['name']}-{k}"
        doc["nodes"].append(node)
    root["children"].append(first + led["scenes"][0]["nodes"][0])
# The root turns the part's Z to the file's Y, and holds nothing else. The new turn is under it, in the
# part's frame.
doc["nodes"].append({"name": "standing", "rotation": mul([0, 0, S, S], [0, -S, 0, S]), "translation": [0, 0, UP / 1000], "children": root["children"]})
root["children"] = [len(doc["nodes"]) - 1]
doc["buffers"][0]["byteLength"] = len(body)
body += b"\0" * (-len(body) % 4)
text = json.dumps(doc, separators=(",", ":")).encode()
text += b" " * (-len(text) % 4)
(out / "ring-on-foot.glb").write_bytes(struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(body)) + struct.pack("<I4s", len(text), b"JSON") + text + struct.pack("<I4s", len(body), b"BIN\0") + body)
