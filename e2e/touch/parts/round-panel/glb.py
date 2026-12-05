# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Writes round-panel.glb beside this file: a test body for a round 360 x 360 panel.

The node `body` is a dark disc 38 mm across and 4 mm tall. The node `glass` is a disc 32.4 mm
across on its top face, which the viewer maps the panel's 360 x 360 image onto, so the image's
inscribed circle fills it. The GLB is the viewer's form: one root with glTF's -90 degree turn
about X, and the part frame below it in metres with +Z up. It needs only the standard library,
and its bytes are the same on every run: `python3 e2e/touch/parts/round-panel/glb.py`.
"""

import json
import math
import struct
from pathlib import Path

SEGMENTS = 96
BODY_R = 0.019
BODY_H = 0.004
GLASS_R = 0.0162
GLASS_Z = BODY_H + 0.00005


def disc(radius, z):
    positions = [(0.0, 0.0, z)]
    for k in range(SEGMENTS):
        a = 2.0 * math.pi * k / SEGMENTS
        positions.append((radius * math.cos(a), radius * math.sin(a), z))
    normals = [(0.0, 0.0, 1.0)] * len(positions)
    indices = []
    for k in range(SEGMENTS):
        indices += [0, 1 + k, 1 + (k + 1) % SEGMENTS]
    return positions, normals, indices


def cylinder(radius, height):
    positions, normals, indices = disc(radius, height)
    base = len(positions)
    for k in range(SEGMENTS + 1):
        a = 2.0 * math.pi * k / SEGMENTS
        c, s = math.cos(a), math.sin(a)
        positions += [(radius * c, radius * s, 0.0), (radius * c, radius * s, height)]
        normals += [(c, s, 0.0), (c, s, 0.0)]
    for k in range(SEGMENTS):
        a, b = base + 2 * k, base + 2 * k + 2
        indices += [a, b, a + 1, a + 1, b, b + 1]
    return positions, normals, indices


def main():
    meshes = [
        ("body", cylinder(BODY_R, BODY_H), [0.08, 0.08, 0.09, 1.0], 0.6),
        ("glass", disc(GLASS_R, GLASS_Z), [0.02, 0.02, 0.02, 1.0], 0.1),
    ]
    binary = bytearray()
    gltf = {
        "asset": {"version": "2.0", "generator": "e2e/touch/parts/round-panel/glb.py"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": "round-panel", "rotation": [-math.sqrt(0.5), 0.0, 0.0, math.sqrt(0.5)], "children": [1, 2]}],
        "meshes": [],
        "materials": [],
        "accessors": [],
        "bufferViews": [],
        "buffers": [],
    }

    def view(data, target):
        while len(binary) % 4:
            binary.append(0)
        gltf["bufferViews"].append({"buffer": 0, "byteOffset": len(binary), "byteLength": len(data), "target": target})
        binary.extend(data)
        return len(gltf["bufferViews"]) - 1

    for name, (positions, normals, indices), colour, roughness in meshes:
        flat = [v for p in positions for v in p]
        pos = view(struct.pack(f"<{len(flat)}f", *flat), 34962)
        gltf["accessors"].append(
            {
                "bufferView": pos,
                "componentType": 5126,
                "count": len(positions),
                "type": "VEC3",
                "min": [min(p[i] for p in positions) for i in range(3)],
                "max": [max(p[i] for p in positions) for i in range(3)],
            }
        )
        flat = [v for n in normals for v in n]
        nor = view(struct.pack(f"<{len(flat)}f", *flat), 34962)
        gltf["accessors"].append({"bufferView": nor, "componentType": 5126, "count": len(normals), "type": "VEC3"})
        idx = view(struct.pack(f"<{len(indices)}H", *indices), 34963)
        gltf["accessors"].append({"bufferView": idx, "componentType": 5123, "count": len(indices), "type": "SCALAR"})
        a = len(gltf["accessors"])
        gltf["materials"].append(
            {
                "name": name,
                "pbrMetallicRoughness": {
                    "baseColorFactor": colour,
                    "metallicFactor": 0.0,
                    "roughnessFactor": roughness,
                },
            }
        )
        gltf["meshes"].append(
            {
                "name": name,
                "primitives": [
                    {
                        "attributes": {"POSITION": a - 3, "NORMAL": a - 2},
                        "indices": a - 1,
                        "material": len(gltf["materials"]) - 1,
                    }
                ],
            }
        )
        gltf["nodes"].append({"name": name, "mesh": len(gltf["meshes"]) - 1})
    while len(binary) % 4:
        binary.append(0)
    gltf["buffers"].append({"byteLength": len(binary)})
    text = json.dumps(gltf, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    out = struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(text) + 8 + len(binary))
    out += struct.pack("<II", len(text), 0x4E4F534A) + text
    out += struct.pack("<II", len(binary), 0x004E4942) + bytes(binary)
    Path(__file__).with_name("round-panel.glb").write_bytes(out)


if __name__ == "__main__":
    main()
