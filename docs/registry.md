# Registries

A registry serves parts and Blocks as static files: an index, one record per item version, and every file by its SHA-256. This repo's `parts/` and `blocks/` are the official registry, `@orbefab`, and the catalog site is built from its records. Anyone can build a registry from a folder of their own and serve it from any static host. This page is the contract a client reads a registry by.

## Build a registry

```sh
cargo run -p orbe-registry --bin registry <src> <out>
```

`<src>` holds `registry.jsonc`, `parts/<id>/` and `blocks/<id>/`. `registry.jsonc` names the registry:

```jsonc
{
  "format": 1,
  "name": "@acme",
  "homepage": "https://parts.acme.example",
  "unlisted": ["soic-chip"],
  "notices": {
    "led-5mm@0.1.0": "Its forward voltage was 0.2 V too low. 0.1.1 has the datasheet's.",
  },
}
```

`name` is `@` and an id. `homepage` is an `https://` URL and may be left out. `unlisted` names the part ids that `orbe search` and the site's parts list leave out, and may be left out. An id in it that is not a part in the tree fails the build, and the message names that id. `notices` gives a sentence for a version already published, by `<id>@<version>`, and may be left out. A part file's own `listed` field is ignored, so hiding or showing a part does not change its record and does not need a new version. Only folders in `parts/` and `blocks/` are items. Every published file in an item's folder is one of its files, and a link among those files, or anything that is not a file, such as a pipe, is an error. So is a `<src>/parts`, `<src>/blocks` or `<src>/registry.jsonc` that is a link. A hard link is a second name for a file, and nothing tells which folders hold its other names, so a file hard-linked into `<src>` from outside builds as one of its own. `<out>` must be missing or empty. The build writes into a sibling folder and renames it to `<out>` once every file is written, so a failed build leaves nothing to serve. The same `<src>` always writes the same bytes.

The build fails, and writes nothing, when:

- `registry.jsonc` is missing, holds a key other than `format`, `name`, `homepage`, `unlisted` and `notices`, has a bad `name` or `homepage`, names in `unlisted` an id that is not a part in the tree, or has a notice with no text or under a key that is not `<id>@<version>`;
- an item folder's name is not an id, or is reserved (see [Names](#names));
- a file path in an item is one some platform cannot hold (see step 5 of [Verify what you fetch](#verify-what-you-fetch)), or two paths name one file or folder on a disk that ignores case, such as `a/x.txt` and `A/y.txt`, among a part's own files or beside the copy of each part it uses or places, nested in its `parts/` as `orbe add` nests the parts it uses, or a part ships a file at the path of such a copy;
- a Block holds a file a Block does not ship, or a text file in an item is not UTF-8 or holds a control character, or a record would carry one in its text (see steps 4, 5 and 6 of [Verify what you fetch](#verify-what-you-fetch)). The message names the file or the field;
- a `part.jsonc` does not parse, the part-file reader refuses it, it has no version in the one spelling, it has no `license`, or it names another folder in `part`. The reader is the one `orbe check` uses, and the finding has the same code, place and message;
- a part `uses` a part and version the registry lacks;
- a `block.jsonc` holds a key other than `format`, `block`, `version`, `title`, `summary`, `board`, `tags` and `license`, lacks `version`, `title`, `board` or `license`, or names another folder in `block`;
- a Block's `scene.jsonc` does not parse or the scene reader refuses it, with that same finding, or the scene names a part the registry lacks, or does not use the Block's `board`;
- a file param names a path outside the folder of the item that writes it: an absolute path, or a `..` that leaves `parts/<id>/` for a part's default or a part file's value, or leaves the Block's folder for a Block's scene. An install copies only that folder, so the installed copy would not have the file. This is `registry_invalid`, and it names the file, the place and the path. `orbe check` refuses an absolute path, a `..` that leaves the scene's folder and a link that leads out of it, and says to copy the file in. It still reads a part's default from elsewhere in the project, which an install does not copy, so such a path can pass there and still be refused here;
- a param's `example` sits beside a `default`, is out of range, is not a JSON number on a number param, or names a file outside the part's folder. `example` is a value a scene could set, on a param with no `default`. On a param with a `buy` link it is the value that link shows, so `orbe sheet` can say when a scene needs another. A number example is a JSON number. The finding is the part-file reader's, with the same code, place and message;
- a required param has no `example`. The finding names that param's key in `parts/<id>/part.jsonc` and says to add one;
- installing the part or the Block and running `orbe check` would refuse it, as [What the build checks](#what-the-build-checks) says. The finding has the same code, place and message;
- a part and a Block share a name.

It prints the item counts and the file counts: files the records list, files stored by hash, and every file in `<out>`, which is the number a static host counts. It warns with counts of the parts that lack a summary, tags, docs, a datasheet URL or buy links, and of the Blocks that lack a summary or tags. It also names, per item, each hidden file (a path segment that starts with `.`) and each file over 1 MB, since a file in an item's folder is published, apart from build output and the model inputs `model.py` and `asset.json`, and cached by its hash. `--json` prints the same as one envelope.

### What the build checks

The build reads each Block's scene the way `orbe check` reads it after a project installs the Block: the project holds the registry's part folders and the Block's own files. Every finding `orbe check` would print refuses the Block, in `blocks/<id>/scene.jsonc`.

A part that is built from itself, or that nests deeper or holds more than step 8 of [Verify what you fetch](#verify-what-you-fetch) lets it, is refused. A part has no scene of its own. The build places it alone as `r1` in a project that holds the registry's part folders and reads that scene the way `orbe check` reads a scene. Each required param is set to its `example`. A required param with none is refused at that param's key in `parts/<id>/part.jsonc`. An example that names a file names the copy already in the nested part folder. When the part names no ground, and no part inside it does, the scene adds a voltage source and names one of its pins as ground. When a part in that tree names a ground, those grounds must agree, as they must in a scene that only places the part. Every finding refuses the part. A finding names `parts/<id>/part.jsonc`, or the file it is in. A finding about the grounds names `scene.jsonc`, and so does a finding about a value the build set from an example, because that scene exists only in memory.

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

## The URL template

`orbe` fetches `@orbefab` from the template `https://orbefab.com/orbe/r/{name}.json`. It reads no other registry, and refuses `@acme/<id>`. `orbe add`, `orbe search`, `orbe part` and `orbe update` are the commands that fetch. `orbe check`, `orbe open` and `orbe test` do not.

A template is an `https://` URL with exactly one `{name}`. `{name}` starts its last path segment and is followed only by a fixed suffix, such as `.json`. A template has no query and no fragment. A client replaces `{name}` with `index`, literally, to get the index's URL. It never builds another URL from the template. It takes each record's URL from its index row and each file's URL from its record, and resolves both against the URL of the document that holds them. A registry that the tool above wrote and that is served at `B/` has the template `B/{name}.json`.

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

`name` is the registry's name and `homepage` its page, absent when `registry.jsonc` has none. `items` has one row per record, sorted by name and then by version, oldest first. Every row has a `version`. `description` and `categories` are absent when the item has none. A part row may also carry `maker` and `number`, from the part file's `real` fields, and leaves a field out when the part names none. A Block row carries neither. A part row carries `"listed": false` when `registry.jsonc`'s `unlisted` names that part, which is what search and the parts list leave out, and leaves `listed` out when the part is offered. A part file's own `listed` field is ignored. `url` is `<name>@<version>.json`, relative to the index's URL. `sha256` is the lowercase hex SHA-256 of the record's bytes, and `bytes` is their count. `orbe`, when present, is three numbers: the orbe that record needs. A row with no `orbe` is one every client may try. A registry built from a working tree leaves it out. A release sets it when it publishes its catalog, as [Versions](#versions) says. `notice`, when present, is one sentence about that version, from `registry.jsonc`'s `notices`, for whoever has it or is about to install it. A notice on a part also shows for each part or Block that holds that version of it, as `notice on led-0603 0.3.4, inside nano-board`, since a copy and a record both name the version of each part inside. So it needs no row of its own there.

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

This repo's parts carry `MIT OR Apache-2.0`, every file of them but `glass_settings.h` of `st77916-round-lcd-360`. That file holds the settings its glass needs, from xiaozhi-esp32, under the MIT license in its header, so the part is `(MIT OR Apache-2.0) AND MIT`. No part ships a chip's ROM. orbe carries the mask ROMs of the ESP32 revision 3 and the ESP32-S3 revision 0 in `packages/scene/rom`, and a chip whose part sets no `rom` runs its own. `esp32_rev300_rom.elf` and `esp32s3_rev0_rom.elf` there are `Apache-2.0`. `LICENSE` beside them is Espressif's licence, unchanged. `NOTICE` quotes the third-party notices both ROMs require, and `NOTICE-esp32` those of the ESP32's alone. The `orbe` binary's `THIRD_PARTY_LICENSES` ends with them, then with the notice and the Bitstream Vera licence of the label glyphs `orbe render` and `orbe draw` draw, baked from DejaVu Sans Mono Bold in `packages/render/font`, and the orbe-wasm package ships each ROM with them, as `LICENSE-esp32-rom` and `NOTICE-esp32-rom` for the ESP32's, so the package is `(MIT OR Apache-2.0) AND Apache-2.0`. A Block's `license` names the sketch's `(MIT OR Apache-2.0)` plus every license its `firmware/LICENSE-*` files carry, and `firmware/NOTICE` says which file carries which. No Block file carries its own `SPDX-License-Identifier:` line, so each file's record takes the Block's expression.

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

TLS to the registry's host is the trust root, and the index is not signed. The index's hashes tie each record to it, and each record's hashes tie its files to the record. A client may fetch records and files at the same time, runs every check below, and writes nothing until all of them pass. The registry tests in `packages/registry/tests` and `apps/orbe/tests/fetch.rs`, and the unit tests in `apps/orbe/src/registry_client.rs`, hold each check's cases.

1. **Index.** A `format` the client knows, read once. No key written twice in an object, escapes included, no two rows with one name and version, and no control character but newline and tab in any string or key. A control character is any in Unicode's Cc, Cf, Zl and Zp. `name` is `@` and an id, `homepage` an `https://` URL, and each row's `name` an id and `sha256` 64 lowercase hex digits.
2. **Row.** The highest version whose `orbe` is absent or no newer than this binary, and its `url` is `<name>@<version>.json`. `orbe add <id>@<version>` takes the row at that version instead, `unknown_version` when the index has none, and a Block takes no version. When every version needs a newer orbe, the command fails as `part_format` with the install command as its hint. When the installed version is not the highest in the index, the reply says `` `{id}` has a newer version `` with the same command.
3. **URLs.** A URL in the index or a record stays beside the file it is read against. It has no scheme, no leading `/`, no backslash, and no segment that, decoded once, is `..` or holds `/` or `\`.
4. **Record.** Its size and SHA-256 match the row before it is parsed, and it is read as the index is. Its `name`, `type` and `version` equal the row's, its `hash` is `sha256:` and 64 lowercase hex digits, its `format` is one the client knows, and it lists at most 10000 files and 1000 dependencies.
5. **Paths.** Each `files` path is unique, relative and safe on every disk. It has no empty, `.` or `..` segment, no backslash, control character or `:*?"<>|`, no segment that ends in a dot or a space or is longer than 255 bytes, no reserved device name, and no two paths or folders that are one name after case folding or a file in one entry and a folder in another. A Block lists only the files a Block ships.
6. **Files.** Each file's `url` is `files/<sha256>`, and its size and SHA-256 match. A file is text unless its bytes are not UTF-8 and its extension and first bytes name a binary kind the client knows. Text is UTF-8 with no control character but newline, tab and a carriage return just before a newline, and a licence may also hold form feeds. A `.json` or `.jsonc` file reads as orbe reads a part file, with no key written twice and no escaped control character, and a `.toml` file parses with no escaped control character.
7. **Hash.** The folder hash over the files equals the record's `hash`.
8. **Contents.** Each fetched part reads with this binary's part reader, and a Block's scene with the scene reader, as the project will be after the install. A part newer than this binary fails as `part_format`. A part built from itself, more than 16 levels deep or holding more than 1000 parts, and a scene of more than 10000 parts, are refused.
9. **Size.** A command reads and holds at most 256 MiB, and lays out at most 256 MiB and 10000 files and folders, counting each nested copy. A layout in which two paths are one name on a disk that ignores case is refused. Every part a command adds is laid out before any is written, and `orbe add` refuses a `parts` that is a link.
10. **Output.** Every command prints each control character but newline and tab as its escape, whoever wrote the text.
11. **Disk.** A project or a `file://` registry is read only through files, never a pipe or a device, and only inside its own folder, as [Parts](decisions.md#parts-nov-4-2026) says.

## Versions

- A record at `<id>@<version>` never changes once it is served. A change to the item is a new version.
- Versions order by number: by the first, then the second, then the third. `0.10.0` is newer than `0.9.0`. The latest version of an item is the highest this binary can read.
- The site serves the catalog of the newest published release. Each release builds its catalog with `scripts/registry.sh`, the tag's parts and Blocks published onto the catalog of the release before it, and ships it as its own `catalog.tar.gz`. A release from 1.0.0 on never builds on the catalog of a release before 1.0.0. `scripts/registry.sh` reads which it is from the `orbe` of the stored rows, and starts the catalog again from the tag. A stored record and its files keep their bytes, and no later release rebuilds them. The one thing a release says of a version already served is its row's `notice`, which it takes from its own `registry.jsonc`. A notice for a version the catalog does not serve fails the build of that catalog. A version that was never in a release is not published. [Catalog versions](decisions.md#catalog-versions-dec-16-2026) says when the catalog starts again. There is no `released.lock`.
- Each published index row's `orbe` names the orbe the record needs. A stored row keeps the `orbe` it was published with. A new record, a new item or a new version of one, needs the release that publishes it. It also needs at least the `orbe` of every record it depends on, since `orbe add` reads each part it fetches, so a stored part that names a newer orbe raises the Block that runs it. Publishing does not read what a record holds to guess an older orbe, so a row never names an older orbe than its record needs. The cost is that an orbe one release behind sees each record the newer release publishes as needing a newer orbe, until it updates. It keeps the older version of an item that has one, and is told to update for a part or Block that release first publishes. A client picks the newest version whose `orbe` it meets, or says the item needs a newer orbe. It ignores a row whose `orbe` it cannot parse as three numbers.
- `scripts/registry.sh` builds the working tree as the next release, on the catalog of the newest published release, or on none when that release is before 1.0.0 and the next is not. It fails when the working tree holds a part or Block at a version that catalog stores, with other files or other dependencies than the stored record. The site keeps serving the stored bytes at that version, so the change needs a new version. A Block whose parts move to new versions needs one too.
- A Block record names the versions of its parts, so a Block whose parts get new versions takes a new version too.

### Part formats

A `format` names the shape of a file. This orbe reads part formats 1 to 14 and scene formats 1 to 4. Within each list every number names the same shape, the one this page and [decisions.md](decisions.md) describe. Before a format named shape only, it rose with each new key, so files from then carry any of those numbers, and orbe reads them alike. A new part file says 14, and a new scene says 4.

A format rises only when a file's shape changes in a way an older orbe cannot skip, such as a key whose type changes or an object built another way. A new engine kind, key or unit keeps the format. A record needs the orbe of the release that publishes it, as [Versions](#versions) says.

## Caching

`files/<sha256>` is the bytes of that hash, so the site sets `Cache-Control: public, max-age=31536000, immutable` on a 200 for that path. A `<id>@<version>.json` record keeps its bytes from 1.0.0 on. It still revalidates like the index, since a catalog before 1.0.0 could write the same URL anew: the site does not mark it immutable, and a client revalidates it with the asset's ETag. A 404 stays uncached, and so do `index.json` and the schemas, which change in place at the same URL. A client revalidates those, `orbe` once its copy of the index is 60 seconds old. An `https` fetch asks for `%40` where the path has `@`, and the site answers that path with the record. The row's `url` stays `<name>@<version>.json`.

`orbe` uses an index it fetched over `https` for 60 seconds, then fetches it again, and `orbe add`, `orbe update` and `orbe part copy` fetch it sooner when their copy lacks the part or version they need. A record and a file are cached by their SHA-256 under `$XDG_CACHE_HOME/orbe/files/<sha256>`, or `~/.cache/orbe/files/<sha256>` when `XDG_CACHE_HOME` is unset or relative, or `~/Library/Caches/orbe/files/<sha256>` on macOS. A relative `XDG_CACHE_HOME` is ignored. The cache file is opened without following a symlink. It is read only when that open file is a regular file of the length the index or the record names, and that length is at most 64 MiB. The bytes are then checked against the hash. Anything else is a miss, and that object is fetched again. The cache is written by renaming a temporary file in that directory into place. When the directory cannot be created, the command fetches and does not cache. The index is kept beside `files/`, one copy for each registry address, in `index/<sha256 of its URL>`. A URL is fetched at most once in one command. Independent fetches run together, at most 8 at a time. An `https` URL is fetched by running `curl`, which asks for a compressed response and hands orbe the bytes decoded. Once the records and files a command needs are cached, the next command fetches at most the index.

## Where a copy comes from

`orbe add <id>` downloads the latest version of that part or Block from `@orbefab` and writes the published files into the project. A part goes to `parts/<id>/`, and the parts it is built from go to `parts/<id>/parts/<dep>/`. `model.py` and `asset.json` are not in that copy. The GLB is. A Block writes its scene, firmware, tests and README, and the parts its scene names, the same way. The project owns those copies. `orbe check`, `orbe open` and `orbe test` read them as they are and do not compare them to the registry. `orbe add` records each part it writes in `orbe.jsonc`, with its version and the folder hash of the copy as written, nested copies included. That is the record's `hash` for a part that uses no other part. A folder already in `parts/<id>/` that `orbe.jsonc` does not list is recorded as it stands when its files are those of a published version. When they are not, the command stops and names `orbe part copy`, which keeps them as a part of the project's own, and `orbe update --force`, which replaces them. `orbe part` and `orbe update` hash the copy again to say whether it was edited since. `@<registry>/<id>` is refused: on the command line as a usage error, and as a `type` in a scene or a part file, a key of a part file's `uses` or a path into `parts/@<registry>/`, which `orbe check` reports as `scene.type`. This orbe reads `@orbefab` only. The hint names the bare id, or, for a form with no id in it such as `@acme`, says to name the part by its id. `orbe check`, `orbe open` and `orbe test` never use the network.

## A part's 3D model

This section is for the parts in this repo. [Parts of your own](parts.md#the-3d-model) has the rules for a user's part.

A part's body model is `<id>.glb`, built from `model.py` in its folder. Users never build it, and it stays off CI. `scripts/model.sh <id>` runs each named part's `model.py` into a temporary folder, then runs the asset step, `packages/asset-step/asset-step.mjs`, on those parts. The script needs ids, or `--all` for every part that has `model.py`. The asset step does not run `model.py`. With `--raw`, it reads the GLB and anchors that `model.py` wrote there, and not the GLB already in the part folder. Given no ids, it checks every part that has `model.py`. For each part that passes every check, the asset step writes:

- `<id>.glb`, the merged model. The merge keeps the names of the nodes that leg and socket anchors name, and merges pads into the body to save draw calls.
- `<id>.anchors.json`, copied unchanged. A part with no leads of its own, such as `nano-board`, has none.
- `asset.json`, with the source, the SHA-256 and size of each file written, the box in mm, the kept nodes, the draw calls and what each check measured. `source.script` is `model.py`, and `source.sha256` is that file's SHA-256.

`model.py` itself stops, with no files written, when two names printed with `mark.lines` touch or are too close to read as two, and `glb.write` says which two and where. The gap must be 0.4 of the smaller name's height on one line, and 0.2 between two lines. A chip's own lines, which `ic.label` draws, don't count.

A part that fails a check gets no files. The step prints the check and the reason, goes on to the next part, and exits 1 at the end. Files from an earlier run stay as they were. An input the step cannot read, such as an anchors file with no `also` list, fails its part the same way. The same bytes on every run are proven on Linux x86_64.

### The checks

Lengths are in the part frame, in mm with +Z up and the seating plane at z = 0.

A lead is the mesh of the node an anchor names. The anchors check takes a lead's tip from that node's own vertices, so a node whose mesh sits on a child node fails. Seating and composition exempt the nodes the anchors name in `node` and `also`, and not the nodes under them. A vertex whose coordinates are not finite numbers fails on any node, the exempt nodes included. On a lead's own node the anchors check, which runs first, fails it; elsewhere seating and composition do.

| Check | Passes when |
| --- | --- |
| frame | The scene has one root node, and it carries only glTF's -90 degree turn about X. |
| anchors | Each anchor has an integer `lead`, a `node` name, an `also` list of names, an `at` and a unit `axis` of three numbers each, and a `kind` of leg, socket or pad. Each lead in `pins` has exactly one anchor, and each anchor's lead is in `pins`. Each anchor's `node` and every node in its `also` exist once. `node` has vertices of its own. Its tip, the centroid of its vertices within 0.001 mm of the furthest along `axis`, is within 0.01 mm of `at`. Leads drawn as one mesh name one `node`, and each tip is then taken from the vertices within 1 mm of the line through `at` along `axis`. A socket cut into the body, such as a breadboard's hole, has `"node": null`, and some vertex of the model is within 1 mm of its `at`. |
| seating | No node reaches more than 0.01 mm below z = 0, except the nodes an anchor names. |
| names | Each node that `view` and `joints` name exists once. A joint's `<child>/<node>` exists once in that child's merged GLB. |
| merge | The merge keeps the nodes that `view` and `joints` name, other than a child's, and the `node` and `also` of each anchor. A socket with no node keeps none. Every other node loses its name and joins one mesh per material, and identical meshes are shared. Each kept node exists once afterwards, and the scene still has nodes to draw. |
| size | The model has at most 8,000 triangles and 250 kB, and at most 25,000 triangles with the parts on it. `packages/asset-step/limits.mjs` lists the parts that are over, at their size, and each of those may only shrink. |
| composition | Only for a part with children. The part's model, each child's model and each model below those, placed by each parent's `layout` with its full rotation, stay within 0.01 mm of z = 0 or above, except at the nodes their anchors name. An `at` of two numbers sits at z = 0. A child is the merged GLB in its folder, where pads have no names, so a pad of such a child that reaches below z = 0 fails composition by name. A part that holds itself fails. |

Composition needs each child's `asset.json`. A part with children and no body of its own has none, so a part that holds one fails composition, and the children below it are not placed. `part.jsonc` does not say whether a part has a body, so the step cannot tell such a part from one whose model has not been brought in yet.

### What cargo test checks

`cargo test` checks every catalog part, without Node. Every part must have `model.py`, `<id>.glb` and `asset.json`. The hashes and sizes in `asset.json` must match the files, and `model.py`'s SHA-256 must equal `source.sha256`, with a mismatch telling you to run `scripts/model.sh <id>`. The anchors' leads must equal the leads in `pins`, and each anchor's `at` must sit inside the box `asset.json` records, with a unit `axis`. The test reads the node names from the GLB's JSON chunk. They must equal `kept_nodes`, and `kept_nodes` must equal what the merge keeps by `part.jsonc` and the anchors, with each anchor's `node` and `also` in the GLB once. The test reads no vertices, so the geometry checks stay with the asset step and `scripts/check-assets.sh`.

## Not in this version

- Running a Block's tests during the build. `orbe test` checks those. The build runs the same check as `orbe check` on every Block scene, and on every part at its examples, as [What the build checks](#what-the-build-checks) says.
- A part or Block that uses a part from another registry. The dependency grammar has room for it, and the build refuses it today.
