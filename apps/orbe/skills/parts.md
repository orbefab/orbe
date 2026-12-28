# orbe: parts

Load this to make a part orbe does not have, or to change one. Tell the user first which behaviour of it orbe will check and which it will not.

## Pick the kind that shows what the project depends on

A behaviour the part leaves out is one no test can check.

1. The same kind of part with other values. Run `orbe part copy <closest id> <name>` and edit the copy.
2. A module. Its `parts` are catalog parts, its `wires` join them, and its `pins` name their pins, as below.
3. A sensor that gives a voltage. A trimmer stands in for the sensing, and a param of yours sets it. A param you pass on keeps the limits and the `live` of the inner one.
4. No engine model fits. Give the pins and the shape only, and say in `not_simulated` what is missing. orbe then says the build is not fully checked. Never use another chip's model to make a test pass.

A part of your own is a folder beside the scene, named as `"type": "./probe"`. Keep it out of `parts/`, which belongs to `orbe add`. Read a similar part's `parts/<id>/part.jsonc` for the keys. An unknown key or engine model lists the ones there are.

```jsonc probe/part.jsonc
{
  "format": 14,
  "part": "probe",
  "version": "0.1.0",
  "title": "Analog probe on a 3-pin header",
  "license": "MIT",
  "params": { "level": { "default": 0.5 } }, // @<name>.level, which a test sets, over 0 and under 1
  "parts": {
    "hdr": { "type": "pin-header-1x3" },
    "sense": { "type": "trimmer-3362p", "resistance": "10k", "position": { "param": "level" } },
  },
  // A "trace" is copper inside the part. Without it a wire is drawn as a loose jumper.
  "wires": [
    ["hdr.1", "sense.b", { "kind": "trace" }],
    ["hdr.2", "sense.wiper", { "kind": "trace" }],
    ["hdr.3", "sense.a", { "kind": "trace" }],
  ],
  "layout": { "hdr": { "at": [0, 0, 0] }, "sense": { "at": [0, 6, 6] } },
  "pins": { "VCC": "hdr.1", "OUT": "hdr.2", "GND": "hdr.3" },
  "not_simulated": [
    { "what": "the sensing", "why": "A real probe measures, and the simulated one puts out the share of VCC that `level` sets." },
  ],
}
```

```console
$ orbe add pin-header-1x3 trimmer-3362p
...
$ orbe part ./probe
./probe: a part of this project's own, named as "type": "./probe"
...
```

## Judge the source

- Best is the maker of this exact part, its datasheet first and then its board files. A shop page comes last.
- Match the full part number, with the package letters at its end.
- When a sheet's text and drawing disagree, trust the drawing. One name can cover several generic modules, so ask the user to measure theirs.
- Do not sign in or get past a block. Use another source, or ask the user.
- Read the licence before you share a file someone else made. Link to a PDF, never copy it.

## Values

- Each value of an engine model has a `source`. It is a sheet listed in `docs` and the place in it, arithmetic on the sheet, or an `estimate` that says what it rests on. Never write an estimate as if the sheet gave it.
- After a copy, change each field the reply lists.
- Read every number against the sheet again at the end. orbe cannot tell 32 A from 320 A.
- `open` lists your part's own pins that a board leaves unused, as in `"open": ["AREF", "A6"]`.

## The 3D model

A pin with a lead number needs both files, named by the file's `part`. A part whose `pins` all name pins of its `parts` needs neither, and its board is not drawn. A `.glb` alone draws it.

- `<name>.glb` is in metres. It has one root node with no mesh and only `"rotation": [-0.7071068, 0, 0, 0.7071068]`. Every shape sits under that root, with Z up and the bottom of the body at z = 0. Leads go below it. A piece that moves is a node of its own.
- `<name>.anchors.json` is `{ "anchors": [{ "lead": 1, "at": [0, 0, -3], "axis": [0, 0, -1], "kind": "leg" }] }`, in mm, with one entry a lead. `at` is the lead's tip, `axis` points out of the part along it, and `kind` is `leg`, `pad` or `socket`. Wires and holes use this file, not the GLB.

Aim for a model the user recognises as the part in their hand. Copy both files from a catalog part in the same package. If there is none, convert the maker's 3D file, if its licence allows it. Else look at photos of the real part and draw what you see, at the sheet's sizes. Print the pin names the real part shows, on the side they are on, since a person wires by them.

## Prove it

Run `orbe check`, which names each file that does not match. `orbe part ./probe` prints the model's size to compare with the sheet. Look at `orbe render`'s picture. Then write a test that reads the part's output at two inputs and compares it with numbers from its sheet.
