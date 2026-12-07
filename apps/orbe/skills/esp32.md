# orbe: esp32

Load this to build `esp32s3-devkitc-1` or `jc3636k718` firmware, to read a board, or for a chip error. orbe never compiles. Build with arduino-cli and name the app and its partition table in the scene.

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

`orbe search devkitc` lists the Blocks for the DevKitC-1, and `orbe search knob` those for the JC3636K718.

### `esp32s3-devkitc-1`

- ESP32-S3-DevKitC-1 v1.1 on an ESP32-S3-WROOM-1-N16R8, with 16 MB flash and 8 MB octal PSRAM. `orbe part esp32s3-devkitc-1` prints its two 1x22 headers. Name a GPIO `GPIO<n>`, and seat the board by one pin, such as `GPIO8`.
- The RGB LED `@board.led` is on `GPIO38`. Arduino-ESP32 sets `LED_BUILTIN` and `RGB_BUILTIN` to GPIO48, the v1.0 pin, so stock Blink lights nothing. Use `rgbLedWrite(38, 0, 40, 0)` or `Adafruit_NeoPixel` on 38.
- On-board: GPIO0 joins `sw_boot` to GND. TX/GPIO43 and RX/GPIO44 join the CP2102N, whose TXD idles at 3.3 V. GPIO19 and GPIO20 join `j4`, the S3's own USB socket.
- Functions: digital I/O and interrupts on every simulated GPIO. ADC1 on GPIO1 to GPIO10 and ADC2 on GPIO11 to GPIO20. Any peripheral routes to any simulated GPIO.
- Arduino default pins: `Wire` on GPIO8 (SDA) and GPIO9 (SCL). `SPI` on GPIO10 (SS), GPIO11 (MOSI), GPIO12 (SCK) and GPIO13 (MISO). `Serial` on GPIO43 and GPIO44. `Serial1` TX on GPIO16 and RX on GPIO15. `Serial2` TX on GPIO20 and RX on GPIO19.
- Strapping pins GPIO0, 3, 45 and 46 act as normal GPIOs, since orbe skips the boot ROM. GPIO39 to GPIO42 are normal GPIOs once configured. GPIO26 to GPIO32 are the flash and stop the run with `chip.flash_command`.
- USB Serial/JTAG has a host only while a cable is mated into `board.j4`. Mate it there for a `CDCOnBoot=cdc` sketch. With the cable in `board.j2`, ESP-IDF finds no host and its log lines reach `serial` once, on UART0, as on the real board.
- Supplies: 5V is the VBUS of a `usb-cable-micro-b` mated into `board.j2` or `board.j4`, rated 500 mA peak. 3V3 is an SGM2212 LDO. The chip is 3.3 V logic with a 3.6 V maximum, and a pin's current is unrated.
- Not simulated: `GPIO35`, `GPIO36` and `GPIO37`, which `orbe part` explains. Also the power LED and the clamp diodes.

### `jc3636k718`

- Guition JC3636K718, a round knob display on an ESP32-S3R8 with 16 MB flash and 8 MB octal PSRAM in the package. `orbe part jc3636k718` prints its GPIOs and what each drives. It is the whole device, so a scene holds the board alone.
- Build with `--fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PSRAM=opi,PartitionScheme=app3M_fat9M_16MB`. Its 3 MB app partition fits an app with Wi-Fi and LVGL, which the default 1.25 MB one does not. `Serial` reaches `serial` over USB Serial/JTAG, the board's only port.
- The screen is a 360 x 360 ST77916 on SPI2 in QSPI, and `@knob.lcd.screen` reads it. Drive it with `esp_lcd_panel_io_spi` in quad mode and 32-bit commands. GPIO21 high lights the backlight.
- `orbe set @knob.detents 3` turns the knob to detent 3, one detent each 130 ms. Each detent holds GPIO1 low for 80 ms on a clockwise turn, or GPIO2 on a counterclockwise one.
- `orbe press @knob.tp 180 300` puts a finger on the CST816S at that pixel, and `orbe release @knob.tp` lifts it. The controller pulls GPIO7 low on each report.
- The 12 WS2812 LEDs are `@knob.px1` to `@knob.px12` on GPIO0, in chain order.
- Not simulated: the BOOT button on `GPIO0`, which `orbe part` explains. Also haptics, the microSD slot, audio, the microphone and battery charging.

## The chip

- `setup()` starts about 9 ms after t = 0. `millis()`, `delay()` and the timers use simulated time. A `loop()` that polls `millis()` without sleeping runs slower than real time. End it with `delay(1)` when 1 ms of jitter is fine.
- `Serial` reaches `serial` on UART0, or over USB Serial/JTAG with `CDCOnBoot=cdc` in the FQBN. USB Serial/JTAG claims GPIO19 and GPIO20 and pulls GPIO20 up until `pinMode` or `gpio_config` clears `USB_PAD_ENABLE`. That also detaches the USB console.
- These run: the pins, the one-shot ADC, the temperature sensor, PCNT, LEDC, RMT channel 0, SPI2, SPI3, I2C0 and I2C1 as masters, UART0 to UART2, the timers and both cores.
- Wi-Fi runs when the scene has `network`. Load `orbe skills get wifi`.
- Light sleep works with `esp_light_sleep_start()` and a timer wakeup. GPIO outputs stay held, Serial resumes after wake and Wi-Fi stays associated across it. Deep sleep, power-down domains, other wakeup sources and a running PWM, SPI or I2C transfer at sleep entry stop the run with `error[chip.unsupported_setting]`. Sleep current draw is not simulated.
- PCNT runs all four units from real pin edges, with quadrature counting, the glitch filter, limits, thresholds and interrupts. `ESP32Encoder` works.
- `temperatureRead()` reads `world` temperature. Chip self-heating is not simulated.
- Hardware SHA, AES and RSA run through mbedTLS and GDMA.
- `ledcAttach`, `ledcWrite`, `ledcFade`, `analogWrite`, `tone` and `noTone` drive the pin's PWM edges. `analogWrite` is 1 kHz at 8 bits, and `ledcAttach(pin, 50, 14)` is a 50 Hz servo signal. Each edge costs a circuit solve, so a kHz PWM runs several times slower than real time.
- `SPI` runs on SPI2 and `SPIClass(HSPI)` on SPI3. `transfer` returns what an SPI part answers, and `0xFF` when none does. `Wire` runs on I2C0 and `Wire1` on I2C1. Hardware SPI runs only into a part that takes SPI directly. Any other part on that net makes the run fault, so use `shiftOut` or bit-banged SPI for it.
- `Adafruit_NeoPixel` and `rmtWrite` send each frame over RMT. Only resistors may sit between the pin and DIN. A part on that line that would not read the levels the pin sends through them warns `warning[chip.link_levels]` and ignores the data, and the run goes on. `orbe part <id>` gives each part's input levels.
- A stock sketch's boot touches some registers the model does not keep, quietly, so `expect no diagnostics` passes. Another register the model does not keep, in a peripheral it runs, is `warning[chip.unmodeled_register]`.
- Keep PSRAM off on an `esp32s3-devkitc-1`, the FQBN's default. Its module runs without PSRAM, so `PSRAM=opi` stops the run at boot with `error[chip.flash_command]`.
- A peripheral the model does not run stops the run at its first access with `error[chip.unsupported_setting]` that names it. These are Bluetooth, MCPWM, I2S, TWAI and USB OTG. ESP32Servo uses MCPWM, so drive a servo with `ledcAttach`. `touchRead` returns before it reaches the touch sensor, so nothing flags it.
- Flash writes work, so `Preferences`, `EEPROM`, `nvs_flash_init` and `LittleFS` save and read back data. A status register write stops the run with `error[chip.flash_command]`.
- `3V3` at 2.44 V or below stops the chip and releases its pins. When it rises back to 3.0 V, the run stops with `error[chip.power_on_restart]`, since power-on restart is not simulated yet.
