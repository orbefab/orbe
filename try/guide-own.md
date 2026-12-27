# Things to take hold of in the 3D scene

A person can try your circuit in the page by moving a thing in the 3D scene, such as a door in front of a distance sensor. You put it there with one file, `things.jsonc`, beside `scene.jsonc`. You build the thing from simple shapes, say how it moves, and which input follows it from which value to which.

```jsonc
// A door alarm: the door swings shut and presses the button `btn`.
{
  "format": 1,
  "things": {
    "door": {
      "at": "@btn",
      "still": [{ "cylinder": [5, 52], "at": [0, -52, 26], "color": "dark wood" }],
      "moving": [
        { "box": [40, 3, 44], "at": [24, -52, 27], "color": "#4d7a5a" },
        { "ball": 6, "at": [38, -56, 27], "color": "wood" },
      ],
      "moves": { "turn": [-80, 0], "about": [0, -52, 0], "axis": "z" },
      "sets": { "input": "@btn", "from": false, "to": true },
    },
  },
}
```

The name before the colon is yours, and the page shows it. Give each input one thing.

## What to write

- `at`: where the thing's own zero is. A part, such as `"@us"`, puts it on the bench right under the sensor's face: x goes the way the sensor looks, y to the left of that, z up. For a sensor that looks up, x goes right and y to the back. Or a place in the scene, such as `[0, -60, 0]`. All lengths are in mm, and the bench is z = 0.
- `still` (may be left out) and `moving`: lists of shapes. `at` is a shape's middle, `turn` its degrees about x, y and z. `color` is `"#b8432f"`, `"wood"`, `"dark wood"` or `"glass"`.
  - `{ "box": [x, y, z], "round": 2 }`, `{ "ball": width }`, `{ "cylinder": [width, length] }`, which stands along z
  - `{ "plate": [x, y], "text": "OPEN" }`, a flat sign 1 mm thick, or `{ "text": "OPEN", "size": 8 }`. Both lie face up. `"turn": [90, 0, 0]` stands them up.
- `moves`: one of these, from its first end to its second.
  - `{ "line": [[20, 0, 0], [120, 0, 0]] }` slides what is `moving` from one place to the other. A shape's own `at` counts from there.
  - `{ "turn": [0, 90], "about": [0, 0, 20], "axis": "y" }` turns it about a point, in degrees.
  - `{ "places": [[0, 0, 0], [40, 0, 20]] }` lets it rest at one of two places only. A place may be `{ "at": [40, 0, 0], "turn": [0, 0, 90] }`.
- `sets`: the `input`, as `orbe set` or `orbe press` names it, such as `"@us.distance"`, `"light"` or `"@btn1"`, and its value `from` the first end `to` the second, in the same unit. For a button it is `false` and `true`. For a motion sensor leave both out: it is on while the thing moves.
- `handle`, if there is nothing good to hold: `"slider"` puts a small slider on the bench that moves the thing, and `"ball"` puts a ball on the thing.

## Good to know

- The scene's own value has to lie between `from` and `to`, since the thing starts there. Light, temperature, humidity and pressure need a line in `scene.jsonc`, such as `"world": { "light": 300 }`.
- A tilt sensor needs no thing. A person takes the build itself and leans it.
- Make what moves 20 mm or larger, keep it out of the parts, and leave some of it in sight at both ends.

## Check it

```sh
node check.mjs <project folder>
```

It lists the sensors with their height, and what each thing changes. For anything wrong it says what would be right. Change the file until it says `things.jsonc is right.`
