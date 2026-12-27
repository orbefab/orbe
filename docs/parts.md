# Parts of your own

A part orbe does not have can be a folder in your project. To make one, run `orbe skills get parts`. Below are the files it holds, the rules for its 3D model, and what stays the same through every orbe 1.x.

## What stays the same in 1.x

Every orbe 1.x reads every part file, scene and test that orbe 1.0.0 reads. orbe updates the parts in its own catalog when it changes something, and it cannot update yours, so this holds for your files too.

- **A part file** keeps its keys. A later 1.x may add a key, and each one it adds is optional.
- **An engine model** keeps its name, such as `resistor` or `linear_regulator`. It keeps its pins and its fields, with their units. A field a later 1.x adds is optional, and a part that leaves it out simulates as it did.
- **The 3D model** keeps the rules below.

A file for a newer orbe may hold a key or an engine model yours does not know. orbe then names it, lists the ones it has, and says a newer orbe may read it.

Three things can still change what a test says about your part in a 1.x. A fix to an engine model that was wrong against the datasheet can move a reading. A new check can warn about something no check saw before. A catalog part can get a corrected value, which reaches you only when you update that part. A new major version may change anything (see [decisions.md](decisions.md#catalog-versions-dec-16-2026)).

A version whose value was wrong gets a notice, one sentence that says what was wrong. `orbe add`, `orbe update` and `orbe part` print it for the parts in `parts/` and the parts inside those. A copy you made with `orbe part copy` is yours, so orbe never updates it and prints no notice on it. Keep the part it came from in `parts/`, and `orbe update --diff` prints the notice there. Then make the same change in your copy.

## The files

A part named `probe` is a folder with these files.

| File | What it holds |
| --- | --- |
| `part.jsonc` | The part. Its `part` key is the name the other two files carry. Its `format` is the number of the shape the file is written in, now 14. |
| `probe.glb` | The 3D model |
| `probe.anchors.json` | Where each lead ends |

A new key or engine model does not raise the `format`. Only a change an older orbe cannot read past does. Every orbe 1.x reads each format orbe 1.0.0 reads. A file in a newer one than your orbe knows stops with a message that says to update.

A part needs the last two when its `pins` give lead numbers. A part whose pins all name pins of the parts inside it needs neither. It can still have a 3D model, to draw its board, and then it needs no anchors file.

## The 3D model

- The GLB is in metres. `part.jsonc` and the anchors are in mm.
- The GLB's scene has one root node. That node carries glTF's -90 degree turn about X and nothing else, with no mesh, no move and no scale. As a quaternion the turn is `[-0.7071068, 0, 0, 0.7071068]`, or the same four numbers with the other sign. Everything drawn sits under it, with Z up. The bottom of the part's body is at z = 0, and its leads go below that.
- A piece that moves, such as a knob, is a node of its own with its own name. So is a milky piece that LEDs shine through, such as a lampshade, and `"view": { "diffuse": [{ "node": "shade", "spread": 10 }] }` in `part.jsonc` makes it glow with their light, which runs about `spread` mm along it. Other nodes need no names.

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

`orbe check` names what is wrong in these files.

- The 3D model or the anchors file is not there, and `pins` gives a lead number.
- The 3D model is there and cannot be drawn. It says so for any part, a module whose pins all name pins of the parts inside it among them.
- A pin has no anchor, an anchor has no pin, or a lead has two anchors.
- An anchor's `at` is not three numbers, its `axis` is not of length 1, or its `kind` is not one of the three.
- A value's source names a sheet that `docs` does not list.

`orbe part ./probe` prints the model's size. orbe does not judge the size, so compare it with the sheet.
