# orbe: esp32

Load this to build firmware for an ESP32-S3 board, `esp32s3-devkitc-1`, `esp32s3-n16r8-board`, `xiao-esp32s3` or `jc3636k718`, or for a chip error. orbe never compiles. Build with arduino-cli and name the app and its partition table in the scene.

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
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build blink
```

For `jc3636k718`, build with `--fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PSRAM=opi,PartitionScheme=app3M_fat9M_16MB`. Its 3 MB app partition fits an app with Wi-Fi and LVGL, which the default 1.25 MB one does not. For `xiao-esp32s3`, build with `--fqbn esp32:esp32:XIAO_ESP32S3`.

`build/blink.ino.bin` is the app, and `build/blink.ino.partitions.bin` is the partition table. orbe starts the chip where the bootloader leaves the app, so it needs neither the bootloader nor the merged image.

```jsonc
"board": {
  "type": "esp32s3-devkitc-1",
  "app": "build/blink.ino.bin",
  "partitions": "build/blink.ino.partitions.bin",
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

`orbe part <board>` prints a board's summary, pins, ratings and what it leaves out. `orbe search devkitc` lists the Blocks for the DevKitC-1, `orbe search n16r8` those for the clone with two USB-C sockets, `orbe search xiao` those for the XIAO, and `orbe search knob` those for the JC3636K718.

## The chip

- `setup()` starts about 9 ms after t = 0. `millis()`, `delay()` and the timers use simulated time. A `loop()` that polls `millis()` without sleeping runs slower than real time.
- `Serial` reaches `serial` on UART0, or over USB Serial/JTAG with `CDCOnBoot=cdc` in the FQBN. USB Serial/JTAG reaches `serial` only while it has a host, and `orbe part <board>` says what gives it one. It claims GPIO19 and GPIO20 and pulls GPIO20 up until `pinMode` or `gpio_config` clears `USB_PAD_ENABLE`. That also detaches the USB console.
- Digital I/O and interrupts run on every simulated GPIO, and any peripheral routes to any of them. ADC1 is on GPIO1 to GPIO10 and ADC2 on GPIO11 to GPIO20.
- With `--fqbn esp32:esp32:esp32s3`, Arduino-ESP32 puts `Wire` on GPIO8 (SDA) and GPIO9 (SCL). `SPI` is on GPIO10 (SS), GPIO11 (MOSI), GPIO12 (SCK) and GPIO13 (MISO). `Serial` is on GPIO43 and GPIO44, `Serial1` TX on GPIO16 and RX on GPIO15, and `Serial2` TX on GPIO20 and RX on GPIO19.
- Strapping pins GPIO0, 3, 45 and 46 act as normal GPIOs, since orbe skips the boot ROM. GPIO39 to GPIO42 are normal GPIOs once configured. GPIO27 to GPIO32 are the flash. Taking one stops the run with `chip.flash_pin`, since a real chip crashes there. The exceptions are GPIO27 and GPIO28 in a build with Flash Mode DIO. There GPIO27 stops it with `chip.unsupported_setting`, since the board's flash decides, and GPIO28 is a free pin. GPIO26 is for a PSRAM and stops it with `chip.flash_command`.
- These run: the pins, the one-shot ADC, the temperature sensor, PCNT, LEDC, MCPWM as ESP32Servo drives it, RMT channel 0, SPI2, SPI3, I2C0 and I2C1 as masters, UART0 to UART2, the timers and both cores.
- Wi-Fi runs when the scene has `network`. Load `orbe skills get wifi`.
- Light sleep works with `esp_light_sleep_start()` and a timer wakeup. GPIO outputs stay held, Serial resumes after wake and Wi-Fi stays associated across it. Deep sleep, power-down domains, other wakeup sources and a running PWM, SPI or I2C transfer at sleep entry stop the run with `error[chip.unsupported_setting]`. Sleep current draw is not simulated.
- PCNT runs all four units from real pin edges, with quadrature counting, the glitch filter, limits, thresholds and interrupts. `ESP32Encoder` works.
- `temperatureRead()` reads `world` temperature. Chip self-heating is not simulated.
- Hardware SHA, AES and RSA run through mbedTLS and GDMA.
- `ledcAttach`, `ledcWrite`, `ledcFade`, `analogWrite`, `tone` and `noTone` drive the pin's PWM edges. `analogWrite` is 1 kHz at 8 bits, and `ledcAttach(pin, 50, 14)` is a 50 Hz servo signal. Each edge costs a circuit solve, so a kHz PWM runs several times slower than real time.
- `SPI` runs on SPI2 and `SPIClass(HSPI)` on SPI3. `transfer` returns what an SPI part answers, and `0xFF` when none does. `Wire` runs on I2C0 and `Wire1` on I2C1. `esp_lcd_panel_io_spi` with `flags.quad_mode` runs SPI2 in quad mode for a QSPI panel. Hardware SPI runs only on lines that hold the pin, parts that take SPI and resistors, and an LED fed through a resistor back to the chip's own rail. Any other part on a line, such as a capacitor, a transistor or another chip's pin, ends the run with `error[chip.link_unsupported]`. That is orbe's limit, not a fault it found in the build. `shiftOut` or bit-banged SPI runs there, but ask before you change the sketch.
- `Adafruit_NeoPixel` and `rmtWrite` send each frame over RMT. Only resistors may sit between the pin and DIN. A part on that line that would not read the levels the pin sends through them warns `warning[chip.link_levels]` and ignores the data, and the run goes on. `orbe part <id>` gives each part's input levels.
- A stock sketch's boot touches some registers the model does not keep, quietly, so `expect no diagnostics` passes. Another register the model does not keep, in a peripheral it runs, is `warning[chip.unmodeled_register]`.
- An app built with `PSRAM=opi` needs a chip with PSRAM, as `orbe part <board>` says. On one without, it stops the run at boot with `error[chip.flash_command]`. Keep PSRAM off there, the FQBN's default.
- A peripheral the model does not run stops the run at its first access with `error[chip.unsupported_setting]` that names it. These are Bluetooth, I2S, TWAI, USB OTG and the touch sensor behind `touchRead`.
- Flash writes work, so `Preferences`, `EEPROM`, `nvs_flash_init` and `LittleFS` save and read back data. A status register write stops the run with `error[chip.flash_command]`.
- `3V3` at 2.44 V or below stops the chip and releases its pins. When it rises back to 3.0 V, the run stops with `error[chip.power_on_restart]`, since power-on restart is not simulated yet.
