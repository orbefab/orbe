---
name: draw-part
description: Draw or improve how a catalog part looks, with its model.py, printed pin names, chip marks, colours and level of detail, and the helpers in packages/cad. Use for any change to a part's 3D model. Not for a part's values or card text (write-part) or how the viewer lights a scene.
metadata:
  internal: "true"
---

# Draw a part

Someone holds the real part next to the screen. It should look like the same one at once, and they should find the right pin or hole on it.

## What to draw

Look at photos of the real part and draw what you see on it, from above, from the sides and from below, since the view turns under a board too. A module may have 8,000 triangles and 250 kB, and most need less. Use that room. When a part has more to show than fits, this is the order that counts.

1. The outline, and each large piece at its true size and place.
2. Every printed pin name, where the board prints it, and the pin 1 marks.
3. Whatever tells two versions of the board apart, and the numbers on the chips.
4. The true colours, and metal where metal shows, such as solder at the pins and under the small parts, and gold round and inside the holes.
5. What makes a bare board look made. That is the codes on the small parts, the copper lines that show through the paint, the small drill dots and the maker's other print.

These cost much and nobody sees them. Leave out rounded edges, pointed pins, ridges on a plug, notches between header pins, a chip's date code, photos as textures and see-through plastic.

## Where it comes from

- Take sizes from the sheet's drawing, and mark a guessed size `# verify`.
- Take names and places from the maker's own files first, since they are exact. Many makers publish a board's design files or a drawing with sizes. Read sizes, places and names from them, and draw the board yourself. With no such file, use two photos of the same version from different sellers. Neither a photo nor a maker's file goes into the repo.
- Print only names a photo or the maker's drawing shows, on the side they are on. Leave out one you can't read or place. A wrong name sends a wire to the wrong pin, and a missing one doesn't.
- Write a name as the board prints it. Where that differs from the name in `pins`, keep both as they are.

## How to draw it

- Use `packages/cad` first: `tht`, `ic`, `chip` and `header` for bodies and leads, `color` for surfaces, `mark.lines` for a board's names, `ic.label` for a chip's number, `header.solder` for joints. Add a helper only when two parts use it.
- Draw in mm, with +Z up and the seating plane at z = 0. Only leads go below it, since a body there would sink into the board.
- Write one `glb.Anchor` per lead in `pins`, numbered from 1, at the lead's tip, with `kind` `leg`, `socket` or `pad`. The viewer seats and wires the part by these tips. Name each node that `view` and `joints` name.
- Put lead 1 where the drawing puts it, and say in the docstring which lead sits on which side. No check sees a mirrored part.
- Use few colours. The build joins everything that no lead, `view` or `joints` names into one mesh per colour, and a hundred separate pieces slow the view more than a thousand triangles do.

## Check it

1. `scripts/model.sh <id>` builds the model and checks it, its size limit and names that touch included. Rebuild only the parts you changed, and commit what it writes, since CI never builds a model. [A part's 3D model](../../../docs/registry.md#a-parts-3d-model) lists the checks.
2. `scripts/part-pictures.sh <id>` puts main's model and the new one in one picture, main's on top, each with its underside last. Read the picture next to the photo and write down what the photo shows and yours doesn't. Then draw it or say why not. Each name sits at its own pin, pin 1 is at the right corner, and the names can be read close up.
3. A change of looks moves no pin. `git diff` shows no change in `<id>.anchors.json`, and `orbe check` says the same as before on every Block that places the part.
4. After a change in `packages/cad`, commit and run `scripts/check-assets.sh`, since it can move every part.
5. The version goes up once, when the drawing is finished. [write-part](../write-part/SKILL.md) says how.
