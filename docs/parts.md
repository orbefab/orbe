# Parts of your own

A part orbe does not have can be a folder in your project. `orbe skills get parts` says how to make one. This page says what orbe 1.x promises such a part, and what its 3D model has to be.

## What 1.x promises

Every orbe 1.x reads every part file, scene and test that orbe 1.0.0 reads. orbe updates the parts in its own catalog when it changes something, and it cannot update yours, so this holds for your files too.

- **A part file** keeps its keys. A later 1.x may add a key, and each one it adds is optional.
- **An engine model** keeps its name, such as `resistor` or `linear_regulator`. It keeps its pins and its fields, with their units. A field a later 1.x adds is optional, and a part that leaves it out simulates as it did.
- **The 3D model** keeps the rules below.

A file for a newer orbe may hold a key or an engine model yours does not know. orbe then names it, lists the ones it has, and says a newer orbe may read it.

Three things can still change what a test says about your part in a 1.x. A fix to an engine model that was wrong against the datasheet can move a reading. A new check can warn about something no check saw before. A catalog part inside yours can get a corrected value, which reaches you only when you update that part, and comes with a notice. A new major version may change anything, as [decisions.md](decisions.md#catalog-versions-dec-16-2026) says.

## The files

A part named `probe` is a folder with these files.

| File | What it holds |
| --- | --- |
| `part.jsonc` | The part. Its `part` key is the name the other two files carry. |
| `probe.glb` | The 3D model |
| `probe.anchors.json` | Where each lead ends |

A part needs the last two when its `pins` give lead numbers. A part whose pins all name pins of the parts inside it needs neither.

## The 3D model

- The GLB is in metres. `part.jsonc` and the anchors are in mm.
- The GLB's scene has one root node. That node carries glTF's -90 degree turn about X and nothing else, with no mesh, no move and no scale. Everything drawn sits under it, with Z up and the part's bottom at z = 0.
- A piece that moves, such as a knob, is a node of its own with its own name. Other nodes need no names.

The anchors file is a list with one entry a lead.

```json
{
  "anchors": [
    { "lead": 1, "at": [-1.27, 0, -3], "axis": [0, 0, -1], "kind": "leg" },
    { "lead": 2, "at": [1.27, 0, -3], "axis": [0, 0, -1], "kind": "leg" }
  ]
}
```

- `lead` is the number `pins` gives the lead. Each lead in `pins` has one entry, and each entry's lead is in `pins`.
- `at` is the lead's tip, in mm.
- `axis` has length 1 and points out of the part along the lead, so a leg that goes down into a breadboard has `[0, 0, -1]`.
- `kind` is `leg`, `pad` or `socket`.

orbe seats legs in holes and draws wires from this file, and never from the GLB. So a lead can look right and sit in the wrong place.

`orbe lint` names a file that is not there or cannot be drawn, a pin with no anchor, an anchor with no pin, and a value whose source is not in `docs`. `orbe part ./probe` prints the model's size. orbe does not judge the size, so compare it with the sheet.
