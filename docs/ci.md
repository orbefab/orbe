# Run your tests on GitHub after every push

Your project has orbe tests in `tests/`, and they pass on your computer. With one more file, GitHub builds your sketch and runs those tests each time you push.

## Ask your agent

Paste this in your project.

```text
Make GitHub build my sketch and run my orbe tests after every push.
Follow https://github.com/orbefab/orbe/blob/main/docs/ci.md and use its file for my board.
Put in my sketch's folder, the libraries it uses and the version `orbe --version` prints.
Before I push, check that parts/ and orbe.jsonc are in git, then tell me where to see the result.
```

## The three steps

A service that runs commands for you after a push is called CI. GitHub has one built in, and on any other the steps are the same.

1. Install a fixed version of orbe, so a new release never changes your results by surprise.
2. Build the sketch. An old program would pass with old code, so build it fresh each time.
3. Run `~/.local/bin/orbe test`. It exits with 0 when every test passes, and with another number when one fails.

## The file for GitHub

Save this as `.github/workflows/orbe.yml`. It is for an Arduino Nano.

```yaml
name: orbe tests
on: push
jobs:
  test:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - uses: arduino/setup-arduino-cli@v2
      - name: Install orbe
        run: curl -fsSL https://orbefab.com/orbe/install.sh | sh -s -- --version 1.0.0
      - name: Build the sketch
        run: |
          arduino-cli core install arduino:avr@1.8.8
          arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/button
      - name: Run the tests
        run: ~/.local/bin/orbe test
```

Change `firmware/button` to your sketch's folder. The program has to land where `scene.jsonc` looks for it, here `build/button.ino.hex`. If the sketch uses a library, add a line such as `arduino-cli lib install Servo@1.2.2` before the `compile` line. For another board, change `--fqbn` to the one you build with, such as `arduino:avr:uno` for an Uno.

**For an ESP32-S3**, the two lines that build are these, again with your sketch's folder.

```yaml
          arduino-cli core install esp32:esp32@3.3.12 --additional-urls https://espressif.github.io/arduino-esp32/package_esp32_index.json
          arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/button
```

**With PlatformIO**, leave out the `setup-arduino-cli` line, and build with this step. Your `platformio.ini` already names the board and the libraries, and your scene names the program PlatformIO writes, such as `.pio/build/nano/firmware.hex`.

```yaml
      - name: Build the sketch
        run: pipx run platformio run
```

## What you see

Open the Actions tab of your repo on GitHub. A green check means the sketch builds and every test passes. The step **Run the tests** then prints this.

```text
PASS tests/button.test (scene.jsonc)
1 passed, 0 failed
Build scene.jsonc: clean, 156ms simulated
  orbe 1.0.0, catalog @orbefab 00f32be5, scene 059ee88c, parts 69f7dd4e, firmware 30eab260
```

Your project may print a few more lines, such as `near` and `accepted`. They are notes, and they never fail a run.

A red cross means a step failed. Click it to see which one. Here someone changed the sketch, and the LED no longer goes off when the button is released. The first line names the test, its line and what it expected.

```text
FAIL tests/button.test:10 (scene.jsonc): expect @led1 off
  error[expect_failed]: expected @led1 off at t=154ms
    expected: @led1 off
    actual:   led1 lit, i=11.3 mA, brightness=11.3 mA over 20ms
0 passed, 1 failed
Build scene.jsonc: 1 failed test, 154ms simulated
  orbe 1.0.0, catalog @orbefab 00f32be5, scene 059ee88c, parts 69f7dd4e, firmware 8c3c6488
```

## Good to know

- **Parts.** Commit `parts/` and `orbe.jsonc` with your project. The tests read your parts from `parts/`, and `orbe.jsonc` says which versions they are.
- **A project in a subfolder.** Add these lines under `runs-on`, with your folder. The file itself stays in `.github/workflows/` at the top of the repo.

  ```yaml
      defaults:
        run:
          working-directory: my/folder
  ```

- **Time.** For a small sketch, a Nano takes about 25 seconds and an ESP32-S3 under 2 minutes. Most of that is the build.
- **Cost.** A public repo pays nothing on GitHub's standard machines, which this file uses. A private one draws on the usage your plan includes each month. [GitHub's billing page](https://docs.github.com/en/billing/concepts/product-billing/github-actions) has the details.
