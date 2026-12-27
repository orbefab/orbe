# orbe: build instructions

`orbe sheet` gives the facts, `orbe draw` the pictures, and `orbe pack` one file to open, print or send. You decide the steps, their order and the words. Run `orbe test` first, so the sheet opens with the build's verdict.

## Facts

Copy every hole from `orbe sheet --only wiring`, never from memory or from `scene.jsonc`. `--out wiring.md` writes them whole.

```console
$ orbe sheet --only wiring
...
  bottom + rail: nano.5V, used at columns 11 to 20
...
  bands: red red brown gold with four, or red red black black brown with five
  either way round is right
...
  led1: anode in c29 (longer leg), cathode in c30 (shorter leg)
...
  w1 orange: a12 (nano.5V) to bottom + rail at 11, carries nano.5V
...
```

- Column 1 is on the left and row a at the bottom, on the page as in every picture. A real board prints no `W` or `X`, so write "bottom + rail". Any hole of a rail will do.
- A rail of a full-size board that says `on both halves of the board` crosses the middle. Some boards cut their rails there, so have the reader check theirs, and bridge the gap if it is cut.
- A shop line says when its link shows another value than the build needs. Pass that on.

## Pictures

```console
$ orbe draw --out leds.png --show led1,r1 --fade nano
leds.png: 720 by 394
  r1: a in d25, b in d29
  led1: anode in c29, cathode in c30
Pale: nano
Left out: usb, btn1, r2, w1-w6
Left off the edges, with no room at this width: the column numbers but each fifth.
$ orbe draw --out wires.png --show w1-w4 --fade parts --number w1-w4 --number-from 3
...
  w1 orange: a12 to bottom + rail at 11, number 3
...
```

With no `--show` the picture holds the whole scene, so `orbe draw --out done.png --view angle --no-labels` shows the finished build. With `--number`, the wires in a picture and in the table beside it carry the same numbers, and `--number-from` carries on from the last picture. `--view angle` shows which way a part faces, which a picture from above does not. `--crop` frames a few parts close. The command names a wire that another thing hides and a label it left out. Labels keep their size in pixels, so the default 720 shows them small. `--width 540` reads well in print and on a phone, and 400 suits a whole board on a phone. Look at each picture before you use it.

## The page

`orbe pack --start page` writes `page/page.html` and `page/style.css`, which show one of each thing the style draws. Draw the pictures into `page/`, write the page, then `orbe pack page/page.html --out build.html`.

What helps a person build it right the first time:

- Build in parts, with a test after each. Power and the board first, then one thing that lights or prints, then the rest. To draw or test the build as one step leaves it, copy the scene to `step2.jsonc` and leave out the lines of what comes later. `orbe draw step2.jsonc --out step2.png` draws it, and a test in `tests/` that starts with `open step2.jsonc` runs it. Its wires are numbered anew.
- At each test, say what to expect. Give the voltage at a hole a meter can reach. `orbe open`, `orbe step 100ms` and `orbe get @bb.a12` read one.
- Say when USB and a battery go in and when they come out. No wire moves with power on. Before the first power, a meter that beeps steadily between a + rail and its - rail has found a short.
- Give each hole in words beside the picture, with the part or the wire's two ends in the same line.
- Never write orbe's own names, such as `r1`, `w3` or `nano.D13`, for a beginner. Say "the 220 ohm resistor", "wire 3" and "pin D13".
- Give the board to pick and the way to load the program, as `Program` in the facts has them, with what to try when the upload fails.
- Say which metal tabs are live, and pass on each note under `Look at the real part`.
- Keep it short. Leave out anything the reader does not need to build, test or use the project.

`orbe pack` does not check your words. Compare the page with `orbe sheet --only wiring` once more, leg by leg and wire by wire. Then look at the packed file about 390 pixels wide, and printed to PDF.
