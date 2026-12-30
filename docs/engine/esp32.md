# The classic ESP32

`esp32::Esp32` in `packages/socs/espressif` is the classic ESP32: two LX6 cores from `orbe-xtensa`, their memories, and the peripherals a stock Arduino sketch uses. `esp32::Bridge` puts it on the [Mcu](mcu.md) contract, and [netlist.md](netlist.md#esp32) says what a netlist gives it.

It starts as the real one does. Its PRO CPU leaves reset in the mask ROM, the ROM loads the bootloader from flash, and the bootloader starts the app. A stock sketch's `setup()` begins about 105 ms after each power-on or reset, or 240 ms for an app of 1 MB, as one with Wi-Fi is, since the bootloader checks the whole image. After a deep sleep's wake it is about 40 ms. A scene gives the bootloader, the partition table and the app. orbe adds the record that says which app starts, as an Arduino upload does with `boot_app0.bin`: `packages/scene/src/boot_record.rs` puts the same bytes where the table has `otadata`. A sketch that updates itself writes its own record there, which lasts through a restart and a power cycle until the run ends. After a deep sleep the bootloader starts the app without checking its image again.

A register no model keeps, or a setting the model does not run, ends the run with `chip.unsupported_setting`, which names the part of the chip and what the sketch asked of it.

The Wi-Fi library reads the chip's temperature sensor and its supply for the radio's own calibration, and the model answers those reads. A sketch's own read of either, such as `temperatureRead()`, ends the run, whether the radio is on or off.

Reading flash costs no time. A real core waits for flash its cache does not hold, so code that reads much flash, or runs for the first time, takes longer on a board.

## Power and reset

The chip runs while its supply and `CHIP_PU` are both high. It starts at 3.0 V, the least the ESP32 Series Datasheet v5.3 recommends with a 3.3 V flash (Table 5-2), and turns off at 2.3 V, the least it recommends for the chip alone. `CHIP_PU` lets it go at 0.75 of the supply and holds it in reset at 0.6 V (Table 5-3). Turned off, it lets go of every pad and forgets all but its flash. When both are high again it starts anew. The flash has no reset pin, so a program or an erase that `CHIP_PU` cut the chip off from goes on, and a chip let go before its end reads a busy flash, as a board does. Losing the supply ends it.

It reads its strapping pins once after each power-on or reset of the whole chip. GPIO0 low, or GPIO12 high, ends the run with [`chip.strap`](diagnostics.md#chipstrap).

GPIO6 to GPIO11 are the flash's. A store that gives one another use, as `pinMode(6, OUTPUT)` does, ends the run with [`chip.flash_pin`](diagnostics.md#chipflash_pin). GPIO9 and GPIO10 carry data only when the flash is read on four lines, which SPI0's `SPI_CTRL_REG` says. A build with Flash Mode QIO, Arduino's default for this chip, reads it on four, and one with Flash Mode DIO on two. On two GPIO10, the flash's WP, is free, since WP guards only the flash's status registers. GPIO9 is the flash's HOLD, which stops it while low unless the flash's quad enable bit is set. The model does not know that bit, so taking GPIO9 ends the run with `chip.unsupported_setting`, `flash_quad_pin`.

Its brown-out detector works while the program has it on, as ESP-IDF's start does. It looks at whether the supply stands under the level the program picked, one of 2.43, 2.48, 2.58, 2.62, 2.67, 2.70, 2.77 and 2.80 V (IDF v5.5.5, `components/esp_hw_support/power_supply/port/esp32/Kconfig.power`). A real chip's level is within 0.05 V of its number. The supply counts as back once it stands 10 mV over the level, which is an assumption, since no Espressif document gives a figure. While the supply is under the level the detector raises its interrupt. The Arduino core picks 2.43 V, and its handler prints `Brownout detector was triggered` and restarts the chip, over and over until the supply is back. A detector set to reset the chip by itself ends the run with `chip.unsupported_setting`. The two bits that have it cut the flash's and the radio's power do nothing.

## Restarts and crashes

`ESP.restart()`, a crash and a watchdog each start the program again as on the chip, and what `RTC_NOINIT_ATTR` variables and the flash hold stays. A crash is [`chip.crashed`](diagnostics.md#chipcrashed). The chip looks for one when a core stalls the other, the panic handler's first step, and once more when the PRO CPU starts over. It goes by the three signs [esp32s3.md](esp32s3.md#what-it-models) lists for the ESP32-S3, and each start of the program has one crash at most. A restart after a brown-out is no crash. A watchdog that resets the chip with no panic before it gives no message, and the ROM prints it as the reason it starts.

## Sleep

`esp_deep_sleep_start()`, `esp_light_sleep_start()` and the calls around them put the chip to sleep, and the timer, `ext0`, either mode of `ext1` and, in a light sleep, `gpio_wakeup_enable()` wake it. IDF rejects a light sleep whose GPIO is up already. The chip costs nothing to simulate asleep, and the circuit around it still runs, so ten minutes of sleep take about 10 s in the Block `esp32-wifi-bme280-sleep`. A wake by touch, the ULP coprocessor, a UART, SDIO, Wi-Fi or Bluetooth ends the run with `chip.unsupported_setting`, which names it.

- **Deep sleep.** The digital core loses its power, so its registers and its memory go. RTC memory stays, unless the sketch has its power taken away, and the RTC's clock goes on, so `RTC_DATA_ATTR` variables and `time()` do too. The wake runs the ROM, which checks RTC fast memory and calls the wake stub there, and then the bootloader and the app. `esp_reset_reason()`, `esp_sleep_get_wakeup_cause()` and `esp_sleep_get_ext1_wakeup_status()` give the cause. The RTC clock is exact, but IDF times a sleep by a short calibration of it, which reads 0.025% short, so an hour ends 0.9 s late.
- **Its pins in a deep sleep.** A digital pin lets go. `gpio_hold_en()` with `gpio_deep_sleep_hold_en()` keeps it as it is, through the restart too, until `gpio_hold_dis()`. An RTC pin does what `rtc_gpio` set, with its pull, while the RTC pins keep their power, which IDF takes away unless `ext0` or `esp_sleep_pd_config()` needs it. `gpio_hold_en()` or `rtc_gpio_hold_en()` alone holds an RTC pin. A held pin's input stays on or off as it was, and one that is on still follows the pin, so it wakes the chip.
- **Light sleep.** The cores and the peripherals stand still and go on from there, each pin stays as it is, and `millis()` moves on by the time asleep. A light sleep in the middle of a transfer, or while LEDC, MCPWM or RMT runs, ends the run by name. A station stays joined, and misses what the access point sends meanwhile.

A few things no document says are assumptions. A pin that is up already, or an alarm that is past, wakes the chip after the shortest sleep the RTC takes, 128 of its cycles. The wake takes the waits that IDF sets for the crystal, the 8 MHz oscillator and the digital core, one after the other. SRAM reads 0 after a deep sleep. `esp_sleep_get_ext1_wakeup_status()` has every pin asked for after `ESP_EXT1_WAKEUP_ALL_LOW`.

## Its serial ports

A port's text shows a byte once a pad put out `TXD` from its start bit to its stop bit. `Serial1.end()` takes the pad from `TXD` before the port stops (Arduino-ESP32 3.3.12, `esp32-hal-uart.c`, `_uartDetachPins`), so the byte under way is cut. The bytes that wait reach no pin, and the next `begin()` drops what is left of them. A port opened with a TX pin of -1 shows nothing it sends.

## What its buses hand the parts

A bus gives the parts on it [records](engine.md#records), one for each transfer, where they act on nothing else. Elsewhere it moves its pads, and both give the same run.

- **SPI.** A display's or an SD card's clock, data and `CS` run as `Spi` records. An SD card answers a record on MISO. A sketch that moves a pad of the bus or `DC` in the middle of a transfer, or reads one of its pads, gets what the wires held at that moment, since the record ends there and the rest is another one. A MAX7219 takes records too, where nothing else is on its clock and data. A shift register takes the edges. So does an `st7789`, `ili9341` or `gc9a01` with another part on its clock or data line that needs them, such as a level shifter or a 74HC595. An SD card and a QSPI panel take records alone, so such a part there ends the run with `chip.link_unsupported`. So does a capacitor on the clock or data line of any of them, unless the line is through its edges in a quarter of the transfer's shortest gap, as [avr.md](avr.md#spi-records) says. At 40 MHz 22 pF passes and 100 pF does not. With `SPI_USR_MOSI_HIGHPART` or `SPI_USR_MISO_HIGHPART` a transfer of up to 32 bytes uses the high half of the buffer (TRM v5.9, 20.3.4). A read with `SPI_SIO` takes the line of MOSI, which keeps the level MOSI left. A load of `SPI_CMD_REG` while the controller's clock is off reads 0, which LovyanGFX and M5GFX wait for before they turn it on.
- **I2C.** A bus that [`i2c_records.rs`](../../packages/engine/src/mcu/i2c_records.rs) finds fit for it runs as `I2c` records. Its pads do not move, and `GPIO_IN` still reads the levels the wires would have. A bus whose pull-ups go to two rails, as with a module that has its own regulator, moves its pads. `I2C_BUS_BUSY` reads 0 while an END holds SCL, since LovyanGFX and M5GFX wait for that before their stop. `I2C_RXFIFO_ST_REG` reads 0 while both FIFOs are empty, and a read with a byte in one ends the run, since the model keeps no pointers into them.
- **RMT.** A transmission into an addressable LED is one `Pulses` record a pad, when nothing but the LED's `DIN` and resistors sits on the line, and on each line the LED passes the colours on to. Otherwise it goes out as edges. A transmission to a servo, one that repeats, and one a sketch changes on its way go on as edges.
- **PWM.** LEDC and MCPWM move their pads.

## Its supply draw

A part with [`draw`](netlist.md#esp32) draws its own current from `VCC` to `GND` through a conductance, the current of the row it stands in over 3.3 V. The conductance moves to a new row's over 5 us, as an [ESP32-S3's](esp32s3.md#its-supply-draw) does.

- **Off.** Without its supply, or while `CHIP_PU` holds it in reset.
- **Sleep.** One row for a light sleep and one for a deep one. What keeps its power in it changes nothing.
- **Wi-Fi.** While the radio is tuned to a channel, the receive row, and from the start of each frame it sends to the frame's end, the row of the frame's rate: 802.11b, 802.11g or 802.11n. What the CPUs do changes nothing then.
- **CPU.** With the radio off, the row of its CPU clock, with no core running, one, or both. The crystal takes the 40 MHz row, and the PLL its 80, 160 or 240 MHz row. A core is idle in its `WAITI`, and while it is held. A new count of running cores takes the row once it has held for 100 us.

Table 4-2 of the ESP32 Series Datasheet v5.3 gives each clock a range, such as 30 mA to 68 mA at 240 MHz, and does not say what the cores do at its ends. A part can take the low end for two idle cores and the high end for two running ones. Its light sleep is 0.8 mA, and its deep sleep 10 uA with the RTC timer and memory on.

A transmit row is the current while a frame is on the air, which is the peak at a 100% duty cycle. Table 16 of the ESP32-WROOM-32E datasheet v2.1 has it: 379 mA for 802.11b at 1 Mbps, 276 mA for 802.11g at 54 Mbps and 258 mA for 802.11n at MCS7, and 112 mA for receiving. Table 5-4 of the chip's own datasheet gives its transmit rows at a 50% duty cycle, such as 240 mA at 1 Mbps.

## Wi-Fi

A chip in a netlist with a [`network`](netlist.md#network) has its radio, as an ESP32-S3 does. A sketch that starts the radio without one ends the run with `chip.unsupported_setting`. A stock Arduino station scans, joins an open or a WPA2 network, takes an address over DHCP, sends and receives packets, and sleeps between beacons. A join to a network that is not there, with a wrong password, or to an access point that goes away ends with the reason IDF gives for it.

The classic ESP32's MAC is one design with the ESP32-S3's, and [`s3/wifi.rs`](../../packages/socs/espressif/src/s3/wifi.rs) models both: the frames it sends and receives, their timing, the receive list, the key table and CCMP-128, as [esp32s3.md](esp32s3.md#the-wi-fi-radio) says. [`esp32/wifi.rs`](../../packages/socs/espressif/src/esp32/wifi.rs) holds what is the classic's own: the address of each register, the event bits, the header before each frame received and the power bits. No Espressif document describes these registers. Their addresses come from the [esp32-open-mac](https://github.com/esp32-open-mac) project and from what the driver does with them, and none has been checked against a board.

- **Tuning.** The PHY's calibration code runs, but the parts it reads are simpler than a chip's, and nothing it finds changes what the radio does. The peak detector and the front end are done at once. The power detector, the transmitter's DC comparator and the IQ estimate take the times measured on an ESP32-S3. The PLL of the RF never reports that it is locked, so the code goes on when its wait for that runs out. The radio is on the channel its PLL was last set to, and receives while `RTC_CNTL_ANA_CONF_REG` powers it.
- **Strength.** `WiFi.RSSI()` reads the network's `rssi_dbm`.
- **Crypto.** The CPU's AES block runs one block at a time, with a key of 128, 192 or 256 bits, and is done at once. The RSA block does its three operations on numbers of up to 4096 bits, as chapter 15 of the Technical Reference Manual v5.9 says, and Mbed TLS uses it in each TLS handshake. It takes the times of an ESP32-S3's, since no source gives the classic's. The MAC seals and opens frames itself.
- **ADC2.** ESP-IDF's driver holds ADC2 from the start of Wi-Fi to its end, so a read of it fails with `ESP_ERR_TIMEOUT`, Arduino's `analogRead` gives 0 and `analogReadMilliVolts` prints ESP-IDF's error. ADC1 reads as ever. A program that reads ADC2 through its registers while the radio holds it ends the run by name.

A register of the radio that a station does not touch ends the run by name, and so does any mode of it the model does not run.

## Differential check against QEMU

`scripts/diff-qemu.sh --chip esp32` boots the sketches both sides can run in Espressif's QEMU (`qemu-system-xtensa -machine esp32`) and in `orbe-run`, and compares what they print on UART0. It is a by-hand check on Linux, before a release. [esp32s3.md](esp32s3.md#differential-check-against-qemu) says how the script fetches QEMU and what fails a run. `--list` prints each sketch, with the reason for each one left out. `--image APP.bin` compares any app built with `esp32:esp32:esp32:FlashMode=dio`.

- **The whole log is compared**, from the ROM's `rst:` line on, since orbe runs the ROM and the bootloader on this chip.
- **The chip is the same on both sides.** The script hands QEMU the eFuses of the chip orbe models and the boot pins' levels. Without them QEMU's chip is a revision 0 ESP32-D0WDQ6.
- **Sketches built for DIO.** That QEMU reads flash one byte late in the quad mode that Arduino's default build uses at 80 MHz, so an app that reads its own flash goes wrong there. The sketches of [`esp32-dio`](../../packages/socs/espressif/tests/fixtures/esp32-dio/) are built with `FlashMode=dio` for this reason. They cover arithmetic and floating point, the two cores and FreeRTOS, the crypto blocks, NVS, LittleFS and an OTA update, the crash texts and the chip's own description.
- **Four texts are evened out.** They are the time in a log line, the window bits of `PS` and an undefined `LCOUNT` in a register dump, and IDF's complaint about a core dump read one byte late.
- **What it cannot tell.** That QEMU has no pin levels, ADC, touch, DAC, RMT, pulse counter, MCPWM, LEDC timing, sleep, RTC watchdog, brown-out detector or Wi-Fi radio. Its time is the host's, so no duration is compared, and a busy machine can move an interrupt and change a leftover register in a dump. Run the check with nothing else going. Its interrupt watchdog often resets the chip before IDF prints the panic.

A test in [`tests/esp32.rs`](../../packages/socs/espressif/tests/esp32.rs) holds orbe to what QEMU printed for three of those sketches, so CI needs no QEMU.
