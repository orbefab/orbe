---
name: release
description: Release orbe. Cut, check, tag and publish a vX.Y.Z release, including the patch or minor version, the by-hand checks it needs, card pictures, draft archive checks and newcomer install. Use when explicitly preparing, tagging, checking or publishing an orbe release.
disable-model-invocation: true
metadata:
  internal: "true"
---

# Releasing

Follow these steps in order for every release tag `vX.Y.Z`.

`scripts/next-version.sh` prints `X.Y.Z`, the version this release takes. It names a patch only when every path that changed since the last tag ships nothing a user runs or reads, such as docs, CI config other than the release build, the site and tests. Its header lists those paths. Any other path makes a minor, a path nobody listed included, and stderr names what changed, by part, Block, crate or app. A patch bumps only the last number of the version, and a minor bumps the middle number and zeroes the last.

The script cannot tell a fix from a feature, so a minor can be taken as a patch by hand. Read each change it names, and take the patch only when all of these hold.

- No format version changed. The script says so when one did. The registry then names the minor on a part in that format, so the release must take it.
- `scripts/next-version.sh --runs origin/main` says every run gives the same result. A changed run is a change a user sees. A commit not yet in the cache of `scripts/main-baseline.sh` takes about ten minutes under the shared check lock, so run it on its own.
- No change adds or changes a command, flag, setting, part, Block, chip feature or skill text a user acts on. Equal runs do not show this, since a new feature needs no run to change.

Then bump to `X.Y.(Z+1)` in step 5 in place of what the script printed, and say in that pull request why each change is a fix.

The by-hand checks follow what changed, not the kind of release. `scripts/release-checks.sh` prints one line for each. A line is `no` only when every path that changed since the tag is on that check's list of paths that feed none of it, and `yes` with the first paths that call for it otherwise. Its header holds the lists. A check that prints `no` is skipped, since CI on main runs every other check.

| Line | Check |
| --- | --- |
| `speed` | the speed checks in step 3 |
| `esp32s3-diff` | the ESP32-S3 differential check in step 4 |
| `replay` | the WPA2-PSK replay test in step 3 |

Run both before step 5.

```sh
git fetch origin --tags
scripts/next-version.sh origin/main
scripts/release-checks.sh origin/main
```

## Before the tag

1. Read what the tag will ship. Every new part, Block and skill has to work end to end, and work that is not ready stays unwired, with no scene key, Block, skill or README line. Each unwired feature whose GitHub milestone is this release is launched or deleted before the tag.

```sh
git diff --stat vPREV..main -- parts blocks apps/orbe/skills skills README.md registry.jsonc
```

2. Install dependencies on a clean checkout of main, remove the last site build, and leave more than 50G free on `/`. If the site typecheck cannot find a package `package.json` lists, delete `apps/site/node_modules` and run the install again.

```sh
pnpm install --frozen-lockfile
rm -rf .scratch/site apps/site/dist
df -h /
```

3. Confirm that the `CI` workflow on `main` is green on the commit to be tagged. `CI` on `main` covers every check in `scripts/check.sh full` but the speed check, which needs a quiet machine, and the replay test, whose capture host refuses CI runners. After step 5 merges, confirm `CI` on `main` is green on that commit too before tagging.

```sh
git fetch origin
gh run list --workflow ci.yml --branch main --commit "$(git rev-parse origin/main)" --limit 1
```

When `replay` is `yes`, run the WPA2-PSK replay test.

```sh
packages/engine/scripts/blobs.sh --induction >/dev/null
scripts/queue.sh cargo nextest run -p orbe-net --test induction
```

When `speed` is `yes`, run the speed checks alone on a quiet machine. `scripts/check-speed.sh` times the browser. `scripts/run-hashes.sh --time` checks every Block against the floor in `scripts/block-speed-floors`. If `scripts/check-speed.sh` misses and the load average it prints at the start is above about 4, run it again once the machine is quiet.

```sh
scripts/check-speed.sh
scripts/run-hashes.sh --time
```

4. When `esp32s3-diff` is `yes`, run the ESP32-S3 differential check on Linux.

```sh
scripts/diff-esp32s3.sh
```

5. Bump the workspace version with `scripts/bump-version.sh`, and merge that pull request before the tag. The script updates `Cargo.toml`, `docs/engine/run-folder.md` and `Cargo.lock`, and fails if `Cargo.lock` changes anything other than workspace crate `version` lines.

```sh
scripts/bump-version.sh X.Y.Z
```

## Tag

6. Hold merges to main from here until publishing. Each push to main deploys the site when `SITE_DEPLOY` is `1`, and that deploy builds the catalog from tags, so a merge before the new card pictures are on main fails the site check and leaves the live catalog behind the release.

7. Tag the current `origin/main` and push the tag, then wait until the Release workflow passes. It builds Linux x86_64, Linux arm64 and macOS arm64, installs each archive on its own runner and runs every Block's tests with it, then puts the archives in a draft. It does not publish.

Its `Part models` job runs the `packages/cad` tests and rebuilds every part model, and a failed test or build fails the run and holds the draft. Its last step compares the rebuilt models with the commit and reports a change as a warning without failing the run, since a model can build to other GLB bytes on another CPU. When that step reports a change, read the diff in its log. A GLB hash that moved at the same size can come from the runner's CPU, which the log names. Any other change means a committed model is stale. The tag already holds those files, so rebuild that part with `scripts/model.sh <id>` on main for the next release.

```sh
git fetch origin
git tag -a vX.Y.Z -m "orbe X.Y.Z" origin/main
git push origin vX.Y.Z
```

## Between the tag and publishing

8. In a checkout of the tag, draw the card pictures. The pictures read the catalog built from tags, so they can be drawn only after the tag exists.

```sh
pnpm install --frozen-lockfile
scripts/site.sh
pnpm --filter @orbe/site pictures
git status --short apps/site/pictures
```

When it drew new pictures, look at a few, commit `apps/site/pictures` and open the pull request. It waits for CI and stays unmerged until publishing. When `git status` lists nothing, there is no pull request, and step 12 starts the site deploy by hand.

Skip drawing when nothing the pictures read changed since the last tag, since no picture can change. They read the catalog, built from `parts/`, `blocks/` and `registry.jsonc`, and draw through `packages/`, the site and the viewer. Card pictures merged after the last release do not count. Step 12 then starts the deploy by hand too.

```sh
git diff --quiet vPREV origin/main -- packages parts blocks registry.jsonc apps/site apps/viewer \
  pnpm-lock.yaml ':(exclude)apps/site/pictures'
```

That exits 0 when this step is skipped.

9. On a Linux x86_64 machine, download the draft's Linux archives, check that the Release workflow attested each build, and run the release check on the x86_64 one. A failed `gh attestation verify` means the archive did not come from this repository's Release workflow, so stop and do not publish. The `Linux arm64` job already ran the release check and the Block tests on an arm64 runner, so the arm64 archive takes the checksum and the attestation here.

```sh
gh release download vX.Y.Z --dir .scratch/release-linux \
  --pattern 'orbe-*-unknown-linux-gnu.tar.gz' \
  --pattern 'orbe-*-unknown-linux-gnu.tar.gz.sha256'
(cd .scratch/release-linux && sha256sum -c ./*.sha256)
gh attestation verify .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz --repo orbefab/orbe
gh attestation verify .scratch/release-linux/orbe-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz --repo orbefab/orbe
scripts/check-release.sh .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
```

10. Check the macOS build. The Release run from step 7 built the `aarch64-apple-darwin` archive on a hosted macOS runner and ran `scripts/check-release.sh` and every Block's tests on it there before attesting it, so its `macOS arm64` job passing is the macOS check. That job opens no browser, and nothing checks the page opening in a Mac's browser. On any machine, download that archive from the draft, check its checksum, and verify its attestation. A failed check or verify means the archive is not the one that job built, so stop and do not publish. On macOS use `shasum -a 256 -c` for `sha256sum -c`.

```sh
gh release download vX.Y.Z --dir .scratch/release-mac \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz' \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz.sha256'
(cd .scratch/release-mac && sha256sum -c orbe-X.Y.Z-aarch64-apple-darwin.tar.gz.sha256)
gh attestation verify .scratch/release-mac/orbe-X.Y.Z-aarch64-apple-darwin.tar.gz --repo orbefab/orbe
```

11. Write the draft notes for someone installing this release, check each line against the code or a skill, and leave unwired work out. Keep the release a draft, with the title `orbe X.Y.Z`.

```sh
gh release edit vX.Y.Z --draft=true --title "orbe X.Y.Z" --notes-file RELEASE_NOTES.md
```

## Publish

Ask the maintainer before you publish.

12. Publish the release, then deploy the site, so the live catalog serves the new tag. With a pictures pull request from step 8, merge it, and the push to main deploys the site with the new card pictures. Without one, start the Site workflow on main with deploy on. Watch the Site workflow until it passes.

```sh
gh release edit vX.Y.Z --draft=false --latest
gh workflow run site.yml --ref main -f deploy=true
```

Run the last line only when there is no pictures pull request.

13. Install the published release the way a newcomer does, into an empty directory, on Linux x86_64. The script picks the archive for the machine it runs on, so also run it on Linux arm64 or macOS arm64 when such a machine is at hand. `"$dir/orbe" --version` prints `X.Y.Z`, `"$dir/orbe" search` finds a new part, and a new Block installs from the live catalog and passes its tests.

```sh
dir=$(mktemp -d)
curl -fsSL https://orbefab.com/orbe/install.sh | sh -s -- --dir "$dir"
"$dir/orbe" --version
"$dir/orbe" search <new part>
mkdir "$dir/project" && cd "$dir/project"
"$dir/orbe" add <new Block> && "$dir/orbe" test
```
