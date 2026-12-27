---
name: release
description: Release orbe. Cut, check, tag and publish a vX.Y.Z release, including the patch or minor version, the by-hand checks it needs, card pictures, draft archive checks and newcomer install. Use when explicitly preparing, tagging, checking or publishing an orbe release.
disable-model-invocation: true
metadata:
  internal: "true"
---

# Releasing

Follow these steps in order for every release tag `vX.Y.Z`.

Release when a planned milestone is done. A release that adds a part, a Block, a format or a feature is a minor. A fixes-only release between milestones is a patch. `scripts/next-version.sh` lists what changed since the last tag. Propose the number from that list, and ask the maintainer before you bump. A patch bumps only the last number of the version, and a minor bumps the middle number and zeroes the last.

The by-hand checks follow what changed, not the kind of release. `scripts/release-checks.sh` prints one line for each. A line is `no` only when every path that changed since the tag is on that check's list of paths that feed none of it, and `yes` with the first paths that call for it otherwise. Its header holds the lists. A check that prints `no` is skipped, since CI on main runs every other check.

| Line | Check |
| --- | --- |
| `qemu-diff` | the ESP32 and ESP32-S3 differential check in step 4 |
| `replay` | the WPA2-PSK replay test in step 3 |

Run both before step 6.

```sh
git fetch origin --tags
scripts/next-version.sh origin/main
scripts/release-checks.sh origin/main
```

## Before the tag

1. Read what the tag will ship. Every new part, Block and skill has to work end to end, and work that is not ready stays unwired, with no scene key, Block, skill or README line. Each unwired feature whose GitHub milestone is this release is launched or deleted before the tag. Update [docs/limits.md](../../../docs/limits.md) when a limit goes away.

```sh
git diff --stat vPREV..main -- parts blocks apps/orbe/skills skills README.md registry.jsonc
```

2. Install dependencies on a clean checkout of main, remove the last site build, and leave more than 50G free on `/`. If the site typecheck cannot find a package `package.json` lists, delete `apps/site/node_modules` and run the install again.

```sh
pnpm install --frozen-lockfile
rm -rf .scratch/site apps/site/dist
df -h /
```

3. Confirm that the `CI` workflow on `main` is green on the commit to be tagged. `CI` on `main` covers every check in `scripts/check.sh full` but the replay test, whose capture host refuses CI runners. Its `block speed` job holds each Block with a speed floor to it and passes a Block with none, which `scripts/release-checks.sh` then refuses. After steps 5 and 6 merge, confirm `CI` on `main` is green on that commit too before tagging.

```sh
git fetch origin
gh run list --workflow ci.yml --branch main --commit "$(git rev-parse origin/main)" --limit 1
```

When `replay` is `yes`, run the WPA2-PSK replay test.

```sh
packages/engine/scripts/blobs.sh --induction >/dev/null
scripts/queue.sh cargo nextest run -p orbe-net --test induction
```

4. When `qemu-diff` is `yes`, run the differential check of both ESP32 chips on Linux.

```sh
scripts/diff-qemu.sh
```

5. Draw the card pictures from main and merge them before the tag, so the pictures match the catalog this release serves. `scripts/site.sh` builds the working tree at this commit's orbe version, on the catalog of the newest published release. For 1.0.0 that release is a 0.x one, so `scripts/registry.sh` starts the catalog again from the tree.

```sh
git switch -c pictures-X.Y.Z origin/main
scripts/site.sh
pnpm --filter @orbe/site pictures
node apps/site/scripts/pictures.ts check
git status --short apps/site/pictures
```

When it drew new pictures, open each one. No check judges how a picture looks, so a wrong one ships with the tag unless you see it. After an engine or viewer change, draw them all again with `pnpm --filter @orbe/site pictures -- --all`, since the check does not see such a change. Fix what is wrong, commit `apps/site/pictures`, open the pull request and merge it once CI passes. When `git status` lists nothing, there is no pull request. From this merge until publishing, a push to main does not deploy, and the site keeps the last release. The Site workflow builds on the published catalog, and its pictures check fails there. Its build may fail before that, when main refuses a part of that catalog, as after a rule for parts got stricter. Either one ends when the release is published, so there is nothing to fix.

6. Bump the workspace version with `scripts/bump-version.sh`, and merge that pull request before the tag. The script updates `Cargo.toml`, `docs/engine/run-folder.md`, `Cargo.lock` and the plugin's two `plugin.json` files, and fails if `Cargo.lock` changes anything other than workspace crate `version` lines.

```sh
scripts/bump-version.sh X.Y.Z
```

Once it merges, run the Release workflow as a dry run of main and wait for it to pass. Download its `catalog` artifact and count its records by the orbe each needs. The rows at X.Y.Z are what this release publishes, and the rest is what the last release served. At 1.0.0 every row is at 1.0.0.

```sh
gh workflow run release.yml --ref main
gh run list --workflow release.yml --branch main --limit 1
gh run download RUN_ID --name catalog --dir .scratch/dry-run-catalog
tar -xzf .scratch/dry-run-catalog/catalog.tar.gz -C .scratch/dry-run-catalog
jq -r '.items[] | "\(.orbe) \(.type)"' .scratch/dry-run-catalog/index.json | sort | uniq -c
```

## Tag

7. Tag the current `origin/main` and push the tag, then wait until the Release workflow passes. It builds Linux x86_64, Linux arm64 and macOS arm64, installs each archive on its own runner and runs every Block's tests with it, builds `catalog.tar.gz`, the tag's parts and Blocks published onto the catalog of the newest published release, or a catalog of the tag alone at 1.0.0, runs `orbe check` on every Block stored there since 1.0.0, then puts the archives and the catalog in a draft. It does not publish.

Its `Part models` job runs the `packages/cad` tests and rebuilds every part model, and a failed test or build fails the run and holds the draft. Its last step compares the rebuilt models with the commit and reports a change as a warning without failing the run, since a model can build to other GLB bytes on another CPU. When that step reports a change, read the diff in its log. A GLB hash that moved at the same size can come from the runner's CPU, which the log names. Any other change means a committed model is stale. The tag already holds those files, so rebuild that part with `scripts/model.sh <id>` on main for the next release.

```sh
git fetch origin
git tag -a vX.Y.Z -m "orbe X.Y.Z" origin/main
git push origin vX.Y.Z
```

## Between the tag and publishing


8. On a Linux x86_64 machine, download the draft's Linux archives, check that the Release workflow attested each build, and run the release check on the x86_64 one. A failed `gh attestation verify` means the archive did not come from this repository's Release workflow, so stop and do not publish. The `Linux arm64` job already ran the release check and the Block tests on an arm64 runner, so the arm64 archive takes the checksum and the attestation here.

```sh
gh release download vX.Y.Z --dir .scratch/release-linux \
  --pattern 'orbe-*-unknown-linux-gnu.tar.gz' \
  --pattern 'orbe-*-unknown-linux-gnu.tar.gz.sha256'
(cd .scratch/release-linux && sha256sum -c ./*.sha256)
gh attestation verify .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz --repo orbefab/orbe
gh attestation verify .scratch/release-linux/orbe-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz --repo orbefab/orbe
scripts/check-release.sh .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
```

9. Check the macOS build. The Release run from step 7 built the `aarch64-apple-darwin` archive on a hosted macOS runner and ran `scripts/check-release.sh` and every Block's tests on it there before attesting it, so its `macOS arm64` job passing is the macOS check. That job opens no browser, and nothing checks the page opening in a Mac's browser. On any machine, download that archive from the draft, check its checksum, and verify its attestation. A failed check or verify means the archive is not the one that job built, so stop and do not publish. On macOS use `shasum -a 256 -c` for `sha256sum -c`.

```sh
gh release download vX.Y.Z --dir .scratch/release-mac \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz' \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz.sha256'
(cd .scratch/release-mac && sha256sum -c orbe-X.Y.Z-aarch64-apple-darwin.tar.gz.sha256)
gh attestation verify .scratch/release-mac/orbe-X.Y.Z-aarch64-apple-darwin.tar.gz --repo orbefab/orbe
```

10. Write the draft notes for someone installing this release, check each line against the code or a skill, and leave unwired work out. Each part and Block version this release first publishes needs this orbe, so say that an older orbe is told to update for those. Keep the release a draft, with the title `orbe X.Y.Z`.

```sh
gh release edit vX.Y.Z --draft=true --title "orbe X.Y.Z" --notes-file RELEASE_NOTES.md
```

## Publish

Ask the maintainer before you publish.

11. Publish the release, then deploy the site. The Site workflow deploys the `catalog.tar.gz` of the newest published release, so the live catalog serves the new tag. Watch the Site workflow until it passes.

```sh
gh release edit vX.Y.Z --draft=false --latest
gh workflow run site.yml --ref main -f deploy=true
```

12. Install the published release the way a newcomer does, into an empty directory, on Linux x86_64. The script picks the archive for the machine it runs on, so also run it on Linux arm64 or macOS arm64 when such a machine is at hand. `"$dir/orbe" --version` prints `X.Y.Z`, `"$dir/orbe" search` finds a new part, and a new Block installs from the live catalog and passes its tests.

```sh
dir=$(mktemp -d)
curl -fsSL https://orbefab.com/orbe/install.sh | sh -s -- --dir "$dir"
"$dir/orbe" --version
"$dir/orbe" search <new part>
mkdir "$dir/project" && cd "$dir/project"
"$dir/orbe" add <new Block> && "$dir/orbe" test
```

13. Change the orbe version in [docs/ci.md](../../../docs/ci.md) to `X.Y.Z` and merge that. The guide installs a fixed version, so it can only name this one once it is published. Step 12's test run prints the version line for the guide's two samples.
