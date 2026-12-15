---
name: release
description: Release orbe. Cut, check, tag and publish a vX.Y.Z release, including the patch-release path, card pictures, draft archive checks and newcomer install. Use when explicitly preparing, tagging, checking or publishing an orbe release.
disable-model-invocation: true
metadata:
  internal: "true"
---

# Releasing

Follow these steps in order for every release tag `vX.Y.Z`.

A release is a patch when, since the last release tag, nothing under `packages/` changed and `Cargo.lock` did not change, and a minor otherwise. `scripts/next-version.sh` holds that rule. A patch bumps only the last number of the version, and a minor bumps the middle number and zeroes the last. A patch skips the speed check in step 3 and step 4, because CI runs the engine, viewer and site checks on main and those two checks only catch engine or viewer changes. It also skips step 8 when no part or Block changed since the last tag. Every other step still runs, including main CI, the draft's Linux check, the Mac check, the release draft, publishing and the newcomer install.

Run this before step 5. It prints `X.Y.Z`, the version this release takes by that rule. The registry names the same version on a part whose format no tag reads, so the release must take it.

```sh
git fetch origin --tags
scripts/next-version.sh origin/main
```

## Before the tag

1. Read what the tag will ship. Every new part, Block and skill has to work end to end, and work that is not ready stays unwired, with no scene key, Block, skill or README line.

```sh
git diff --stat vPREV..main -- parts blocks apps/orbe/skills skills README.md registry.jsonc
```

2. Install dependencies on a clean checkout of main, remove the last site build, and leave more than 50G free on `/`. If the site typecheck cannot find a package `package.json` lists, delete `apps/site/node_modules` and run the install again.

```sh
pnpm install --frozen-lockfile
rm -rf .scratch/site apps/site/dist
df -h /
```

3. Confirm that the `CI` workflow on `main` is green on the commit to be tagged, then run the WPA2-PSK replay test and, alone on a quiet machine, the speed checks. `scripts/check-speed.sh` times the browser. `scripts/run-hashes.sh --time` checks every Block against the floor in `scripts/block-speed-floors`. `CI` on `main` covers every other check in `scripts/check.sh full`; the replay test's capture host refuses CI runners. After step 5 merges, confirm `CI` on `main` is green on that commit too before tagging. If `scripts/check-speed.sh` misses and the load average it prints at the start is above about 4, run it again once the machine is quiet.

```sh
git fetch origin
gh run list --workflow ci.yml --branch main --commit "$(git rev-parse origin/main)" --limit 1
packages/engine/scripts/blobs.sh --induction >/dev/null
scripts/queue.sh cargo nextest run -p orbe-net --test induction
scripts/check-speed.sh
scripts/run-hashes.sh --time
```

A patch skips `scripts/check-speed.sh` and `scripts/run-hashes.sh --time` and still confirms that `CI` on `main` is green.

4. Run the ESP32-S3 differential check on Linux.

```sh
scripts/diff-esp32s3.sh
```

A patch skips this step.

5. Bump the workspace version with `scripts/bump-version.sh`, and merge that pull request before the tag. The script updates `Cargo.toml`, `docs/engine/run-folder.md` and `Cargo.lock`, and fails if `Cargo.lock` changes anything other than workspace crate `version` lines.

```sh
scripts/bump-version.sh X.Y.Z
```

## Tag

6. Hold merges to main from here until publishing. Each push to main deploys the site when `SITE_DEPLOY` is `1`, and that deploy builds the catalog from tags, so a merge before the new card pictures are on main fails the site check and leaves the live catalog behind the release.

7. Tag the current `origin/main` and push the tag, then wait until the Release workflow passes. It builds Linux x86_64 and macOS arm64 into a draft and does not publish.

```sh
git fetch origin
git tag -a vX.Y.Z -m "orbe X.Y.Z" origin/main
git push origin vX.Y.Z
```

## Between the tag and publishing

8. In a checkout of the tag, draw the card pictures, look at a few new ones, commit `apps/site/pictures`, and open the pull request. The pictures read the catalog built from tags, so they can be drawn only after the tag exists, and the pull request waits for CI and stays unmerged until publishing.

```sh
pnpm install --frozen-lockfile
scripts/site.sh
pnpm --filter @orbe/site pictures
```

A patch skips this step when no part or Block changed since the last tag.

```sh
git diff --quiet vPREV origin/main -- parts blocks
```

That exits 0 when the patch skips this step.

9. Download the draft's Linux archive, check that the Release workflow attested its build, and run the release check on it. A failed `gh attestation verify` means the archive did not come from this repository's Release workflow, so stop and do not publish.

```sh
gh release download vX.Y.Z --dir .scratch/release-linux \
  --pattern 'orbe-*-x86_64-unknown-linux-gnu.tar.gz' \
  --pattern 'orbe-*-x86_64-unknown-linux-gnu.tar.gz.sha256'
gh attestation verify .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz --repo orbefab/orbe
scripts/check-release.sh .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
```

10. On an Apple silicon Mac, verify the attestation of the draft's `aarch64-apple-darwin` archive and run `scripts/check-release.sh` on it.

```sh
gh release download vX.Y.Z --dir .scratch/release-mac \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz' \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz.sha256'
gh attestation verify .scratch/release-mac/orbe-X.Y.Z-aarch64-apple-darwin.tar.gz --repo orbefab/orbe
scripts/check-release.sh .scratch/release-mac/orbe-X.Y.Z-aarch64-apple-darwin.tar.gz
```

11. Write the draft notes for someone installing this release, check each line against the code or a skill, and leave unwired work out. Keep the release a draft, with the title `orbe X.Y.Z`.

```sh
gh release edit vX.Y.Z --draft=true --title "orbe X.Y.Z" --notes-file RELEASE_NOTES.md
```

## Publish

12. Publish the release and then merge the pictures pull request, so the push that deploys the site carries the new card pictures. Watch the Site workflow until it passes.

```sh
gh release edit vX.Y.Z --draft=false --latest
```

13. Install the published release the way a newcomer does, into an empty directory. `"$dir/orbe" --version` prints `X.Y.Z`, `"$dir/orbe" search` finds a new part, and a new Block installs from the live catalog and passes its tests.

```sh
dir=$(mktemp -d)
curl -fsSL https://orbefab.com/orbe/install.sh | sh -s -- --dir "$dir"
"$dir/orbe" --version
"$dir/orbe" search <new part>
mkdir "$dir/project" && cd "$dir/project"
"$dir/orbe" add <new Block> && "$dir/orbe" test
```
