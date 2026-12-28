# orbe: esp32

Load this to build firmware for an ESP32 (`esp32-devkitc-v4`) or an ESP32-S3 board (`esp32s3-devkitc-1`, `esp32s3-n16r8-board`, `xiao-esp32s3`, `jc3636k718`), or for a chip error. The two chips differ in their pins, their files and what runs. orbe never compiles. Build with arduino-cli and name the files it writes in the scene.

## Install

`arduino-cli core list` should list `esp32:esp32`. If not:

```sh
arduino-cli config add board_manager.additional_urls https://espressif.github.io/arduino-esp32/package_esp32_index.json
arduino-cli core update-index
arduino-cli core install esp32:esp32@3.3.12
```

## The sketch

This blinks GPIO4 every 500 ms and prints `ready`.

```cpp blink/blink.ino
const int ledPin = 4;

void setup() {
  Serial.begin(115200);
  pinMode(ledPin, OUTPUT);
  Serial.println("ready");
}

void loop() {
  digitalWrite(ledPin, HIGH);
  delay(500);
  digitalWrite(ledPin, LOW);
  delay(500);
}
```

```sh
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build blink
```

| Board | `--fqbn` | Files the scene names |
| --- | --- | --- |
| `esp32-devkitc-v4` | `esp32:esp32:esp32` | `bootloader`, `partitions`, `app` |
| `esp32s3-devkitc-1` | `esp32:esp32:esp32s3` | `partitions`, `app` |
| `esp32s3-n16r8-board` | `esp32:esp32:esp32s3` | `partitions`, `app` |
| `xiao-esp32s3` | `esp32:esp32:XIAO_ESP32S3` | `partitions`, `app` |
| `jc3636k718` | `esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PSRAM=opi,PartitionScheme=app3M_fat9M_16MB` | `partitions`, `app` |

The ESP32 starts from its ROM and its bootloader. The ESP32-S3 starts where its bootloader leaves the app. Neither takes the merged image. The 3 MB app partition of the `jc3636k718` line fits an app with Wi-Fi and LVGL, which the default 1.25 MB one does not.

```jsonc
"board": {
  "type": "esp32-devkitc-v4",
  "bootloader": "build/blink.ino.bootloader.bin", // leave this out on an ESP32-S3
  "partitions": "build/blink.ino.partitions.bin",
  "app": "build/blink.ino.bin",
},
```

Wire an LED through 220 ohm from `board.GPIO4` to `board.GND`. Paths start at the scene's folder. Compile and `orbe open` again after each sketch change.

```text tests/blink.test
# The LED is lit for the first 500 ms of loop, then off.
open
step 300ms
expect @led1 lit
expect serial contains "ready"
step 500ms
expect @led1 off
```

## The boards

`orbe part <board>` prints a board's summary, pins, ratings and what it leaves out. `orbe search esp32-devkitc` lists the Blocks for the ESP32, `orbe search devkitc-1` those for the DevKitC-1, `orbe search n16r8` those for the clone with two USB-C sockets, `orbe search xiao` those for the XIAO, and `orbe search knob` those for the JC3636K718. An image runs on its own chip only, so build a Block's sketch again for another board.

## Both chips

- `millis()`, `delay()` and the timers use simulated time. A `loop()` that polls `millis()` without sleeping runs slower than real time.
- `Wire.begin(sda, scl)` and `SPI.begin(sck, miso, mosi, ss)` move a bus to the pins that suit the wiring.
- Wi-Fi runs when the scene has `network`. Load `orbe skills get wifi`. Read analog inputs on ADC1 in a sketch with Wi-Fi, since the radio shares ADC2.
- `ledcAttach`, `ledcWrite`, `ledcFade`, `analogWrite`, `tone` and `noTone` drive the pin's PWM edges. `analogWrite` is 1 kHz at 8 bits, and `ledcAttach(pin, 50, 14)` is a 50 Hz servo signal. Each edge costs a circuit solve, so a kHz PWM runs several times slower than real time.
- `Adafruit_NeoPixel` and `rmtWrite` send each frame over RMT. Only resistors may sit between the pin and DIN. A part on that line that would not read the levels the pin sends through them warns `warning[chip.link_levels]` and ignores the data, and the run goes on. `orbe part <id>` gives each part's input levels.
- `Preferences`, `EEPROM`, `nvs_flash_init` and `LittleFS` save and read back data.
- Bluetooth, I2S, TWAI and `touchRead` stop the run at their first use with `error[chip.unsupported_setting]`, which names the part of the chip. On the ESP32 so does anything else the model does not run.
- Reading flash takes no time in a run. A real chip waits for flash its cache does not hold, so code that reads much flash, or runs for the first time, takes longer there.

## The ESP32

- `setup()` starts about 105 ms after each power-on or reset, once the ROM and the bootloader are done. A sketch with Wi-Fi takes about 240 ms, since the bootloader checks its larger app. After a deep sleep either takes about 40 ms.
- `Wire` is on GPIO21 (SDA) and GPIO22 (SCL). `SPI` is on GPIO5 (SS), GPIO18 (SCK), GPIO19 (MISO) and GPIO23 (MOSI). `Serial` is on GPIO1 and GPIO3, `Serial1` TX on GPIO27 and RX on GPIO26, and `Serial2` TX on GPIO25 and RX on GPIO4.
- The DevKitC V4 leaves one row of a breadboard free. Seat it as the Block `esp32-button-led` does, and that row has 3V3, 5V, GND, GPIO12 to 14, 25 to 27 and 32 to 39. The default pins of `Wire` and `SPI` then lie on the covered side, so give each bus pins of the free row, as `Wire.begin(32, 33)`. The board covers columns 1 to 21, so other parts go in columns 22 to 30 of a `breadboard-400`, or on a `breadboard-830` when they need more room.
- GPIO6 to GPIO11 are the flash. Taking one stops the run with `chip.flash_pin`, since a real chip crashes there.
- GPIO0 low or GPIO12 high at reset stops the run with `chip.strap`, since a real chip does not start its sketch. Keep a pull-up, or a module that has one, off GPIO12.
- GPIO34 to GPIO39 only read, and have no pulls.
- ADC1 is on GPIO32 to GPIO39. ADC2 is on GPIO0, 2, 4, 12 to 15 and 25 to 27, and its `analogRead` gives 0 while Wi-Fi is on.
- Deep sleep and light sleep run. The timer, `ext0` and `ext1` wake both, and `gpio_wakeup_enable()` a light sleep. The circuit runs on while the chip sleeps, so ten minutes asleep take about 10 s. After a deep sleep the sketch starts again at `setup()`, `RTC_DATA_ATTR` variables keep their values, and a pin lets go unless the sketch holds it. The Block `esp32-wifi-bme280-sleep` does this.
- The DAC behind `dacWrite`, PSRAM and the temperature and Hall sensors also stop the run, with Wi-Fi on or off.

## The ESP32-S3

- `setup()` starts about 9 ms after t = 0.
- With `esp32:esp32:esp32s3`, `Serial` is UART0 on GPIO43 and GPIO44, or USB Serial/JTAG with `CDCOnBoot=cdc` added. `esp32:esp32:XIAO_ESP32S3` has the two the other way round. USB Serial/JTAG reaches `serial` only while it has a host, and `orbe part <board>` says what gives it one. It claims GPIO19 and GPIO20 and pulls GPIO20 up until `pinMode` or `gpio_config` clears `USB_PAD_ENABLE`. That also detaches the USB console.
- Digital I/O and interrupts run on every simulated GPIO, and any peripheral routes to any of them. ADC1 is on GPIO1 to GPIO10 and ADC2 on GPIO11 to GPIO20.
- With `esp32:esp32:esp32s3`, `Wire` is on GPIO8 (SDA) and GPIO9 (SCL), and `SPI` on GPIO10 (SS), GPIO11 (MOSI), GPIO12 (SCK) and GPIO13 (MISO). `orbe part xiao-esp32s3` gives the XIAO's own pins. `Serial1` has TX on GPIO16 and RX on GPIO15, and `Serial2` TX on GPIO20 and RX on GPIO19.
- Strapping pins GPIO0, 3, 45 and 46 act as normal GPIOs, since orbe skips the boot ROM. GPIO39 to GPIO42 are normal GPIOs once configured. GPIO27 to GPIO32 are the flash. Taking one stops the run with `chip.flash_pin`, since a real chip crashes there. The exceptions are GPIO27 and GPIO28 in a build with Flash Mode DIO. There GPIO27 stops it with `chip.unsupported_setting`, since the board's flash decides, and GPIO28 is a free pin. GPIO26 is for a PSRAM and stops it with `chip.flash_command`.
- These run: the pins, the one-shot ADC, the temperature sensor, PCNT, LEDC, MCPWM as ESP32Servo drives it, RMT channel 0, SPI2, SPI3, I2C0 and I2C1 as masters, UART0 to UART2, the timers and both cores.
- Light sleep works with `esp_light_sleep_start()` and a timer wakeup. GPIO outputs stay held, Serial resumes after wake and Wi-Fi stays associated across it. Deep sleep, power-down domains, other wakeup sources and a running PWM, SPI or I2C transfer at sleep entry stop the run with `error[chip.unsupported_setting]`. Sleep current draw is not simulated.
- PCNT runs all four units from real pin edges, with quadrature counting, the glitch filter, limits, thresholds and interrupts. `ESP32Encoder` works.
- `temperatureRead()` reads `world` temperature. Chip self-heating is not simulated.
- Hardware SHA, AES and RSA run through mbedTLS and GDMA.
- `SPI` runs on SPI2 and `SPIClass(HSPI)` on SPI3. `transfer` returns what an SPI part answers, and `0xFF` when none does. `Wire` runs on I2C0 and `Wire1` on I2C1. `esp_lcd_panel_io_spi` with `flags.quad_mode` runs SPI2 in quad mode for a QSPI panel. Hardware SPI runs only on lines that hold the pin, parts that take SPI and resistors, and an LED fed through a resistor back to the chip's own rail. Any other part on a line, such as a capacitor, a transistor or another chip's pin, ends the run with `error[chip.link_unsupported]`. That is orbe's limit, not a fault it found in the build. `shiftOut` or bit-banged SPI runs there, but ask before you change the sketch.
- A stock sketch's boot touches some registers the model does not keep, quietly, so `expect no diagnostics` passes. Another register the model does not keep, in a peripheral it runs, is `warning[chip.unmodeled_register]`.
- An app built with `PSRAM=opi` needs a chip with PSRAM, as `orbe part <board>` says. On one without, it stops the run at boot with `error[chip.flash_command]`. Keep PSRAM off there, the FQBN's default.
- `3V3` at 2.44 V or below stops the chip and releases its pins. When it rises back to 3.0 V, the run stops with `error[chip.power_on_restart]`, since power-on restart is not simulated yet.
- USB OTG also stops the run. A write to the flash's status register stops it with `error[chip.flash_command]`.
