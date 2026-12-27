# orbe: testing

Load this for a test file, the build verdict, accepting a warning, when a step or a set lands, a session or its page. `orbe skills get core` has the check loop and one test.

## Test files

A test is `tests/<name>.test`. Each line is a live command without `orbe`. `#` starts a comment. `"..."` holds spaces. Inside quotes only `\"` and `\\` escape, so a test cannot name a line ending. To tell lines apart, print text only one line has, such as `led=on`. `open` alone opens `scene.jsonc`.

`orbe test` runs every `tests/*.test`, each in a fresh session, and stops a file at its first failed line. `orbe test -v` prints each command and its reply. It leaves a session from `orbe open` running and ignores `ORBE_SESSION`.

Take an expected value from what the project should do. One copied from the simulation's own output only agrees with itself.

A screen that differs from its file prints `CHANGED`, or `NEW` when none is saved. Open the picture it names. A saved screen passes whatever it shows, so look first. If right, run `orbe test --accept tests/hello.screen`. Say which screens changed.

`--json`, `--session`, `--help` or `-h` on a line is `usage`, except where the command reads text, as [Sessions](#sessions) says. A test refuses `play` and `pause`.

## Conditions

`expect` and `step --until` take the same conditions. `orbe part <id>` names what a part reads.

- `@led1 lit`, `@led1 dim`, `@led1 off`.
- `@nano.D13 high`, `@nano.D13 low`.
- `@relay closed`, `@relay open`, a relay contact.
- `@disp.digit 8` on a 7-segment display, or `blank` when none of a to g glows. A dim segment counts, and the decimal point stays out. A new digit reads within 1 ms. Another pattern names the glowing segments.
- `@led1 rgb(255,0,0)` or `off`, an addressable LED's latched colour. `#` starts a comment, so a colour is never hex. In a shell, `orbe expect @led1 'rgb(255,0,0)'`.
- `@oled.display.screen lit` or `off`, or `@oled.display.screen shows tests/hello.screen`, which compares each dot with that file. `shows one of tests/a.screen tests/b.screen` passes when any fits.
- `@lcd.display.screen pixel 30 30 rgb(255,0,0)`, the colour of the glass pixel at column 30 and row 30, counted from 0 at the top left as the page shows it.
- `@lcd.display.screen shows tests/hello.rgb565` compares each pixel's colour. A `.screen` holds only lit and dark dots.
- `@lcd.text contains "Hello"`, `@lcd.text line 0 "Hello"`, `@lcd.text blank`, or `@lcd.backlight lit`. `orbe get @lcd` prints the visible lines.
- `@matrix lit`, `@matrix off` or `@matrix shows tests/matrix.screen` on an LED matrix. `orbe get @matrix` prints its bitmap.
- `@sd.card file log.csv contains "3,9"`, a file on an SD card, by its path there. `orbe get @sd.card` lists the files, `orbe get @sd.card log.csv --out log.csv` takes one out, and `orbe get @sd.card --out saved/` all of them. `orbe set @sd.card out` pulls the card, and `in` puts it back.
- `@led1.i > 5mA`, `@nano.D2 < 1V`, `@bz.hz > 400Hz`, `@servo.angle > 60deg` or `@motor.rpm > 3000rpm`, with `<`, `<=`, `>` or `>=`. In a shell, `orbe expect @led1.i '>' 5mA`.
- `serial contains "text"`, in the last 64 KiB one port sent. `serial not contains "text"` holds while no port sent it. `@left.serial contains "text"` and `orbe get @left.serial` read one board.
- `@board.wifi connected`, `network contains "sntp board"`, `network not contains "text"` and the other Wi-Fi conditions. Load `orbe skills get wifi`.
- `no diagnostics`, no warning that nothing accepted. `warning rating.voltage @lcd.VCC`, that code on that pin, quantity or part, or a part inside it. A chip warning can come a step late, 10 ms by default, a floating input's 60 ms. Step past it.

## Warnings and the verdict

`orbe test` judges each warning a test saw by its group.

- A build problem, such as a floating input, a protocol error or a part past its rating, fails the test unless the scene accepts it or the test expects it.
- A margin warning passes. The warning prints the fix, the odds and the first sign of trouble.
- An orbe limit, something orbe does not run or model, passes as not fully checked, `expect no diagnostics` too. A run one ends prints `STOPPED (orbe cannot run this)` and exits 1.
- A solver error ends the run and fails it.

A test that provokes a warning on purpose has `expect warning <code> @<pin>`, for that test only. `chip.protocol`, `net.slow_edge` and `net.undriven` take the rule the message names after the code, and an accept takes it as `"rule"`.

A choice the maker made is accepted on the scene's part, as `"accept": [{ "warning": "rating.voltage", "pin": "VCC", "why": "<the maker's reason>", "up_to": "5.25V" }]`. `pin` is what the warning prints after the part's name, such as `D13` or `red.i`. It never covers a pin the scene wires to it. A reading past `up_to` is a problem again. An accepted warning prints `accepted` and passes `expect no diagnostics`.

`orbe test` ends with one verdict per scene. `clean` means an `expect` or a `step --until` read all that lights, shows, moves, sounds or switches, with no failed or timed-out test, problem, scene accept, expected or margin warning, orbe limit or edited catalog part. `led1 never checked` names an unread part. Offer the user to test those parts. An input no test drove and a board's own accept stay clean.

`not fully checked` says orbe left something out, such as a wired part with no model, or a sketch the run was too short to start. Tell the user what those lines name. A `seen` line is a fact, such as an LED that only saw reverse voltage. A `project` line names a part from outside a catalog, with how many of its values are estimates. The last line gives the hashes it judged. `orbe sheet` opens with the last verdict. In `--json`, `data.verdicts` holds each fact as a field.

A reading held within 10% of a limit of a part you place, or a board part you feed, prints `near` in `step` and the verdict and stays clean. So does a passing `expect` within 10% of its threshold, unless another makes a range with it. `orbe sheet` gives their fixes.

## Time

- `orbe step <duration>` takes `ps`, `ns`, `us`, `ms`, `s` or `min`. It lists every LED change, serial line and warning, with times in ms, then how many edges each pin made, then each LED's `brightness`, a board's own LEDs only when they changed. `--edges` lists the edges, and `--edges=nano.D13,nano.D2` only those pins'. `orbe pause` lists what `play` ran the same way.
- An input lands at the session's time or later, and the reply gives that time. A live session can land it up to one engine step late. In `orbe test`, each `press`, `release` and `set` lands at the time its line runs, unless it follows a `step --until`.
- A world `set` drops that quantity's later scheduled steps, even when its value is already in force. The reply then says `already` and how many steps it dropped.
- `step --until` reads the condition now and takes no time when it holds. A pin condition stops 1 ps after the edge. `@led lit` and `@led off` follow a 20 ms average, so a timing-sensitive test waits on the driving pin instead. Other conditions are read every 1 ms, so the reply says `by 106ms`.
- A serial byte reaches the session when its stop bit ends.
- A session stops at 2 hours. Reads still work, and inputs and steps fail with `ended` or `past_stop`. `orbe open` restarts.

## Bounce

A catalog switch bounces after each `press` and `release`, for the `bounce` its card gives. Step past that time before an `expect` on what the input did. The next input lands after it too. In the scene, `"bounce": "1ms"` on the part sets it and `"bounce": null` turns it off. A sketch that counts one press as several does the same on the bench, so it needs a debounce.

## Sessions

`orbe open` starts a background process, and later commands talk to it. It runs on after you finish. It ends on `orbe close`, 10 minutes after the last page and the last command, or after 1 hour with no command unless a page shows it playing.

The session name comes from the project folder, the nearest one up with `orbe.jsonc`, else with `scene.jsonc`, so its `tests/` shares it. Outside a project it comes from the git repository's root, else the current folder. Another scene opened there gets a session of its own, and a command with no `--session` reaches the scene opened last. `--session <name>`, or `ORBE_SESSION=<name>`, picks another by a name that counts in this project only. `orbe close --all` closes this project's sessions and names those of other projects.

To test by hand while someone watches, run `orbe open --session hand`, then put `--session hand` on every command. One without it reaches the watched session. The two share no time or inputs. Each keeps the build it opened until its own `orbe open`, so try edits in the second and reload the watched one once. End with `orbe close --session hand`.

A command sent while a `step` runs waits for it. Ctrl-C during a long `step` stops it, and the session stays paused where it got.

With `--json`, a command prints `{"ok": true, "data": {...}}` or `{"ok": false, "error": {"code", "message", "hint"}}`. A live command adds `session`, `t_ms`, the session's time in ms, and `state`, which is `paused`, `playing`, `stopped`, `faulted` or `closed`. A failed `check` or `open` lists each finding in `data.diagnostics`.

A flag such as `--json` counts wherever the command reads no text. A word where it reads text is that text, even one that starts with `-`. That is the one word right after `contains`, an LCD line's text, an MQTT topic and payload a command needs, and a `set` value. So `orbe expect serial contains --json` looks for `--json`, and `orbe expect serial contains -- --json` looks for `--` and prints JSON. `orbe get network.mqtt` reads the whole broker without a topic, so a flag after it is a flag. Put a topic that starts with `-` after `--`. A lone `--` anywhere else ends the flags, `step`'s `--until` and `--timeout` too. Flags before the command's first word always stay flags.

## The page

Run `orbe open --headed` once, before testing, when someone will watch the page, such as a user who asks to see the circuit or works with you as you go, whether or not you changed the layout. Skip it when the user does not want the page or nobody watches, as in a script. Later edits reload in place with `orbe open`, which pauses the page at t = 0 and undoes the user's turns, so `orbe play` after it. One that fails leaves the old build playing.

`orbe open` ends with the address of a 3D page, and `--headed` also opens it in the default browser, unless a viewer is connected. `orbe get` alone prints every part's state, the serial text, the warnings and that address. A click on a button is `press`, and letting go is `release`, at least 80 ms later. A drag on a potentiometer, an encoder or a joystick's stick is the `set` of its param, and a joystick springs back when let go. Hover a part to read its `@` name. While paused, neither changes a pin.

From another machine, run `ssh -L <port>:127.0.0.1:<port>` and open `http://127.0.0.1:<port>/` with the same `#t=` key.

`orbe play` runs time at real speed and uses the CPU. `orbe pause`, or the next `orbe step`, lists what changed while playing, including what the user did on the page.

The page's glow is the mean current since the last frame, so a PWM-dimmed LED glows at its average. With no `layout`, the page puts the parts in a row.

`orbe set @pot1.position 0.8` turns a knob or another live param, and the next `step` solves with it.

## Errors

| Code | What to do |
| --- | --- |
| `step_timeout` | A `step` ran 30 s of wall time and stayed paused where it got. Run the `orbe step` in the hint. In `orbe test` the limit is 120 s, and that test prints `TIMEOUT`, counted apart from the failures. `--step-timeout` raises the limit. |
| `cancelled` | Ctrl-C, or `orbe close`, stopped a `step`. Step again, or `orbe open` after a close. |
| `faulted` | The engine stopped the session. Fix what the message names and run `orbe open`. |
| `stopped` | The run reached something orbe does not run, such as an instruction or a setting. The build may be right. Say what orbe could not check. |
| `session_crashed` | The session's process died, with exit code 4. Run `orbe open` again. The message names its `.crashed` log when it left one. |
| `not_settable`, `wrong_setting` | `press` and `release` work only on a switch or a touch controller, and `set` only on a world quantity or a live param. The hint names the live ones. |
