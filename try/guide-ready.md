# Things to take hold of in the 3D scene

A person can try your circuit in the page by moving a thing in the 3D scene, such as a hand in front of a distance sensor. You put it there with one file, `things.jsonc`, beside `scene.jsonc`. You name a ready-made thing and the sensor it is for. orbe draws it, places it and knows what it does to the sensor.

```jsonc
// A greeting: the motion sensor `pir` feels a hand go by.
{
  "format": 1,
  "things": {
    "hand": { "ready": "hand", "at": "@pir" },
  },
}
```

The name before the colon is yours, and the page shows it. Give each input one thing.

## The four things

| `ready` | What it changes | Where it goes |
| --- | --- | --- |
| `"hand"` | distance, light, motion or temperature | to the sensor and away from it. Over a light sensor it makes shade. At a motion sensor it goes past. On a temperature sensor it warms. |
| `"wall"` | distance | stands on the bench, to the sensor and away. The sensor has to look sideways. |
| `"box"` | distance, light or motion | as the hand does |
| `"sun"` | light | up an arc over the build, from night to day |

## What to write

- `ready`: one of the four.
- `at`: the sensor's name in `scene.jsonc`, with an `@`.
- `from` and `to`: the reading at both ends, in the unit `orbe set` takes. Distance is in metres, light in lx, temperature in °C. `from` is with the thing at the sensor, or the sun at its lowest. `to` is with it farthest away, or the sun at its highest. Without them the thing covers all the sensor can read. A motion sensor takes neither: it is on while the thing moves.
- `handle`, if there is nothing good to hold: `"slider"` puts a small slider on the bench that moves the thing, and `"ball"` puts a ball on the thing.

```jsonc
"palm": { "ready": "hand", "at": "@tmp", "from": 34, "to": 21, "handle": "slider" }
```

## Good to know

- Choose `from` and `to` around what your program answers to. If it does something below 20 cm, 0.03 to 0.6 is easier to use than 0.02 to 4.
- The scene's own value has to lie between them, since the thing starts there. Set it in `scene.jsonc`, such as `"distance": 0.5` on the sensor.
- Light, temperature, humidity and pressure belong to the whole scene. `scene.jsonc` needs them, such as `"world": { "light": 300 }`.
- A tilt sensor needs no thing. A person takes the build itself and leans it.
- Leave the bench free in front of a sensor that looks sideways, and the air above one that looks up.

## Check it

```sh
node check.mjs <project folder>
```

It lists the sensors, and what each thing changes. For anything wrong it says what would be right. Change the file until it says `things.jsonc is right.`
