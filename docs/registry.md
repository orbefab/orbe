# Registries

A registry serves parts and Blocks as static files: an index, one record per item version, and every file by its SHA-256. This repo's `parts/` and `blocks/` are the official registry, `@orbefab`, and the catalog site is built from its records. Anyone can build a registry from a folder of their own and serve it from any static host. This page is the contract a client reads a registry by.

## Build a registry

```sh
orbe registry build <src> <out>
```

`<src>` holds `registry.jsonc`, `parts/<id>/` and `blocks/<id>/`. `registry.jsonc` names the registry:

```jsonc
{
  "format": 1,
  "name": "@acme",
  "homepage": "https://parts.acme.example",
  "unlisted": ["soic-chip"],
}
```

`name` is `@` and an id. `homepage` is an `https://` URL and may be left out. `unlisted` names the part ids that `orbe search` and the site's parts list leave out, and may be left out. An id in it that is not a part in the tree fails the build, and the message names that id. A part file's own `listed` field is ignored, so hiding or showing a part does not change its record and does not need a new version. Only folders in `parts/` and `blocks/` are items. Every published file in an item's folder is one of its files, and a link among those files, or anything that is not a file, such as a pipe, is an error. So is a `<src>/parts`, `<src>/blocks` or `<src>/registry.jsonc` that is a link. A hard link is a second name for a file, and nothing tells which folders hold its other names, so a file hard-linked into `<src>` from outside builds as one of its own. `<out>` must be missing or empty. The build writes into a sibling folder and renames it to `<out>` once every file is written, so a failed build leaves nothing to serve. The same `<src>` always writes the same bytes.

The build fails, and writes nothing, when:

- `registry.jsonc` is missing, holds a key other than `format`, `name`, `homepage` and `unlisted`, has a bad `name` or `homepage`, or names in `unlisted` an id that is not a part in the tree;
- an item folder's name is not an id, or is reserved (see [Names](#names));
- a file path in an item is one some platform cannot hold (see step 5 of [Verify what you fetch](#verify-what-you-fetch)), or two paths name one file or folder on a disk that ignores case, such as `a/x.txt` and `A/y.txt`, among a part's own files or beside the copy of each part it uses or places, nested in its `parts/` as `orbe add` nests the parts it uses, or a part ships a file at the path of such a copy;
- a Block holds a file a Block does not ship, or a text file in an item is not UTF-8 or holds a control character, or a record would carry one in its text (see steps 3, 5 and 6 of [Verify what you fetch](#verify-what-you-fetch)). The message names the file or the field;
- a `part.jsonc` does not parse, the part-file reader refuses it, it has no version in the one spelling, it has no `license`, or it names another folder in `part`. The reader is the one `orbe check` uses, and the finding has the same code, place and message;
- a part `uses` a part and version the registry lacks;
- a `block.jsonc` holds a key other than `format`, `block`, `version`, `title`, `summary`, `board`, `tags` and `license`, lacks `version`, `title`, `board` or `license`, or names another folder in `block`;
- a Block's `scene.jsonc` does not parse or the scene reader refuses it, with that same finding, or the scene names a part the registry lacks, or does not use the Block's `board`;
- a file param names a path outside the folder of the item that writes it: an absolute path, or a `..` that leaves `parts/<id>/` for a part's default or a part file's value, or leaves the Block's folder for a Block's scene. An install copies only that folder, so the installed copy would not have the file. This is `registry_invalid`, and it names the file, the place and the path. `orbe check` refuses an absolute path, a `..` that leaves the scene's folder and a link that leads out of it, and says to copy the file in. It still reads a part's default from elsewhere in the project, which an install does not copy, so such a path can pass there and still be refused here;
- a param's `example` sits beside a `default`, is out of range, is not a JSON number on a number param, or names a file outside the part's folder. `example` is a value a scene could set, on a param with no `default`. A number example is a JSON number. The finding is the part-file reader's, with the same code, place and message;
- a required param has no `example`. The finding names that param's key in `parts/<id>/part.jsonc` and says to add one;
- installing the part or the Block and running `orbe check` would refuse it, as [What the build checks](#what-the-build-checks) says. The finding has the same code, place and message;
- a part and a Block share a name.

It prints the item counts and the file counts: files the records list, files stored by hash, and every file in `<out>`, which is the number a static host counts. It warns with counts of the parts that lack a summary, tags, docs, a datasheet URL or buy links, and of the Blocks that lack a summary or tags. It also names, per item, each hidden file (a path segment that starts with `.`) and each file over 1 MB, since a file in an item's folder is published, apart from build output and the model inputs `model.py` and `asset.json`, and cached by its hash. `--json` prints the same as one envelope.

### What the build checks

The build reads each Block's scene the way `orbe check` reads it after a project installs the Block: the project holds the registry's part folders and the Block's own files. Every finding `orbe check` would print refuses the Block, in `blocks/<id>/scene.jsonc`.

A part that is built from itself, or that nests deeper or holds more than step 10 of [Verify what you fetch](#verify-what-you-fetch) lets it, is refused. A part has no scene of its own. The build places it alone as `r1` in a project that holds the registry's part folders and reads that scene the way `orbe check` reads a scene. Each required param is set to its `example`. A required param with none is refused at that param's key in `parts/<id>/part.jsonc`. An example that names a file names the copy already in the nested part folder. When the part names no ground, and no part inside it does, the scene adds a voltage source and names one of its pins as ground. When a part in that tree names a ground, those grounds must agree, as they must in a scene that only places the part. Every finding refuses the part. A finding names `parts/<id>/part.jsonc`, or the file it is in. A finding about the grounds names `scene.jsonc`, and so does a finding about a value the build set from an example, because that scene exists only in memory.

## Layout

```text
<out>/
  index.json              the index
  index.schema.json       JSON Schema of the index
  item.schema.json        JSON Schema of a record
  <id>@<version>.json     a record
  files/<sha256>          a file's bytes, once per content
```

Both schemas are JSON Schema Draft 2020-12, generated from the types the build writes. A test validates every record and the index against them.

## Names

- **An id** is kebab case: a lowercase ASCII letter, then lowercase ASCII letters, digits and `-`, at most 64 characters in all. These ids are reserved in every registry, and no item takes one: `index`, and the names Windows keeps for devices, `con`, `prn`, `aux`, `nul`, `com0` to `com9` and `lpt0` to `lpt9`. An id has no `.`, so no record can take the name of `index.schema.json` or `item.schema.json`.
- **A version** is three numbers separated by `.`. Each is ASCII digits with no sign and no leading zero, so `0` is a number and `01` is not. One version has one spelling.
- **A registry name** is `@` and an id, such as `@orbefab`.
- **A dependency** is `[@<registry>/]<id>@<version>`, such as `led-5mm@1.2.3` or `@acme/lamp@1.2.0`. With no `@<registry>/` it is in the same registry as the record that names it. A parser takes off a leading `@<registry>/` first, then splits the rest at its one `@`. The build writes only the bare form today.

Ids, versions, `@` and `.` are safe in a URL path segment and in a file name on every platform, so nothing in this contract is percent-encoded.

The schemas carry these rules as patterns.

## Configure a registry

A user lists registries in `registries.json`, in `$XDG_CONFIG_HOME/orbe/`, else `~/.config/orbe/`, or `%APPDATA%\orbe\` on Windows. Each registry name maps to a URL template:

```json
{
  "registries": {
    "@acme": "https://parts.acme.example/registry/{name}.json"
  }
}
```

A project names a part from that registry as `@acme/<id>`. A bare id names `@orbefab`, which needs no line. Its template is `https://orbefab.com/orbe/r/{name}.json`. This `orbe` does not read `registries.json`, and refuses `@acme/<id>`. It fetches `@orbefab` from that template. `orbe add`, `orbe search`, `orbe part` and `orbe blocks` are the commands that fetch. `orbe check`, `orbe open`, `orbe test` and `orbe show` do not.

A template is an `https://` URL with exactly one `{name}`. `{name}` starts its last path segment and is followed only by a fixed suffix, such as `.json`. A template has no query and no fragment. A client replaces `{name}` with `index`, literally, to get the index's URL. It never builds another URL from the template. It takes each record's URL from its index row and each file's URL from its record, and resolves both against the URL of the document that holds them. A registry that `orbe registry build` wrote and that is served at `B/` has the template `B/{name}.json`.

## Index

```json
{
  "$schema": "index.schema.json",
  "format": 1,
  "name": "@orbefab",
  "homepage": "https://orbefab.com/orbe",
  "items": [
    {
      "name": "led-5mm",
      "type": "part",
      "version": "0.1.0",
      "title": "5 mm LED, red",
      "description": "Round 5 mm through-hole LED, red and diffused, two leads on 2.54 mm. The longer lead is the anode.",
      "categories": ["led", "light", "indicator", "through-hole", "red"],
      "url": "led-5mm@0.1.0.json",
      "sha256": "28b7ae2beb1a39ba0444667b0208f03887f4aec3fb01e81e6ebd9382986a2b20",
      "bytes": 3832
    }
  ]
}
```

`name` is the registry's name and `homepage` its page, absent when `registry.jsonc` has none. `items` has one row per record, sorted by name and then by version, oldest first. Every row has a `version`. `description` and `categories` are absent when the item has none. A part row may also carry `maker` and `number`, from the part file's `real` fields, and leaves a field out when the part names none. A Block row carries neither. A part row carries `"listed": false` when `registry.jsonc`'s `unlisted` names that part, which is what search and the parts list leave out, and leaves `listed` out when the part is offered. A part file's own `listed` field is ignored. `url` is `<name>@<version>.json`, relative to the index's URL. `sha256` is the lowercase hex SHA-256 of the record's bytes, and `bytes` is their count. `orbe`, when present, is three numbers: the lowest orbe that reads that record. A row with no `orbe` is one every client may try. `orbe registry build` of a working tree leaves it out. The site sets it when it publishes release tags.

## Records

Every record has these fields:

| Field | Value |
| --- | --- |
| `type` | `part` or `block` |
| `$schema` | `item.schema.json` |
| `format` | `1` |
| `name` | the item's id |
| `version` | the item's version |
| `title` | the item's title |
| `description` | the item file's `summary`; absent when there is none |
| `categories` | the item file's `tags`; absent when there are none |
| `license` | the item's SPDX expression |
| `registryDependencies` | the items it is built from or runs, as dependencies |
| `files` | every published file in the item's folder, sorted by path |
| `hash` | the folder hash over `files`, as `sha256:<hex>` |

Each entry of `files` is `{ "path", "url", "sha256", "bytes", "license" }`. `path` is the file's `/`-separated path in the item's folder. `url` is `files/<sha256>`, relative to the record's URL. `license` is the file's licence as [REUSE 3.3](https://reuse.software/spec-3.3/) reads it from the item's folder. When the folder holds a `REUSE.toml`, the last of its `[[annotations]]` whose `path` matches the file gives the licence, weighed against the file's own `SPDX-License-Identifier:` line by the annotation's `precedence`: `closest`, the default, keeps the file's own line, `override` keeps the annotation's, and `aggregate` joins both with `AND`. A file no annotation matches takes the expression on its `SPDX-License-Identifier:` line within its first 40 lines, else the item's `license`. A `REUSE.toml` that does not read fails the build. A file that cannot carry a line of its own, such as a firmware image or a licence text, gets its licence this way. A part names its `license` in `part.jsonc`, and the build refuses a part that does not, so no record carries a licence its author did not write.

### Licences in this repo

This repo's parts carry `MIT OR Apache-2.0`, every file of them, except the ESP32-S3 chip. In `parts/esp32s3-qfn56`, `REUSE.toml` gives `esp32s3_rev0_rom.elf`, `LICENSE-rom` and `NOTICE` `Apache-2.0` only. That ROM is revision 0. `LICENSE-rom` is Espressif's licence, unchanged, and `NOTICE` quotes the third-party notices the ROM requires. `hello_world.bin`, `partition-table.bin` and `NOTICE-hello` are `Apache-2.0 AND MIT AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-Cadence-Xtensa AND LicenseRef-newlib AND LicenseRef-GCC-Runtime-Library-Exception`. `LICENSE-freertos` is `MIT`, `LICENSE-tlsf` is `BSD-3-Clause`, `LICENSE-ubsan` is `BSD-2-Clause`, `LICENSE-xtensa` is `LicenseRef-Cadence-Xtensa` and `LICENSE-newlib` is `LicenseRef-newlib`. That part as a whole is `(MIT OR Apache-2.0) AND Apache-2.0 AND MIT AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-Cadence-Xtensa AND LicenseRef-newlib AND LicenseRef-GCC-Runtime-Library-Exception`. A Block's `license` names the sketch's `(MIT OR Apache-2.0)` plus every license its `firmware/LICENSE-*` files carry, and `firmware/NOTICE` says which file carries which. No Block file carries its own `SPDX-License-Identifier:` line, so each file's record takes the Block's expression.

**A part** adds what its page shows: `real`, `pins`, `params`, `ratings`, `notSimulated`, `docs`, `buy`, `lit`, `dim`, `pressable` and `holes`. `lit` and `dim` are an LED's brightness thresholds, each `{ "of", "above", "unit" }`. `holes` is a board's, such as a breadboard's: `depth` in mm, and `strips`, the holes each strip joins, each of them also in `pins`. `docs`, `buy`, `lit`, `dim` and `holes` are absent when the part has none, `pressable` is absent when false, and a doc with no `url` is a name with no link. `orbe add` writes each file to `parts/<id>/<path>`.

A part record is what `orbe part --json` prints, changed in exactly these ways:

- `type`, `$schema` and `format` are added.
- `uses`, an object from id to version, becomes `registryDependencies`, an array of `<id>@<version>` in id order.
- Each entry of `files` gains `url`.
- `not_simulated` is written `notSimulated`.
- `used_by` is left out. A served record never changes, and the parts that use a part grow with the registry. A client finds them in the other records' `registryDependencies`.

Every other field keeps its name and its value. `orbe part --json` stays snake case. A test converts every catalog part both ways under this mapping.

**A Block** adds `board`, the part its firmware runs on. `registryDependencies` lists every part the scene runs, a board's own parts included, at the versions those parts have in the same build. The build checks that each one is there. It does not run the Block's tests. In this repo, `scripts/check.sh` runs every Block's tests against the parts of the same commit, which is what the official registry is built from. `orbe add` writes each file except `block.jsonc` to the project at its `path`, including `README.md`, then downloads the parts its scene names into `parts/<id>/`.

### Absent fields and null

A field with no value is left out, never written as `null`. `null` is a value in two places only: a rating's `value`, where it means unrated, and a param's `default`, where the part file's default is `null`. The schemas allow `null` there and nowhere else.

### Format and fields a client does not know

The index and every record carry `"format": 1`. A client refuses a format it does not know and ignores fields it does not know. A new optional field keeps the format. Removing a field, or changing a field's type or meaning, raises it. The schemas allow fields they do not name, so a record with a newer optional field still validates.

In the index and in a record, `$schema` names the schema file beside it, for editors. In the two schema files, `$schema` is JSON Schema's own keyword and names the dialect, Draft 2020-12.

## Hashing

- A file's SHA-256 is over its bytes, in lowercase hex. The file is stored once at `files/<sha256>`, however many records list it.
- A record's `hash` is the SHA-256 of one line `<sha256>  <path>\n` per entry of `files`, sorted by path, written as `sha256:<hex>`. A part's is the folder hash over those files.
- Build output in the folder is not one of those files, and neither are `model.py` and `asset.json`, the inputs a part's 3D model is built from. The GLB still ships. A `__pycache__` directory, a `.pyc` file, and a `.pytest_cache` or `.venv` directory are left out of `files`, out of the folder hash, and out of what `orbe add` copies, and so are those two names, at any depth. Any other file counts, including one an author added beside `part.jsonc`. The names are fixed. A project has no copy of this repo's `.gitignore`.
- A record's SHA-256 is in its index row.

## Verify what you fetch

TLS to the registry's host is the trust root. The index is not signed. Its hashes tie each record to the index, and each record's hashes tie its files to it. A client may fetch records and files that do not depend on each other at the same time. It still runs every check below, and it writes only after they pass. A client that installs an item does this:

1. Fetch the index from the template with `{name}` replaced by `index`. Refuse a `format` it does not know. Read it once, and build every field from that one reading. Reject the index if an object writes a key twice, also when an escape spells one of them, such as `"type"` and `"\u0074ype"`, if two rows share a name and version, or if any string or key in it holds a control character other than newline and tab. A control character here is any in Unicode's categories Cc, Cf, Zl and Zp: a C0 or C1 control, DEL, a format character such as a right-to-left override or a zero-width space, or a line or paragraph separator. The last three reorder or hide text, so source in an editor reads differently from what a compiler reads. Reject it if its `name` is not `@` and an id, if its `homepage` is not an `https://` URL, or if a row's `name` is not an id or its `sha256` is not 64 lowercase hex digits.
2. Pick the row. Take the highest version of the name whose `orbe` is absent or no newer than this binary. `orbe add <id>@<version>` is a usage error, and the hint is the bare id. When the name is listed and every version needs a newer orbe, fail as `part_format` with the hint `curl -fsSL https://orbefab.com/orbe/install.sh | sh`, and write nothing. Require the row's `url` to be `<name>@<version>.json`. When the installed version is not the highest in the index, the reply says `` `{id}` has a newer version `` and gives that same command.
3. Fetch the record from the row's `url`, resolved against the index's URL. A URL in the index or a record is refused if it has a scheme in any case, such as `https://…`, `file:…` or `FILE:…`, if it starts with `/`, such as `//…` or `/etc/…`, if it holds a backslash, or if a segment, percent-decoded once, is `..` or holds a `/` or a `\`, such as `%2f` or `%5c`, since a registry serves its records and files beside its index. Verify its size and SHA-256 against the row before parsing it. Read it once, as the index is read, and reject it if an object writes a key twice or any string or key holds a control character other than newline and tab.
4. Require the record's `name`, `type` and `version` to equal the row's, its `name` to be an id, its `hash` to be `sha256:` and 64 lowercase hex digits, and its `format` to be one it knows. Reject a record that lists more than 10000 files or names more than 1000 dependencies, before any step taken once per file or per dependency. Check the index once per command, and find a row by its name and version, so no lookup walks every row.
5. Reject the record if two entries of `files` share a path, or if a path is empty or absolute, or holds an empty, `.` or `..` segment, a backslash, a control character or one of `:*?"<>|`, a segment that ends in a dot or a space, a segment longer than 255 bytes, or a segment whose name before its first dot, with the spaces before that dot left out, is a reserved device name. Reject two paths that are equal after case folding, a path that is a file in one entry and a folder in another, such as `firmware/NOTICE` and `firmware/NOTICE/x.ino`, and two folders that are equal after case folding, such as `firmware/sketch/` and `firmware/SKETCH/`. So a client writes a record whole or not at all. Reject a Block that lists a file a Block does not ship: `block.jsonc`, `scene.jsonc`, `README.md`, `firmware/NOTICE`, `firmware/LICENSE-<name>`, a `.ino`, `.h`, `.c` or `.cpp` file in `firmware/<sketch>/`, a `.hex` or `.bin` file in `build/`, and a `.test` or `.screen` file in `tests/`. Each name in such a path starts with a letter, a digit or `_`, and holds only those, `-` and `.`.
6. Require each file's `sha256` to be 64 lowercase hex digits and its `url` to be exactly `files/<sha256>`, with that entry's own `sha256`. Fetch it, resolved against the record's URL, and check its size and SHA-256. Every file is text, whatever its name, such as `README.md`, `REUSE.toml`, `NOTICE-hello`, `license` or an Intel HEX image `build/<sketch>.ino.hex`, unless its bytes are binary. A file is binary when its bytes are not UTF-8, start as its kind's do, and its extension, in any case, names that kind: `glTF` for a `.glb` model, `\x7fELF` for an `.elf` ROM, the PNG, JPEG, GIF or WebP signature for a `.png`, `.jpg` or `.jpeg`, `.gif` or `.webp` image, and byte `0xE9`, an ESP32 firmware image, or `0xAA 0x50`, a partition table, for a `.bin`. A part param can read any file `"as": "text"`, and only a file that is not UTF-8 is never read that way. Reject a text file that is not UTF-8, or that holds a control character other than newline and tab, or a carriage return that does not come just before a newline, as an Intel HEX image ends its lines. A licence, a `LICENSE` or `LICENSE-<name>` in any case, bare or `.txt`, such as a Block's `firmware/LICENSE-runtime`, may also hold form feeds. The LGPL and GCC licence texts break their pages with them. Reject a `.json` or `.jsonc` file that does not read as orbe reads a part file, that writes a key twice in one object, or that escapes a control character in a string or a key. Two readers take two values from a key written twice, so a check that read one passes what orbe reads as the other. Reject a `.toml` file that does not parse or that escapes a control character.
7. Compute the folder hash over the files and require it to equal the record's `hash`.
8. Write only after every check passes.
9. Read each fetched part with this binary's part reader before writing, with each copy of a part it ships, `parts/<id>/part.jsonc` at any depth, and read a Block's `scene.jsonc` with the scene reader. A finding fails the whole command, at the place `orbe check` would name once the file is written. A part whose format is newer than this binary reads fails the whole command as `part_format`. The hint is `curl -fsSL https://orbefab.com/orbe/install.sh | sh`. Nothing is written.
10. Refuse a part that is built from itself, at any depth, that holds parts more than 16 levels down, or that holds more than 1000 parts at any depth, and a scene that holds more than 10000 parts at any depth. Read the project as it will be after the install, the way `orbe check` reads it: from its scene, or the Block's, with each part named on the command line placed too. Each `type` a scene or a part file names, by id or by `./` path, is found where `orbe check` finds it: in the placing part's own `parts/<id>/`, whether a copy written now, a file that part ships, or a folder already there, and else in the project's `parts/<id>/`. A part holds each part placed in it, once per place, and the scene holds every part at any depth. The record's `registryDependencies` do not decide what a part holds. `orbe part` stops fetching a part's parts at the same depth and count, and reads the scene it places the part in the same way. `orbe check` reads no part file more than 17 levels below the scene, however deep a chain on disk goes, and refuses a scene that places such parts, at the place in the scene, before it builds the circuit.
11. Read and hold at most 256 MiB per command, counting each file once by its hash. A command's folders hold at most 256 MiB and 10000 files and folders, counted once per path a record lists. Lay out at most 256 MiB and 10000 files and folders per command, counting each nested copy, both what `orbe add` writes and the project `orbe part` places a part in. A part nested many times is held in memory once. Refuse the layout as step 10 does before it is counted, when a part in it is built from itself or holds parts more than 16 levels down by any path, however many shorter paths reach the same part. Refuse a layout in which two paths are one file on a disk that ignores case, such as a part's own `PARTS/led/part.jsonc` beside its copy of `led` at `parts/led/part.jsonc`, or in which a file and a folder, or two folders, are one name there, such as a part's own file `PARTS` or `PARTS/led/led.glb` beside that copy, or in which one path is laid out twice, such as a part's own `parts/led/part.jsonc` beside that copy. Lay out every part a command adds before writing any, so a refused layout writes nothing. The largest catalog install, the Block `devkitc-wifi-mqtt-relay`, writes 3.5 MB in 110 files and 36 folders. Before `orbe add` reads or removes anything in `parts/`, refuse a `parts` that is a link, since the folder it leads to may be outside the project.
12. Print every line, from every command, with each control character but newline and tab written as its escape, such as `\u{1b}`, and in JSON as its `\u` escape, whether a registry served the text or a project, a part file, a test file or a firmware wrote it, so no check a text slips past puts one on a terminal. A usage error that quotes such a character from an argument prints the same way. A part that places two parts, each placing two, and so on, is a few small records, and every walk over the parts inside it, and every copy `orbe add` writes, doubles with each level. A catalog part nests three levels and holds about fifty.
13. Read a file of a project, or of a registry on disk, only when it is a file, never a pipe, which a read waits on for good, or a device such as `/dev/zero`, which never ends. Open it so the open does not wait, and read at most 256 MiB of it, and at most 256 MiB across every file one command reads. Read a project's files only inside the scene's folder, so a scene, a `parts/`, a part's folder, a `tests/`, a `block.jsonc` or a file that is a link out of that folder is refused, in every command, and nothing reached through such a link is looked at. A test path named to `orbe test` belongs to the nearest folder on it that is a project, followed as the system follows it, as `orbe check` follows the folder of its scene, and below that folder follows a link only inside it, so a link out of the project is refused the same way whatever it leads to. A Block reads the `parts/` beside `blocks/` only in a folder that holds `registry.jsonc`, and only when that `parts/` is inside that folder, so a Block anywhere else reads nothing above its own folder. A file hard-linked into the project from outside reads as the project's own, since nothing on the disk tells which folders hold its other names. A `file://` registry serves no file through a link below the folder of its index.

## Versions

- A record at `<id>@<version>` never changes once it is served. A change to the item is a new version.
- Versions order by number: by the first, then the second, then the third. `0.10.0` is newer than `0.9.0`. The latest version of an item is the highest this binary can read.
- The site publishes the registry of each tag from `v0.2.0` on. It builds each tag with `orbe registry build`, oldest tag first, and keeps the first bytes it wrote for an `<id>@<version>`. A later tag does not replace that record or its files. A version that was never in such a tag is not published. The working tree is not what the site serves. There is no `released.lock`.
- Each published index row's `orbe` is the lowest orbe that reads the record and every record it depends on, all the way down, since `orbe add` reads each part it fetches. A part's own is the oldest tag whose part formats include that part's format. A format no tag reads, such as format 5 before the release that first reads it, names the next release, and not 0.2.1. `scripts/next-version.sh` prints that version with the release rule: the patch after the newest tag when nothing under `packages/` and `Cargo.lock` changed since it, and otherwise the minor. A new format changes `packages/`, so it names the minor. A Block's `orbe` is the newest `orbe` among the parts in the same registry that it depends on, or the tag that published the Block when it has none. A Block whose scene is past format 1 needs at least the tag that published it, since an older orbe refuses that scene. A part keeps its own `format`, the format of its own file, when a part it is built from has a newer one. A client ignores a row whose `orbe` it cannot parse as three numbers.
- `scripts/registry.sh` also builds the working tree, as the next release. It fails when the working tree holds a part or Block at a version a tag published, with other files or other dependencies than that tag's record. The site keeps serving the tag's bytes at that version, so the change needs a new version. A Block whose parts move to new versions needs one too.
- A Block record names the versions of its parts, so a Block whose parts get new versions takes a new version too.

### Part formats

A part's `format` covers its `model`, its params and its readings. A change an existing part file cannot survive raises the part `format`. Format 2 is format 1 plus `"as": "blob"` on a file param. Format 3 is format 2 plus a chain's `DOUT` and a reading `"of": "rgb"`. Format 4 is format 3 plus `"live"` on a number param, `"by"` on a joint, and a capacitor's `ratings` and `series_resistance`. Format 5 is format 4 plus a rating's `basis`, with its `peak`, a capacitor's `series_resistance` as `tan_delta` and `frequency`, a `linear_regulator`'s `ratings.input_voltage`, an `op_amp`'s `ratings`, an `npn` or `pnp`'s `forward_knee_current`, and a `ws2812`'s `draw`. Orbe 0.2.0 and 0.2.1 refuse format 5. Format 6 is format 5 plus a resistor's `ratings.voltage`, a reading `"of": "angle"` on an `sg90`, a reading `"of": "screen"` and the `view.screen` that draws it, on a part whose model is a screen, an `ssd1306` or `hd44780_i2c`, readings `"of": "text"` and `"of": "backlight"` on an `hd44780_i2c`, and pin voltage `ratings` on `esp32s3`, `ssd1306`, `hd44780_i2c` and `ws2812`. Format 7 is format 6 plus `steinhart_hart` world curves, a resistor's single-value maximum `ratings.voltage`, `characterized` on a rating, `ratings.reverse_voltage` on `diode` and `led`, `ratings` on `potentiometer` and `switch`, `ratings.supply_min` (and `bmp280`'s `ratings.io_supply_min` and `ratings.temperature`), `ratings` on `dht22`, `sg90`, `ne555`, `cst816` and `st77916`, `accepted_warnings` on composite parts to accept a named warning on one of a child part's pins with a board-design reason (listed under `not_simulated` on the part card), and an `atmega328p`'s `start` and `bootloader`. Format 8 is format 7 plus inclusive `min`/`max`, `step`, `bool` params, the `c` SI prefix, units `m`, `g` and `deg/s`, multi-body `live` params, `live` bool params, a `live` number param with a `step` and no bounds, a composite part's joint that follows a child's param as `"by": "x.position"` and moves a child's node as `"node": "sw/plunger"`, a joint's `continuous`, a reading `"of": "angle"` on a `quadrature_encoder`, and the `ds18b20`, `hc_sr04`, `hc_sr501`, `mpu6050` and `quadrature_encoder` models. Format 9 is format 8 plus an `esp32s3`'s `draw`, `ratings.pin_current`, `ratings.supply_current` and `psram`, and the `detent_knob` model. Format 10 is format 9 plus a connector's `mate`, which [decisions.md](decisions.md#connectors-dec-3-2026) describes. Orbe 0.6.0 reads format 9 and refuses format 10. Format 11 is format 10 plus a continuous joint that follows a param the part hands to a child, such as a knob display's ring that turns with its `detents`. Orbe 0.7.0 reads format 10 and refuses format 11. Format 12 is format 11 plus the `dc_motor`, `st7789` and `bme280` models. Orbe 0.10.0 reads format 11 and refuses format 12. Orbe 0.11.0 and 0.12.0 read format 12 without the `bme280` model, so they refuse a part that names it as an engine model they do not have.

## Caching

`files/<sha256>` is the bytes of that hash, so the site sets `Cache-Control: public, max-age=31536000, immutable` on a 200 for that path. A `<id>@<version>.json` record can be written again at the same URL when the registry renderer changes, so it revalidates like the index: the site does not mark it immutable, and a client revalidates it with the asset's ETag. A 404 stays uncached, and so do `index.json` and the schemas, which change in place at the same URL. A client revalidates those on each use. An `https` fetch asks for `%40` where the path has `@`, and the site answers that path with the record. The row's `url` stays `<name>@<version>.json`.

`orbe add` and `orbe part` fetch the index on every command. A record and a file are cached by their SHA-256 under `$XDG_CACHE_HOME/orbe/files/<sha256>`, or `~/.cache/orbe/files/<sha256>` when `XDG_CACHE_HOME` is unset or relative, or `~/Library/Caches/orbe/files/<sha256>` on macOS. A relative `XDG_CACHE_HOME` is ignored. The cache file is opened without following a symlink. It is read only when that open file is a regular file of the length the index or the record names, and that length is at most 64 MiB. The bytes are then checked against the hash. Anything else is a miss, and that object is fetched again. The cache is written by renaming a temporary file in that directory into place. When the directory cannot be created, the command fetches and does not cache. The index is not cached. A URL is fetched at most once in one command. Independent fetches run together, at most 8 at a time. An `https` URL is fetched by running `curl`. Once the records and files a command needs are cached, the next command fetches only the index.

## Where a copy comes from

`orbe add <id>` downloads the latest version of that part or Block from `@orbefab` and writes the published files into the project. A part goes to `parts/<id>/`, and the parts it is built from go to `parts/<id>/parts/<dep>/`. `model.py` and `asset.json` are not in that copy. The GLB is. A Block writes its scene, firmware, tests and README, and the parts its scene names, the same way. The project owns those copies. `orbe` reads them as they are and does not compare them to the registry. `@<registry>/<id>` is refused: on the command line as a usage error, and as a `type` in a scene or a part file, a key of a part file's `uses` or a path into `parts/@<registry>/`, which `orbe check` reports as `scene.type`. This orbe reads `@orbefab` only. The hint names the bare id, or, for a form with no id in it such as `@acme`, says to name the part by its id. `orbe check`, `orbe open`, `orbe test` and `orbe show` never use the network.

## A part's 3D model

A part's body model is `<id>.glb`, built from `model.py` in its folder. Users never build it, and it stays off CI. `scripts/model.sh <id>` runs each named part's `model.py` into a temporary folder, then runs the asset step, `packages/asset-step/asset-step.mjs`, on those parts. The script needs ids, or `--all` for every part that has `model.py`. The asset step does not run `model.py`. With `--raw`, it reads the GLB and anchors that `model.py` wrote there, and not the GLB already in the part folder. Given no ids, it checks every part that has `model.py`. For each part that passes every check, the asset step writes:

- `<id>.glb`, the merged model. The merge keeps the names of the nodes that leg and socket anchors name, and merges pads into the body to save draw calls.
- `<id>.anchors.json`, copied unchanged. A part with no leads of its own, such as `nano-board`, has none.
- `asset.json`, with the source, the SHA-256 and size of each file written, the box in mm, the kept nodes, the draw calls and what each check measured. `source.script` is `model.py`, and `source.sha256` is that file's SHA-256.

A part that fails a check gets no files. The step prints the check and the reason, goes on to the next part, and exits 1 at the end. Files from an earlier run stay as they were. An input the step cannot read, such as an anchors file with no `also` list, fails its part the same way. The same bytes on every run are proven on Linux x86_64.

### The checks

Lengths are in the part frame, in mm with +Z up and the seating plane at z = 0.

A lead is the mesh of the node an anchor names. The anchors check takes a lead's tip from that node's own vertices, so a node whose mesh sits on a child node fails. Seating and composition exempt the nodes the anchors name in `node` and `also`, and not the nodes under them. A vertex whose coordinates are not finite numbers fails on any node, the exempt nodes included. On a lead's own node the anchors check, which runs first, fails it; elsewhere seating and composition do.

| Check | Passes when |
| --- | --- |
| frame | The scene has one root node, and it carries only glTF's -90 degree turn about X. |
| anchors | Each anchor has an integer `lead`, a `node` name, an `also` list of names, an `at` and a unit `axis` of three numbers each, and a `kind` of leg, socket or pad. Each lead in `pins` has exactly one anchor, and each anchor's lead is in `pins`. Each anchor's `node` and every node in its `also` exist once. `node` has vertices of its own. Its tip, the centroid of its vertices within 0.001 mm of the furthest along `axis`, is within 0.01 mm of `at`. A socket cut into the body, such as a breadboard's hole, has `"node": null`, and some vertex of the model is within 1 mm of its `at`. |
| seating | No node reaches more than 0.01 mm below z = 0, except the nodes an anchor names. |
| names | Each node that `view` and `joints` name exists once. A joint's `<child>/<node>` exists once in that child's merged GLB. |
| merge | The merge keeps the nodes that `view` and `joints` name, other than a child's, and the `node` and `also` of each anchor. A socket with no node keeps none. Every other node loses its name and joins one mesh per material, and identical meshes are shared. Each kept node exists once afterwards, and the scene still has nodes to draw. |
| composition | Only for a part with children. The part's model, each child's model and each model below those, placed by each parent's `layout` with its full rotation, stay within 0.01 mm of z = 0 or above, except at the nodes their anchors name. An `at` of two numbers sits at z = 0. A child is the merged GLB in its folder, where pads have no names, so a pad of such a child that reaches below z = 0 fails composition by name. A part that holds itself fails. |

Composition needs each child's `asset.json`. A part with children and no body of its own has none, so a part that holds one fails composition, and the children below it are not placed. `part.jsonc` does not say whether a part has a body, so the step cannot tell such a part from one whose model has not been brought in yet.

### What cargo test checks

`cargo test` checks every catalog part, without Node. Every part must have `model.py`, `<id>.glb` and `asset.json`. The hashes and sizes in `asset.json` must match the files, and `model.py`'s SHA-256 must equal `source.sha256`, with a mismatch telling you to run `scripts/model.sh <id>`. The anchors' leads must equal the leads in `pins`, and each anchor's `at` must sit inside the box `asset.json` records, with a unit `axis`. The test reads the node names from the GLB's JSON chunk. They must equal `kept_nodes`, and `kept_nodes` must equal what the merge keeps by `part.jsonc` and the anchors, with each anchor's `node` and `also` in the GLB once. The test reads no vertices, so the geometry checks stay with the asset step and `scripts/check-assets.sh`.

## Not in this version

- Running a Block's tests during the build. `orbe test` checks those. The build runs the same check as `orbe check` on every Block scene, and on every part at its examples, as [What the build checks](#what-the-build-checks) says.
- A part or Block that uses a part from another registry. The dependency grammar has room for it, and the build refuses it today.
