# Releasing

Follow these steps in order for every release tag `vX.Y.Z`.

A release is a patch when, since the last release tag, nothing under `packages/` changed and no dependency in `Cargo.lock` changed. The workspace crates' own `version` lines from step 6 do not count. A patch bumps only the last number of the version. It skips steps 3, 4 and 5, because CI runs the engine, viewer and site checks on every pull request and those three steps only catch engine or viewer changes. It also skips step 9 when no part or Block changed since the last tag. Every other step still runs, including the draft's Linux check, the Mac check, the release draft, publishing and the newcomer install.

The release is a patch when this exits 0. `vPREV` is the last release tag.

```sh
last=vPREV
strip_lock() {
  # A package with no source line is a workspace crate. Drop only its version line.
  git show "$1:Cargo.lock" | awk '
    function flush() {
      if (n == 0) return
      src = 0
      pkg = (line[1] ~ /^\[\[package\]\]/)
      for (i = 1; i <= n; i++) if (line[i] ~ /^source = /) src = 1
      for (i = 1; i <= n; i++) {
        if (pkg && !src && line[i] ~ /^version = /) continue
        print line[i]
      }
      n = 0
    }
    /^\[\[package\]\]/ { flush(); line[++n] = $0; next }
    { line[++n] = $0 }
    END { flush() }
  '
}
git diff --quiet "$last" origin/main -- packages/ &&
  diff -q <(strip_lock "$last") <(strip_lock origin/main)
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

3. Run the full check on a quiet machine. If the speed check misses and the load average it prints at the start is above about 4, run `scripts/check-speed.sh` alone, and run `scripts/check.sh web` as well when `full` stopped before `web`.

```sh
scripts/check.sh full
```

A patch skips this step.

4. Run the ESP32-S3 differential check on Linux. `scripts/diff_esp32s3.py` passes `filter="data"` to `tarfile.extractall`, which needs Python 3.12 or later, or a patch release at or after 3.8.17, 3.9.17, 3.10.12 or 3.11.4.

```sh
scripts/diff-esp32s3.sh
```

A patch skips this step.

5. On a machine whose rustc host is `x86_64-unknown-linux-gnu`, build a Linux release archive, check it, and delete the output.

```sh
scripts/release-build.sh x86_64-unknown-linux-gnu --out .scratch/release
scripts/check-release.sh .scratch/release/orbe-*.tar.gz
rm -rf .scratch/release
```

A patch skips this step.

6. Set the workspace version in `Cargo.toml`, update the `engine_version` example and the current-version sentence in `docs/engine/run-folder.md`, and merge that pull request before the tag. `cargo update --workspace --offline` should change only the workspace crates' `version` lines in `Cargo.lock`.

```sh
cargo update --workspace --offline
```

## Tag

7. Hold merges to main from here until publishing. Each push to main deploys the site when `SITE_DEPLOY` is `1`, and that deploy builds the catalog from tags, so a merge before the new card pictures are on main fails the site check and leaves the live catalog behind the release.

8. Tag the current `origin/main` and push the tag, then wait until the Release workflow passes. It builds Linux x86_64 and macOS arm64 into a draft and does not publish.

```sh
git fetch origin
git tag -a vX.Y.Z -m "orbe X.Y.Z" origin/main
git push origin vX.Y.Z
```

## Between the tag and publishing

9. In a checkout of the tag, draw the card pictures, look at a few new ones, commit `apps/site/pictures`, and open the pull request. The pictures read the catalog built from tags, so they can be drawn only after the tag exists, and the pull request waits for CI and stays unmerged until publishing.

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

10. Download the draft's Linux archive and run the release check on it. The check reads the `.sha256` file beside the archive.

```sh
gh release download vX.Y.Z --dir .scratch/release-linux \
  --pattern 'orbe-*-x86_64-unknown-linux-gnu.tar.gz' \
  --pattern 'orbe-*-x86_64-unknown-linux-gnu.tar.gz.sha256'
scripts/check-release.sh .scratch/release-linux/orbe-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
```

11. On an Apple silicon Mac, run `scripts/check-release.sh` on the draft's `aarch64-apple-darwin` archive.

```sh
gh release download vX.Y.Z --dir .scratch/release-mac \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz' \
  --pattern 'orbe-*-aarch64-apple-darwin.tar.gz.sha256'
scripts/check-release.sh .scratch/release-mac/orbe-X.Y.Z-aarch64-apple-darwin.tar.gz
```

12. Write the draft notes for someone installing this release, check each line against the code or a skill, and leave unwired work out. Keep the release a draft, with the title `orbe X.Y.Z`.

```sh
gh release edit vX.Y.Z --draft=true --title "orbe X.Y.Z" --notes-file RELEASE_NOTES.md
```

## Publish

13. Publish the release and then merge the pictures pull request, so the push that deploys the site carries the new card pictures. Watch the Site workflow until it passes.

```sh
gh release edit vX.Y.Z --draft=false --latest
```

14. Install the published release the way a newcomer does, into an empty directory. `"$dir/orbe" --version` prints `X.Y.Z`, `"$dir/orbe" search` finds a new part, and a new Block installs from the live catalog and passes its tests.

```sh
dir=$(mktemp -d)
curl -fsSL https://orbefab.com/orbe/install.sh | sh -s -- --dir "$dir"
"$dir/orbe" --version
"$dir/orbe" search <new part>
mkdir "$dir/project" && cd "$dir/project"
"$dir/orbe" add <new Block> && "$dir/orbe" test
```
