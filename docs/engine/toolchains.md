# Toolchains

A Block's image is built with its board family's toolchain at the versions below, and its `firmware/NOTICE` names them. orbe never builds firmware itself, so these are the versions the shipped images and the engine's own test firmware come from, not versions a user must have.

## Versions

`scripts/check-toolchains.sh` reads this block. It fails when a Block's `firmware/NOTICE`, or a script that builds firmware, names another version, and `scripts/check.sh lint` runs it. A change of version changes this block, the scripts that pin it and every NOTICE in one PR, with the images rebuilt.

```text
avr-gcc 7.3.0-atmel3.6.1-arduino7
arduino-avr 1.8.6
arduino-cli 1.5.1
arduino-esp32 3.3.12
esp-idf 5.5.5
```

- `avr-gcc` and `arduino-avr` are the AVR toolchain and the standard AVR runtime, `arduino:avr`, that every Nano and Uno image links.
- `arduino-cli` and `arduino-esp32` are Arduino CLI and the `esp32:esp32` core every ESP32 and ESP32-S3 Block image is compiled with.
- `esp-idf` is the ESP-IDF release the engine's ESP32-S3 register map and its IDF test app come from. Arduino-ESP32 3.3.12 is built on it.

## Nano and Uno

`packages/engine/scripts/sketches.sh TOOLS_DIR` rebuilds every AVR image, the engine's sketches and every Nano and Uno Block's `build/<name>.ino.hex`. It pins the toolchain, the runtime and each library by URL and SHA-256, compiles with the flags the Arduino IDE uses, and a rebuild is byte-identical to the committed hex. A new library is pinned in that script first. [avr.md](avr.md#compiled-sketches) says what the engine's sketches check.

In an installed project, `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/<name>` rebuilds a Nano Block's image in place, and `arduino:avr:uno` an Uno's, with the libraries its NOTICE names installed. That build runs the same sketch, though its bytes can differ from the shipped image.

## ESP32 and ESP32-S3

A Block's image is compiled with Arduino CLI and the `esp32:esp32` core above, fqbn `esp32:esp32:esp32` for an ESP32 and `esp32:esp32:esp32s3` for an ESP32-S3, with the options its NOTICE names, from a copy of the sketch in an empty temporary folder with its libraries unpacked beside it. `SOURCE_DATE_EPOCH=1767225600` and `-ffile-prefix-map` flags for that folder, the build folder, `~/.arduino15` and the libraries make two builds in different folders the same bytes. Each Block's NOTICE gives the exact command, the libraries with their archives and SHA-256, and the hashes of the app, the ELF and the partition table. The scene runs `build/<name>.ino.bin` and `build/<name>.ino.partitions.bin`, and for an ESP32 `build/<name>.ino.bootloader.bin`, the files `arduino-cli compile --output-dir build` writes.

In an installed project, `arduino-cli compile --fqbn <fqbn> --output-dir build firmware/<name>` rebuilds the image in place, with the libraries its NOTICE names installed.

`packages/engine/scripts/esp32s3-arduino.sh` builds the engine's own Arduino test sketches and refuses any other Arduino CLI or core. `packages/engine/scripts/esp32s3-firmware.sh idf` builds the IDF test app with ESP-IDF and its toolchain, as [esp32s3.md](esp32s3.md#the-examples) says.
