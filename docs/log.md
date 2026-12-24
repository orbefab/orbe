# The log

orbe can keep a log of what it did in a project, so that you can read later how the work went. It is off until you turn it on. It stays on your computer, and orbe never sends it.

```sh
orbe log on       # keep a log of this project
orbe log          # print it, oldest first
orbe log 12       # print entry 12 whole
orbe log off      # stop; what is there stays
```

`ORBE_LOG=1` in the environment keeps a log in every project. While it is set, `orbe log off` cannot stop the log, and says so. `--json` prints the same as JSON.

## What it keeps

- Each command as typed, with when it ran, how long it took, its exit code and its whole answer. The answer is whole even when it was sent to `/dev/null`, cut by `head` or too long to print. A command that was killed shows as `cut off`, without its answer.
- What a person does on the 3D page: a press, a slider or a joystick moved, play and pause. A press from down to up is one entry, and so is a drag. Turning the camera is none.
- The scene, the part files, the tests and the sketch, as each command found them. A content is kept once. `orbe log` shows what changed between two commands. A sketch outside the project's folder is kept only when a file in the folder includes it.
- Each picture orbe wrote. Of a built image it keeps the name, the size and a hash.

It does not keep a file over 1 MB, the 3D models, or `orbe log` itself.

## Where it is

The log is the folder `.orbe/log` in the project, which git ignores and only you can read. The first line of `orbe log` prints its path. To delete the log, delete that folder. That also turns it off, unless `ORBE_LOG` is set.

With `ORBE_LOG=1`, a command that runs in no project is kept in `~/.config/orbe/log`, or in `~/Library/Application Support/orbe/log` on a Mac. The first command in a project there, or in a folder below, moves what ran in the last day into the project's log. The rest stays there until you delete it.

A log holds at most 100 MB and 10,000 entries, which is weeks of work. Past that the oldest entries go, and `orbe log` says so. When orbe cannot write the log, it says so once on stderr, and the command runs as always.

## Passwords

orbe writes `[hidden]` in place of each Wi-Fi password it finds:

- each password in the scene's `network`
- a value given to a name such as `password`, `WIFI_PASS` or `psk`, in a file, an argument or an answer
- in a project with a Wi-Fi board, each text of 8 to 64 characters in the sketch, whatever its name, unless the sketch prints, draws or publishes it right there

So some harmless texts are hidden too, such as an MQTT topic. Some passwords still get through:

- one that no file of the project holds, such as one an old image still prints
- one the sketch builds from short pieces or from numbers
- one written straight into a `Serial.print`
- one on a screen in a picture
- the sample `breadboard` of orbe's own Blocks, outside quotes

It looks for Wi-Fi passwords only. A longer key or a token may stay. Read a log before you give it to someone.
