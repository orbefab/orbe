---
name: draw-part
description: Draw or improve how a catalog part looks, with its model.py, printed pin names, chip marks, colours and level of detail, and the helpers in packages/cad. Use for any change to a part's 3D model. Not for a part's values or card text (write-part) or how the viewer lights a scene.
metadata:
  internal: "true"
---

# Draw a part

Someone holds the real part next to the screen. They should know at once that it is the same one, and find the right pin or hole. Draw what helps with that and leave out the rest, since every triangle costs time on a computer with no graphics card.

## What to draw

| Draw | Leave out |
| --- | --- |
| The outline, and each large piece at its true size and place | Copper tracks, vias, printed outlines round small parts |
| Every printed pin name, where the board prints it | A chip's date code, logos, small print |
| A chip's number, and its pin 1 mark | Rounded edges, pointed pins |
| Solder at a header's pins | Ridges on a plug, notches between header pins |
| Colours of the board, plugs, buttons and LEDs | Photos as textures, see-through plastic |
| Whatever tells two versions of the board apart | Anything seen only from underneath, unless a pin name is there |

A part that already has all of the left column needs no change. Say so and go on.

## Where it comes from

- Take sizes from the sheet's drawing, and mark a guessed size `# verify`.
- Take names and places from the maker's drawing, or from two photos of the same version from different sellers. A photo is only looked at and never goes into the repo.
- Leave out a name you can't read or place. A wrong name sends a wire to the wrong pin, and a missing one doesn't.
- Write a name as the board prints it. Where that differs from the name in `pins`, keep both as they are.

## How to draw it

- Use `packages/cad` first: `tht`, `ic`, `chip` and `header` for bodies and leads, `color` for surfaces, `mark.lines` for a board's names, `ic.label` for a chip's number, `header.solder` for joints. Add a helper only when two parts use it.
- Draw in mm, with +Z up and the seating plane at z = 0. Only leads go below it, since a body there would sink into the board.
- Write one `glb.Anchor` per lead in `pins`, numbered from 1, at the lead's tip, with `kind` `leg`, `socket` or `pad`. The viewer seats and wires the part by these tips. Name each node that `view` and `joints` name.
- Put lead 1 where the drawing puts it, and say in the docstring which lead sits on which side. No check sees a mirrored part.
- Use few colours. The build joins everything that no lead, `view` or `joints` names into one mesh per colour, and a hundred separate pieces slow the view more than a thousand triangles do.

## Check it

1. `scripts/model.sh <id>` builds the model and checks it, its size limit and names that touch included. Rebuild only the parts you changed, and commit what it writes, since CI never builds a model. [A part's 3D model](../../../docs/registry.md#a-parts-3d-model) lists the checks.
2. `scripts/part-pictures.sh <id>` puts main's model and the new one in one picture, main's on top. Read the picture next to the drawing or photo, and answer three things: does each name sit at its own pin, is pin 1 at the right corner, can you read the names close up.
3. A change of looks moves no pin. `git diff` shows no change in `<id>.anchors.json`, and `orbe check` says the same as before on every Block that places the part.
4. After a change in `packages/cad`, commit and run `scripts/check-assets.sh`, since it can move every part.
5. The version goes up once, when the drawing is finished. [write-part](../write-part/SKILL.md) says how.
