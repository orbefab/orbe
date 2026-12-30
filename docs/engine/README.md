# The engine

The engine reads a resolved netlist and writes a deterministic run folder. `orbe-scene` turns a scene into that netlist, and `orbe-session` runs it live.

The input is JSON. The folder holds `manifest.json`, `netlist.json`, `diagnostics.json`, and `observations.json`, and a transient run adds `traces/`. The engine solves resistors, load cells, voltage and current sources, diodes, LEDs, transistors, op-amps, capacitors, inductors, relays, brushed DC motors with their shafts, H-bridge motor drivers, and switches of two and three pins at one operating point or over time, runs ATmega328P, ESP32 and ESP32-S3 firmware instruction by instruction, models devices (`ahct125`, `bme280`, `bmp280`, `cst816`, `dht22`, `ds18b20`, `ds3231`, `hc595`, `hc_sr04`, `hc_sr501`, `hd44780`, `hd44780_i2c`, `hx711`, `max7219`, `mpu6050`, `quadrature_encoder`, `sg90`, `ssd1306`, `st77916`, `ws2812`, plus `pulses_replay` and `spi_replay` test drivers), and reports parts run past their ratings.

## Crates

| Folder | Crate | What it holds |
| --- | --- | --- |
| `packages/engine` | `orbe-engine` | The netlist, the diagnostics, the run folder, and the solver: the operating point, the transient, and the session. It runs a chip model for each chip part. Its `runner` feature adds `orbe-run`, the binary the checks run. |
| `packages/engine/device-check` | `orbe-device-check` | Builds each built-in device's `model.rs` with `orbe-model` and `std` alone, so a device that names anything else fails the workspace build. |
| `packages/model` | `orbe-model` | Unstable. The contract a device implements: `Device`, `I2cTarget`, `PulseTarget`, `SpiTarget` and `DutyTarget`, the plain data they pass, `Time`, `Drive`, `Levels`, `Stop`, the records and the air's frames, and the state containers `HeapPages` and `Sha256`. [model.md](model.md) says what a device implements. |
| `packages/mcu` | `orbe-mcu` | Unstable. The contract a microcontroller's chip crate implements: `Mcu`, the bytes and TWI phases it delivers, the records it sends, and its faults and notes. It depends on `orbe-model` alone. [mcu.md](mcu.md) says what a chip implements. |
| `packages/crypto` | `orbe-crypto` | AES and its block modes, CCM, AES-128-GCM, AES key wrap, SHA-1, SHA-256, HMAC-SHA1, HMAC-SHA256, PBKDF2-HMAC-SHA1, the IEEE 802.11 PRF, the TLS 1.2 SHA-256 PRF, X25519, and RSA Montgomery arithmetic with RSASSA-PKCS1-v1_5 SHA-256, each checked against the known answers of its standard. `orbe-espressif` runs its AES, SHA-1 and RSA arithmetic. |
| `packages/net` | `orbe-net` | Unstable. The network a radio chip's frames reach: an access point on the air, behind the same air calls as `Mcu`, open or WPA2-PSK, with the 4-way handshake and CCMP-128, the subnet behind it, whose router answers ARP, DHCP, ping, DNS, SNTP, server-side TCP, declarative HTTP/1.1 on port 80, and HTTPS on port 443 through a deterministic TLS 1.2 server (`TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256` with X25519, the leaf the client's `server_name` asks for), and runs a built-in MQTT 3.1.1 broker, which closes a connection whose unparsed bytes pass 256 KiB and gives each `mqtt_disconn` row a `reason` of `disconnect`, `tcp_close`, `protocol_error`, `packet_too_large`, `keep_alive_timeout`, `takeover` or `persistent_session`, and a fixed local test CA that builds deterministic X.509 v3 leaf certificates. It depends on `orbe-model`, `orbe-crypto`, and `httparse`. `orbe-engine` runs it as the network of a netlist with `network`. |
| `packages/cores/xtensa` | `orbe-xtensa` | The Xtensa LX6 and LX7 core of the ESP32 and the ESP32-S3, with both generated opcode tables. `gen/regen.sh` regenerates the tables. |
| `packages/cores/avr` | `orbe-avr` | The AVR instruction set. A chip implements its bus. |
| `packages/socs/microchip` | `orbe-microchip` | The ATmega328P around `orbe-avr`, and its bridge on `orbe-mcu`. `orbe-engine` runs it for each `atmega328p` part. |
| `packages/socs/espressif` | `orbe-espressif` | The ESP32-S3 around `orbe-xtensa`: both cores in one time order, its memories, its peripherals and its boot path, from the captured state in `src/s3/boot/state.txt`, and its bridge on `orbe-mcu`. `orbe-engine` runs it for each `esp32s3` part. [esp32s3.md](esp32s3.md) says what it models. The classic ESP32 is beside it, whole from its mask ROM on, as [esp32.md](esp32.md) says, for each `esp32` part. |

`packages/engine/tests/circuits` holds the netlists the tests and checks run, each with its blobs and references. `packages/engine/tests/pack` holds the hard-case pack, circuits where a simpler model could get a verdict wrong, each naming its source. Its [README](../../packages/engine/tests/pack/README.md) says how to add a case. `packages/engine/tests/firmware` holds their firmware sources and images. `packages/engine/scripts` holds the scripts that rebuild that firmware and check run folders apart from the engine.

## Local test CA

`orbe-net` ships a fixed, self-signed RSA-2048 X.509 v3 root certificate (`CN=Orbe Test CA (DO NOT TRUST)`) together with its keypair and a fixed RSA-2048 leaf keypair so closed-world TLS simulation can issue deterministic per-hostname leaf certificates without OS randomness or wall-clock time. Both private keys are public in the repository and test-only; never install the test CA certificate into a real operating system, browser, or physical device trust store.

## Cores and chips

A core crate in `packages/cores` models one instruction set: it fetches, decodes and executes, and reaches memory only through the bus its chip gives it. It never names a vendor's registers or memory map. A chip crate in `packages/socs` models one vendor's chip around a core: its memories, its peripherals and their registers, its clocks and its pins. It never decodes a CPU's instructions. A chip that needs a new instruction set adds a core crate, and a new chip on an existing core adds only a chip crate. A chip crate implements `orbe-mcu` and never depends on the engine. `scripts/check.sh fast` fails when a crate in `packages/cores` depends on a crate in `packages/socs`, when a crate in `packages/socs` depends on `packages/engine`, or when `orbe-mcu` depends on anything but `orbe-model`.

## Two busy cores

An ESP32-S3 and a classic ESP32 run the step that starts first, and the PRO CPU's at a tie. While both cores are busy, `packages/socs/espressif/src/ahead.rs` gives the result of that order without changing cores at every step. In a stretch in which nothing but the cores acts, one core runs alone and logs the RAM it touches, and then the other runs as far. It reads a word as it was at its own cycle. Where it changes a word the first core touched later, the first core goes back and runs again up to there. Any step that reaches past RAM and constant memory, such as an access to a peripheral, ends the stretch and runs in the strict order.

So whatever writes RAM or raises an interrupt must not do so inside a stretch. A new part of a chip does one of these:

- **It acts at a cycle of its own.** It gives that cycle through the chip's `next_event`, where a stretch ends. On the ESP32-S3 it is a new `Peripheral`.
- **It acts when a register is written or read.** Nothing more is needed, since no stretch runs such a step.
- **It acts between two runs of the cores,** as the host's input does. The chip's `run_until` ends the run there.
- **It reads RAM over a while,** as a transfer by DMA does. `plain_store` says no to its buffers.
- **It makes some memory slow or changeable.** `constant` and `code` give `None` there.

What finds a part that does none of them:

- A new field of either chip's `Soc` does not compile until the list above `impl Chip for Soc` has it. A new `Peripheral`, or a new line in the classic ESP32's `Levels`, does not compile until the random test has a program for it.
- A debug build looks at the lines and the RAM after each stretch, and fails if anything but the cores moved them. It finds a register in the wrong group only once a program uses that register, so a new register also goes into the random test.
- The random tests run small programs that fight over the same words on both chips, with those parts at work, and compare each chip with the strict order at random cycles. After a change to either chip, run more of them:

```sh
ORBE_SEEDS=5000 scripts/queue.sh cargo nextest run -p orbe-espressif random_programs
```

## Build and run

The engine's binary is `orbe-run`. It is internal: the tests, the checks and `scripts/run-hashes.sh` run it, and `orbe` does not ship it. It builds only with the `runner` feature of `orbe-engine`. A build of `orbe` or `orbe-wasm` leaves that feature off, so neither builds `orbe-run` or the report it prints.

```sh
scripts/queue.sh cargo build -p orbe-engine --features runner --bin orbe-run
```

`packages/engine/tests/circuits/divider/netlist.json` is a 5 V source, a 1000 ohm resistor, and a 2000 ohm resistor. `#net.vout` is within 1e-8 relative of 10/3 V.

```sh
scripts/queue.sh --light target/debug/orbe-run run packages/engine/tests/circuits/divider/netlist.json --out /tmp/orbe-run-divider
```

A clean run prints one JSON document and exits 0.

```json
{
  "status": "ok",
  "out": "/tmp/orbe-run-divider",
  "errors": 0,
  "warnings": 0,
  "diagnostics": []
}
```

`orbe-run run <netlist> --out <dir> [--blobs <dir>]…` looks up each blob the netlist names as [netlist.md](netlist.md#blobs) says.

`--profile` adds a `profile` object to the report, which says where a run's time went. `counts` holds what the steps and solves cost: landings, rejected and stalled tries, what set each step, Newton iterations by kind, factorisations, the rows probed, and the parts whose capacitance paced the steps most. They are exact and the same on every host. `time` splits the run's wall time, in nanoseconds, into Newton's solves, the chips' cores, the devices on pins and buses, the network, the ratings' checks, and `other`, the rest, such as planning steps and writing rows, with how many times each ran. A part that runs inside another counts only in its own, so the parts add up to `total_ns`. The time covers reading the netlist and the run, not writing the folder. The engine reads no clock itself, so `orbe-run` hands it one, and the run folder is the same bytes with or without `--profile`.

The process exits with one of these codes.

- 0, `ok`. The folder is written. A warning still exits 0.
- 1, `failed`. The folder is written and contains an error diagnostic.
- 2, `usage_error`. The command line is wrong. Nothing is written.
- 3, `io_error`. The netlist cannot be read, or the folder cannot be written. For `view`, the run folder cannot be read, or an image cannot be written.

`--help` and `--version` print plain text and exit 0. Stdout for `run` repeats `diagnostics` in the same order as `diagnostics.json`.

## The run manifest

`scripts/run-hashes.sh` runs every netlist in `packages/engine/tests/circuits` and prints one `sha256  path` line per file those runs wrote. A `manifest.json` line is the hash of that JSON with `created_at` removed, the same removal `packages/engine/scripts/wasi-check.sh` uses when it compares two manifests. Every other file is hashed as written. The lines are sorted by path, so one circuit's files sit together in a diff.

Each Block adds three records. `blocks/<id>/netlist.json` is the netlist v1 its scene resolves to. `blocks/<id>/run/` is every file of that netlist run after `analysis.transient.stop_ps` is set to `2000000000000`, which is 2 s. The scene stops at 7200 s on a 1 ms grid, and `orbe-run` rejects that trace, so the manifest hashes this 2 s run instead. `blocks/<id>/orbe-test` is the stdout of `orbe test -v` on that Block. That stdout includes each `expect`'s measured value. A scene that names blobs, such as a DevKitC-1 app image and its partition table, has those bytes written into a directory, each file named by its SHA-256. The run is given that directory after the ROM cache.

A run that does not exit 0 stops the script. The script names the circuit and the exit code, prints the runner's report on stderr, and exits with that code. A Block test that fails prints its output on stderr and exits with the test's status. The paths are relative to the repo root, so two runs of one build print the same lines.

```sh
scripts/run-hashes.sh > /tmp/engine-before
# rebuild the engine
scripts/run-hashes.sh > /tmp/engine-after
diff -u /tmp/engine-before /tmp/engine-after
```

`--time` adds a `time circuits/<name> <milliseconds>` line for each circuit after the hashes. The number is the median wall time of five runs. It also runs every Block's 2 s netlist three times and prints simulated seconds per wall second. The median is the middle run. The table compares two builds on one machine and holds no Block to a floor. CI's `block speed` job does that, from each Block's session on the CI runner, with `scripts/block-timing.sh --check`. Those extra runs happen only with `--time`. Leave `--time` off when you diff two manifests. The timing waits until the 1-minute load is at most 2.

The runs go through `orbe-run`. `RUNNER` selects the binary `scripts/run-hashes.sh` runs. When `RUNNER` is unset, the script builds release `orbe-run`.

## Comparing a branch

`scripts/compare-runs.sh` runs every Block and every case of the hard-case pack on a base commit and on the working tree, and compares each pair of run folders with `packages/engine/scripts/compare_runs.py`. [run-folder.md](run-folder.md#comparing-two-runs) says what that tool counts as a verdict, a time and a reading.

The base defaults to the merge base of `origin/main` and `HEAD`, and `--base <ref>` names another. `scripts/main-baseline.sh` builds the base once per machine and keeps its release `orbe-run` and the netlist each Block's scene resolved to there, so the base side runs that commit's scenes and parts. The working tree's side runs its own. A Block runs its first 2 s, as in the run manifest. A pack case runs to its own stop, from the working tree's netlist on both sides.

```sh
git fetch origin main
scripts/compare-runs.sh                                  # every Block and pack case, about a minute
scripts/compare-runs.sh nano-button-led pack/hb-20k-fast # only these
scripts/compare-runs.sh --warnings                       # also list each run's warnings
```

The run folders stay in `.scratch/compare/base` and `.scratch/compare/branch`, or under `--out <dir>`, so `compare_runs.py` can compare them again with other options. It exits 0 when every verdict is the same, 1 when one changed, and 2 when it cannot read a run in full, as [run-folder.md](run-folder.md#comparing-two-runs) says.

## Check

[`scripts/check.sh`](../../scripts/check.sh) runs the checks in tiers, and its header says what each tier runs and needs. The header of [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) says what CI runs, and when. `fast` is lint and the Rust tests, except the engine tests marked `#[ignore = "full tier"]`. `full` adds the engine's slower checks: those tests, the Python checkers under `packages/engine/scripts`, each example circuit checked by its script, the WASI and wasm package checks, the speed check, and `web`.

`scripts/core-deps.sh`, in `lint`, fails when a crate in `packages/cores` depends on a crate in `packages/socs`, when a crate in `packages/socs` depends on `packages/engine`, or when `orbe-mcu` depends on anything but `orbe-model`.

The chips' fast paths are checked in the default build, against plain stepping. `counted_runs`, `free_runs`, `steady_runs`, `idle_loops` and `probed_passes` in `packages/socs/microchip/tests` run each skipped AVR loop against single `Cpu::step` calls. `inline`, `passes`, `straight` and `spin` in `packages/cores/xtensa/tests` run each Xtensa program on a bus that keeps its decodes and on one that does not, and require the same stop, core, loads and stores, except that `passes` requires far fewer loads.

`packages/engine/scripts/ngspice_refs.py --check` regenerates each committed ngspice reference in memory and fails when a byte differs, or when a skipped example already has `deck.cir` or `ngspice.json`. For an example with a chip or a relay it builds release `orbe-run` and runs the binary in cargo's target directory, so `CARGO_TARGET_DIR` selects it. [reference.md](reference.md) says what the reference holds. `packages/engine/scripts/wasi-check.sh` runs `orbe-run` built for `wasm32-wasip1` on every example in node and compares each folder with native `orbe-run`. [docs/wasm.md](../wasm.md#tests) describes `scripts/check-wasm.sh`, and [its speed section](../wasm.md#speed) `scripts/check-speed.sh`.

`packages/engine/scripts/blobs.sh` runs before the Rust tests in both tiers. It copies the ESP32-S3 ROM from `packages/scene/rom` into its cache when the cache lacks it, and fetches Espressif's release only when that file is absent or does not hash to the pinned value. No engine example commits the ROM. The dual-core probe test in `packages/socs/espressif/tests/dualcore.rs` runs the ROM from that cache. `full` also runs it with `--induction`, which fetches Wireshark's `wpa-Induction.pcap` into the cache, pinned by its SHA-256. The repo does not commit that capture. The WPA2-PSK replay test in `packages/net/tests/induction.rs` reads it, and skips with a message without it.

No tier builds firmware. `packages/engine/scripts/esp32s3-firmware.sh` rebuilds the bare-metal programs and, with ESP-IDF v5.5.5, the ESP-IDF apps. `packages/engine/scripts/esp32s3-arduino.sh --check console` rebuilds the console sketch, runs `packages/engine/tests/firmware/esp32s3/arduino/checks/console/netlist.json`, and checks the folder with `esp32s3_arduino_console.py --check`. `packages/engine/scripts/esp32s3-arduino.sh --check uart` rebuilds that sketch with CDC on boot disabled, so `Serial` is UART0, runs `packages/engine/tests/firmware/esp32s3/arduino/checks/uart/netlist.json`, and checks the folder with `esp32s3_arduino_uart.py --check`. `packages/engine/scripts/esp32s3-arduino.sh --check adc` rebuilds the adc sketch, runs `packages/engine/tests/firmware/esp32s3/arduino/checks/adc/netlist.json`, and checks the folder with `esp32s3_arduino_adc.py --check`. `packages/engine/scripts/esp32s3-arduino.sh --check psram` rebuilds the octal PSRAM sketch with `PSRAM=opi`, runs `packages/engine/tests/firmware/esp32s3/arduino/checks/psram/netlist.json`, and checks the folder with `esp32s3_arduino_psram.py --check`. `packages/engine/scripts/esp32s3-arduino.sh --check knob LVGL_DIR` builds the knob sketch, runs `packages/engine/tests/firmware/esp32s3/arduino/checks/knob/netlist.json`, and checks the folder with `esp32s3_knob.py --check` against `refs.json`. Those refs come from a board session of three agreeing captures. Clockwise drives contact B.

`scripts/diff-qemu.sh` is a by-hand pre-release differential check on Linux (outside CI) that boots the repo's QEMU-runnable ESP32 and ESP32-S3 apps in both Espressif's QEMU and `orbe-run` and fails with a unified diff on any serial mismatch, panic, watchdog reset, or timeout. [esp32.md](esp32.md#differential-check-against-qemu) and [esp32s3.md](esp32s3.md#differential-check-against-qemu) list what it compares on each chip and what it leaves out.

## Pages

The schema is [netlist.md](netlist.md). How the engine steps, and how accurate it is, is [engine.md](engine.md). How far a change may move a reading, and when a reading is near its limit, is [bars.md](bars.md). The folder is [run-folder.md](run-folder.md). The codes are [diagnostics.md](diagnostics.md). The ngspice references are [reference.md](reference.md). The ATmega328P behind the `atmega328p` kind is [avr.md](avr.md). The ESP32 behind the `esp32` kind is [esp32.md](esp32.md), and the ESP32-S3 behind the `esp32s3` kind is [esp32s3.md](esp32s3.md). The toolchain versions and build commands every firmware image comes from are [toolchains.md](toolchains.md). The contract a device implements is [model.md](model.md), and the one a microcontroller implements is [mcu.md](mcu.md). How to add an analog kind, and where a chip kind goes, is [add-a-kind.md](add-a-kind.md). The package that runs a Block in a browser Worker, and the check that every Block keeps up with real time there, is [docs/wasm.md](../wasm.md).

The compiled sketch images in `packages/engine/tests/firmware/sketch/` and in `blocks/*/build/` link third-party code under its own licenses. [NOTICE](../../packages/engine/tests/firmware/sketch/NOTICE) names the test images, and each Block's `firmware/NOTICE` names its image. The engine does not link that code. `packages/scene/rom` holds the mask ROMs of the ESP32 and the ESP32-S3, which `orbe` carries. [Licences in this repo](../registry.md#licences-in-this-repo) names their licence.
