# orbe: testing

Load this to write a test file, to read the build verdict or accept a warning, to know when a step or a set lands, to keep a session or show its page, or for a session error. `orbe skills get core` has the check loop and one test.

## Test files

A test is `tests/<name>.test`. Each line is a live command without `orbe`. `#` starts a comment. `"..."` holds spaces. Inside quotes only `\"` and `\\` escape, so a test cannot name a line ending. To tell lines apart, print text only one line has, such as `led=on`. `open` alone opens `scene.jsonc`.

`orbe test` runs every `tests/*.test`, each in a fresh session, and stops a file at its first failed line. `orbe test -v` prints each command and its reply. A session from `orbe open` keeps running, untouched. `orbe test` ignores `ORBE_SESSION`. A failure prints the line, what was expected and what it saw.

`--json`, `--session`, `--help` or `-h` on a line is `usage`, except where the command reads text, as [Sessions](#sessions) says. A test refuses `play` and `pause`.

## Conditions

`expect` and `step --until` take the same conditions. `orbe part <id>` names what a part reads.

- `@led1 lit`, `@led1 dim`, `@led1 off`.
- `@nano.D13 high`, `@nano.D13 low`.
- `@relay closed`, `@relay open`, a relay contact.
- `@disp.digit 8` on a 7-segment display, or `blank` when none of a to g glows. A dim segment counts, and the decimal point stays out. A new digit reads within 1 ms. Another pattern names the glowing segments.
- `@led1 rgb(255,0,0)`, an addressable LED's latched colour. `#` starts a comment, so a colour is never hex. In a shell, `orbe expect @led1 'rgb(255,0,0)'`.
- `@oled.display.screen lit` or `off`, or `@oled.display.screen shows tests/hello.screen`, which compares each row with that file. `orbe get @oled --out tests/hello.screen` saves the rows, `#` lit and `.` dark.
- `@lcd.display.screen pixel 30 30 rgb(255,0,0)`, the colour of the glass pixel at column 30 and row 30, counted from 0 at the top left as the page shows it.
- `@lcd.display.screen shows tests/hello.rgb565` compares each glass pixel with that file, two bytes a pixel in RGB565 with the high byte first, rows top to bottom, and no bytes for a pixel off a round glass. `orbe get @lcd --out tests/hello.rgb565` saves it.
- `@lcd.text contains "Hello"`, `@lcd.text line 0 "Hello"`, `@lcd.text blank`, or `@lcd.backlight lit`. `orbe get @lcd` prints the visible lines.
- `@matrix lit`, `@matrix off` or `@matrix shows tests/matrix.screen` on an LED matrix. `orbe get @matrix` prints its bitmap.
- `@led1.i > 5mA`, `@nano.D2 < 1V`, `@bz.hz > 400Hz`, `@servo.angle > 60deg` or `@motor.rpm > 3000rpm`, with `<`, `<=`, `>` or `>=`. In a shell, `orbe expect @led1.i '>' 5mA`. A test line takes the same quoting.
- `serial contains "text"`, the serial kept since `open`, the last 64 KiB. `snapshot` shows the last 10 lines. `serial not contains "text"` holds while it never came.
- `@board.wifi connected`, `network contains "sntp board"`, `network not contains "text"` and the other Wi-Fi conditions. Load `orbe skills get wifi`.
- `no diagnostics`, no warning that nothing accepted. `warning rating.voltage @lcd.VCC`, that code on that pin, quantity or part, or a part inside it. A chip warning can show up to one engine step late, 10 ms by default, so step that far past its cause first.

## Warnings and the verdict

`orbe test` judges each warning a test saw by its group.

- A build problem, such as a floating input, a protocol error or a part past its rating, fails the test unless the scene accepts it or the test expects it.
- A margin warning passes. Outside its guarantee the part runs as a typical one, and the warning prints the fix, the odds and the first sign of trouble.
- An orbe limit, something orbe does not run, passes as not fully checked. A run one ends prints `STOPPED (orbe cannot run this)` and exits 1.
- A solver error ends the run and fails it.

A test that provokes a warning on purpose asks for it with `expect warning <code> @<pin>`. It covers that test only.

A choice the maker made is accepted on the scene's part, as `"accept": [{ "warning": "rating.voltage", "pin": "VCC", "why": "<the maker's reason>", "up_to": "5.25V" }]`. `pin` is what the warning prints after the part's name, such as `D13` or `red.i`. It never covers a pin the scene wires to it. A reading past `up_to` is a problem again. An accepted warning prints marked `accepted` and passes `expect no diagnostics`.

`orbe test` ends with one verdict per scene. `clean` means no failed test, problem, scene accept, expected or margin warning, orbe limit or edited catalog part. A board's own accept, which its card shows, stays clean. An `exercise` line names the inputs no test drove and the parts no `expect` read. The last line names the orbe version and hashes of the scene, parts and firmware. `orbe sheet` opens with the last verdict. `orbe check` and `orbe close` print a one-line count.

A reading held within 10% of a limit of a part you place, or a board part your wiring feeds, prints `near` in `step` and the verdict and stays clean. So does a passing `expect` within 10% of its threshold, unless another `expect` makes a range with it. `orbe sheet` lists each and each margin warning with its fix.

## Time

- `orbe step <duration>` takes `ps`, `ns`, `us`, `ms` or `s`. It lists every LED change, serial line and warning, with times in ms, then how many edges each pin made, then each LED's `brightness`, a board's own LEDs only when they changed. `--edges` lists the edges, and `--edges=nano.D13,nano.D2` only those pins'. `orbe pause` lists what `play` ran the same way. A reply past 8,000 characters goes to a file, and the reply prints its path.
- An input lands at the session's time or later, and the reply gives that time. A live session can land it up to one engine step late. In `orbe test`, each `press`, `release` and `set` lands at the time its line runs, unless it follows a `step --until`.
- A world `set` drops that quantity's later scheduled steps, even when its value is already in force. The reply then says `already` and how many steps it dropped.
- `step --until` reads the condition now and takes no time when it holds. A pin condition stops 1 ps after the edge. `@led lit` and `@led off` follow a 20 ms average, so a timing-sensitive test waits on the driving pin instead. Other conditions are read every 1 ms, so the reply says `by 104ms`.
- A serial byte reaches the session when its stop bit ends.
- A session stops at 2 hours. Reads still work, and inputs and steps fail with `ended` or `past_stop`.

## Bounce

A switch with `bounce` set bounces inside that window after each `press` and `release`, and the next input lands after the window. With this change to the core scene, a `release` and a `press` with no `step` between land 2 ms apart.

```diff scene.jsonc
-    "btn1": { "type": "tactile-switch-6mm" },
+    "btn1": { "type": "tactile-switch-6mm", "bounce": "2ms" },
```

```console
$ orbe open
opened scene.jsonc at t=0: bb, nano, usb, btn1, r2, r1, led1 (7 scene parts, expanding to 23 engine parts, 36 nets)
...
$ orbe step 100ms
...
$ orbe press @btn1
pressed btn1 at t=100ms; reads show it after t=100ms
$ orbe step --until @led1 lit
t=105ms (from 100ms), @led1 lit by 105ms
...
$ orbe release @btn1
released btn1 at t=105ms; reads show it after t=105ms
$ orbe press @btn1
...
$ orbe step 6ms
...
$ orbe close
closed at t=111ms; this session saw no warnings
```

To read the switch settled, step past the last input's landed time plus the window.

## Sessions

`orbe open` starts a background process, and later commands talk to it. It ends on `orbe close`, or after 1 hour with no command while it is not playing. A page does not keep it alive.

The session name comes from the project folder, the nearest one up with `orbe.jsonc`, else with `scene.jsonc`, so its `tests/` shares it. Outside a project it comes from the git repository's root, else the current folder. Another scene opened there gets a session of its own, and a command with no `--session` reaches the scene opened last. `--session <name>`, or `ORBE_SESSION=<name>`, picks another. `orbe close --all` closes this project's sessions and names those of other projects.

A command sent while a `step` runs waits for it. Ctrl-C during a long `step` stops it, and the session stays paused where it got.

With `--json`, a command prints `{"ok": true, "data": {...}}` or `{"ok": false, "error": {"code", "message", "hint"}}`. A live command adds `session`, `t_ms`, the session's time in ms, and `state`, which is `paused`, `playing`, `stopped`, `faulted` or `closed`. A failed `check` or `open` lists each finding in `data.diagnostics`.

A flag such as `--json` counts wherever the command reads no text. A word where it reads text is that text, even one that starts with `-`. That is the one word right after `contains`, an LCD line's text, an MQTT topic and payload a command needs, and a `set` value. So `orbe expect serial contains --json` looks for `--json`, `orbe expect serial contains -- --json` looks for `--` and prints JSON, and `orbe expect serial contains contains --json` looks for `contains` and prints JSON. `orbe get network.mqtt` reads the whole broker without a topic, so a flag after it is a flag. Put a topic that starts with `-` after `--`. A lone `--` anywhere else ends the flags, `step`'s `--until` and `--timeout` too. Flags before the command's first word always stay flags.

## The page

Run `orbe open --headed` once when someone will watch the page, such as a user who asks to see the circuit or works with you as you go, whether or not you changed the layout. Skip it when the user does not want the page or nobody watches the run, such as a script or a scheduled job. Later edits reload in place with `orbe open`.

`orbe open --headed` opens the scene and a 3D page in the default browser. When a viewer is already connected, it prints the address and opens no other tab. `orbe show` opens the page on a session that runs. `--no-browser` prints the address and opens no browser, for a script, a remote shell or an app with its own viewer. A person watches it and clicks its buttons. A click is `press`, and letting go is `release`. While paused, a click changes no pin.

Only this machine can open the page. From another, run `ssh -L <port>:127.0.0.1:<port>` and open `http://127.0.0.1:<port>/` with the same `#t=` key.

`orbe play` runs time at real speed and uses the CPU. `orbe pause`, or the next `orbe step`, lists what changed while playing, including what the user did on the page.

The page's glow is the mean current since the last frame, so a PWM-dimmed LED glows at its average. With no `layout`, the page puts the parts in a row.

`set` turns a knob or another live param while the session runs, and the next `step` solves with it. This wiper feeds A0, and D13 lights over half scale.

```bash
# turn the knob to 0.8 and let the sketch read it
orbe set @pot1.position 0.8
orbe step 100ms
orbe expect @led1 lit
```

## Errors

| Code | What to do |
| --- | --- |
| `ended` | The session reached its 2-hour stop. Reads still work. Run `orbe open` to start again. |
| `past_stop` | A `step` or an input would end past the stop. The hint names the time left. |
| `step_timeout` | A `step` ran 30 s of wall time and stayed paused where it got. Run the `orbe step` in the hint. In `orbe test` the limit is 120 s, and that test prints `TIMEOUT`, counted apart from the failures. `--step-timeout` raises the limit. |
| `cancelled` | Ctrl-C, or `orbe close`, stopped a `step`. Step again, or `orbe open` after a close. |
| `faulted` | The engine stopped the session. Fix what the message names and run `orbe open`. |
| `stopped` | The run reached something orbe does not run, such as an instruction or a setting. The build may be right. Say what orbe could not check. |
| `session_crashed` | The session's process died, with exit code 4. Run `orbe open` again. The message names its `.crashed` log when it left one. |
| `version_mismatch` | Another orbe version started this session. Run `orbe close`. |
| `not_settable`, `wrong_setting` | `press` and `release` work only on a switch or a touch controller, and `set` only on a world quantity or a live param. The hint names the live ones. |
