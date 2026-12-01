# orbe: page

Load this when someone watches the 3D page, or a knob turns.

## Watching

`orbe open --headed` opens the scene and a page in the default browser. A person watches it in 3D and clicks its buttons. When a viewer is already connected, it prints the address and opens no browser. `orbe show` opens the page on a session that already runs. `--no-browser` prints the address and opens no browser. It is for a script or a remote shell.

`orbe open` again reloads the scene and firmware, restarts at t = 0 and keeps the address, including while you debug a page someone watches. Never `orbe close` and reopen to refresh or to restart. `orbe close` ends the session and its address. Close only when no one watches the page.

Only this machine can open the page. From another, `ssh -L <port>:127.0.0.1:<port>` and open `http://127.0.0.1:<port>/` with the same `#t=` key. The address holds the session's key. Paste it in your reply. Give it only to the user of this machine, and do not share it beyond this machine.

Several pages can watch one session. `orbe close` ends them. A click is `press`. Letting go is `release`. While paused, a click changes no pin. The firmware runs only as time moves.

A session opens paused. Run `orbe play` before you hand over the page. Time then runs at real speed until `orbe pause`, a `step` that runs, the 2-hour stop or a fault. It uses the CPU while it runs. `play` reports nothing as time runs. `orbe pause`, or the next `orbe step`, lists what changed while playing, including what the user did on the page.

Tell the user the page plays for 2 hours, then stops, and the session ends an hour later. `orbe close` ends it sooner.

`show` failing with "this orbe was built without the viewer page" means this `orbe` has no page. Tell the user to rebuild `orbe`.

The page's glow is the mean current since the last frame, so a PWM-dimmed LED glows at its average. With no `layout`, the page puts the parts in a row. Load `orbe skills get breadboards` to seat them.

When you can see the page, check that no wire runs through a part and that parts sit near the pins they use, and move whatever is in the way.

## A servo

`get @servo` and `get @servo.angle` read the shaft in degrees, and the page turns the horn to it. On `servo-sg90`, 0.5 ms is 0° and 2.4 ms is 180°, a 3.3 V signal counts as high, a pulse past those stops clamps, and when the pulses stop the horn stays where it is.

## A knob

`set` turns a knob while the session runs. It changes only a param `orbe part` says `set` changes, inside its range. The next `step` solves with it, so the wiper's voltage and the sketch's `analogRead` move. `orbe get @pot1.position` reads it. `position` is the share of the track from `a` to the wiper, and clockwise moves the wiper toward `b`. On a `joystick-ky023`, move its axes with `set @joy.x.position` and `set @joy.y.position` (or the page's sliders), and click the thumbstick cap or call `press @joy.sw` for the push button. On a `keypad-4x4`, click any key cap or call `press @pad.k1` (and `k2..k9`, `k0`, `ka..kd`, `kstar`, `khash`).

This wiper feeds A0, and D13 lights over half scale.

```text
open
set @pot1.position 0.8
step 100ms
expect @led1 lit
```

```bash
# turn the knob to 0.8 and let the sketch read it
orbe set @pot1.position 0.8
orbe step 100ms
orbe expect @led1 lit
```
