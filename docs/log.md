# The log

orbe can keep a log of what it did in a project, so that you can read later how the work went. It is off until you turn it on. It stays on your computer, and orbe never sends it.

```sh
orbe log on       # keep a log of this project
orbe log          # print the newest entries that fit, in the order they ran
orbe log all      # every entry
orbe log 12       # entry 12, whole
orbe log off      # stop; what is there stays
```

`ORBE_LOG=1` in the environment keeps a log in every project. While it is set, `orbe log off` cannot stop the log, and says so. `--json` prints every entry as JSON.

The switch belongs to this folder on this computer. A copy, a clone or an unpacked archive of the project starts with its log off, and a folder you rename keeps it on.

## What it keeps

- Each command as typed, with when it ran, how long it took, its exit code and its whole answer. The answer is whole even when it was sent to `/dev/null`, cut by `head` or too long to print. A command that was killed shows as `cut off`, without its answer, and so does one that still ran when the log was turned off.
- What a person does on the 3D page: a press, a drag, a switch, a value typed, play and pause. A press from down to up is one entry, and so is a drag, from where it began to where the hand let go. It is written once the hand lets go. Turning the camera is none.
- The scene, the part files, the tests and the sketch, as each command found them. A content is kept once. `orbe log` shows the changed lines between two commands in few words, and `orbe log <number>` shows all of them. The first command is compared with the files as `orbe log on` found them.
- Each picture orbe wrote.

It does not keep a file over 1 MB, one that is no text, the 3D models, a sketch outside the project's folder, `orbe log` itself, or what a compiler you run said and built.

## Where it is

The log is the folder `.orbe/log` in the project, which git ignores and only you can read. The first line of `orbe log` prints its path. To delete the log, delete that folder. That also turns it off, for a command or a page that is still open too, unless `ORBE_LOG` is set.

With `ORBE_LOG=1`, a command that runs in no project is kept in `~/.config/orbe/log`, or in `~/Library/Application Support/orbe/log` on a Mac. When you make a project in that same folder, its log takes these entries over. The rest stays there until you delete it.

A log holds at most 100 MB and 10,000 entries, which is weeks of work. Past that the oldest entries go, and the first line of `orbe log` says which are left. When orbe cannot write the log, it says so once on stderr, and the command runs as always.

## Passwords

orbe writes `[hidden]` in place of each Wi-Fi password it finds:

- a value given to a name such as `password`, `WIFI_PASS`, `psk` or `secret`, in the scene, the sketch, a command or an answer
- the password in `WiFi.begin`, `softAP`, `addAP`, `autoConnect` and `.password`, and the text of the constant or `#define` it names

It reads no more of the sketch than that. So it misses a password that

- goes through a function or a table of your own, under a name that does not say what it is
- is put together from pieces
- no file of the project gives to Wi-Fi, such as one an old image still prints
- shows on a screen in a picture

One under 8 letters, and `breadboard`, the sample of orbe's own Blocks, are hidden only where they stand in quotes. A key or a token under another name stays.

The sketch itself lies in the project in plain text, with its password. The log hides it for the day you share the log. Read a log before you give it to someone.
