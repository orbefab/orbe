# The classic ESP32

`esp32::Esp32` in `packages/socs/espressif` is the classic ESP32: two LX6 cores from `orbe-xtensa`, their memories, and the peripherals a stock Arduino sketch uses. `esp32::Bridge` puts it on the [Mcu](mcu.md) contract, and [netlist.md](netlist.md#esp32) says what a netlist gives it. It waits behind the preview gate in `packages/scene/src/preview.rs`, so no part in a release names it.

It starts as the real one does. Its PRO CPU leaves reset in the mask ROM, the ROM loads the bootloader from flash, and the bootloader starts the app. A sketch's `setup()` begins about 99 ms after power-on.

A register no model keeps, or a setting the model does not run, ends the run with `chip.unsupported_setting`, which names the part of the chip and what the sketch asked of it.

## Power and reset

The chip runs while its supply and `CHIP_PU` are both high. It starts at 3.0 V, the least the ESP32 Series Datasheet v5.3 recommends with a 3.3 V flash (Table 5-2), and turns off at 2.3 V, the least it recommends for the chip alone. `CHIP_PU` lets it go at 0.75 of the supply and holds it in reset at 0.6 V (Table 5-3). Turned off, it lets go of every pad and forgets all but its flash. When both are high again it starts anew.

It reads its strapping pins once after each power-on or reset of the whole chip. GPIO0 low, or GPIO12 high, ends the run with [`chip.strap`](diagnostics.md#chipstrap).
