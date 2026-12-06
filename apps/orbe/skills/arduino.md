# orbe: arduino

Load this to build `nano-board` or `uno-board` firmware, to read either board, or for a chip warning. orbe never compiles. Build with arduino-cli and name the `.hex` in the scene.

## Install

`arduino-cli version` should run, and `arduino-cli core list` should list `arduino:avr`. If not, install it as https://arduino.github.io/arduino-cli/latest/installation/ says, then:

```sh
arduino-cli core update-index
arduino-cli core install arduino:avr
```

## The sketch

The sketch folder has the same name. This lights D13 while D2 is high, for the scene in core.

```cpp button/button.ino
const int buttonPin = 2;
const int ledPin = 13;

int buttonState = 0;

void setup() {
  pinMode(ledPin, OUTPUT);
  pinMode(buttonPin, INPUT);
}

void loop() {
  buttonState = digitalRead(buttonPin);
  if (buttonState == HIGH) {
    digitalWrite(ledPin, HIGH);
  } else {
    digitalWrite(ledPin, LOW);
  }
}
```

The Nano's FQBN is `arduino:avr:nano`. For the Uno, use `arduino:avr:uno`.

```sh
arduino-cli compile --fqbn arduino:avr:nano --output-dir build button
```

The firmware is `build/<sketch>.ino.hex`. orbe runs a stock library, such as `"DHT sensor library"` or `"Adafruit NeoPixel"` from `arduino-cli lib install`.

```jsonc
"nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
```

- Not `button.ino.eep`. With no EEPROM data it has no data record, and `orbe check` reports `error[scene.param]`.
- Not `.elf` or `.bin`. `orbe check` refuses them because line 1 is not an Intel HEX record.
- Not `button.ino.with_bootloader.hex`. It runs, but it carries the bootloader too.

Paths start at the scene's folder. Compile and `orbe open` again after each sketch change. `cpu=atmega328old` changes only the upload bootloader, and the `.hex` stays the same.

A Block's sketch is `firmware/<name>/<name>.ino`, and its scene names `build/<name>.ino.hex`. `<name>` is the folder, such as `fade` for `nano-led-fade`.

```sh
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/fade
```

## The boards

`orbe part nano-board` and `orbe part uno-board` print the pins and their headers. Both run an ATmega328P as `mcu` at 16 MHz, so `@nano.mcu.PB5` is the chip pin behind D13.

### `nano-board`

- ATmega328P-AU. Two 1x15 rows straddle a breadboard's channel. Seat it by a pin on one leg, such as `D13`, since `RESET` and `GND` each have two.
- On-board: D13 drives `led_l` (`@nano.led_l`) through `r_l`, 1 kohm. `sw_reset` pulls RESET to GND. D0 joins the CH340G's TXD, which idles at 5 V, through 1 kohm.
- Functions: 10-bit ADC on A0 to A7, and channel 8 is the temperature sensor. PWM on D3, D5, D6, D9, D10 and D11. I2C master on A4 (SDA) and A5 (SCL). SPI on D10 to D13. UART0 on D0 and D1. INT0 on D2, INT1 on D3, and a pin change interrupt on D0 to D13 and A0 to A5.
- Supplies: a `usb-cable-mini-b` mated into `nano.usb` gives 5 V, rated 500 mA peak, through a Schottky diode. VIN feeds an AMS1117-5.0, which holds 5V from 6.1 V up to 15 V. 3V3 comes from the CH340G and warns `regulator.current_limit` past 30 mA.
- Not simulated: USB data, DTR auto-reset, the TX and RX LEDs, and the chip's clamp diodes.

### `uno-board`

- ATmega328P-PU in a socket. Its female headers sit beside a breadboard with `at`. SDA and SCL are A4 and A5, and IOREF is 5V. It has A0 to A5 only.
- On-board: D13 drives `led_l` (`@uno.led_l`) through `r_l`, 1 kohm, with no op-amp buffer. `sw_reset` pulls RESET to GND. D0 joins the CH340G's TXD through 1 kohm.
- Supplies: a `usb-cable-b` mated into `uno.usb` gives 5 V, rated 500 mA peak, through a PTC and a PMOS switch. 3V3 comes from an LP2985-33 rated 150 mA.
- Not simulated: `VIN` and the barrel jack, so the board runs from USB only. Also the 5 V regulator, the PTC trip, USB data and the TX and RX LEDs.

## The chip

- `millis()`, `delay()` and the timers use simulated time. `delay(1000)` takes `step 1s`. The sketch starts about 66 ms after t = 0, once the fuses' reset delay ends and Optiboot jumps to it. Step past that before a first `expect`.
- Pressing `@nano.sw_reset` or `@uno.sw_reset` runs Optiboot's wait for an upload. L flashes three times and the sketch starts again about 1.5 s after the release. A byte on RX during that wait ends the run with `chip.unsupported_setting`.
- `orbe open` starts a fresh chip with EEPROM erased to 0xFF, while a reset or power cut inside a session keeps EEPROM.
- D0 to D13 and A0 to A5 take `INPUT`, `INPUT_PULLUP` and `OUTPUT`. A Nano's A6 and A7 are analog only.
- An undriven input keeps its last level. Once the sketch reads it floating, `step` warns `chip.floating_input` and names the pin. `digitalRead` loads the whole port, so another `INPUT` pin on that port warns too when a part is on it and nothing holds it.
- `INPUT_PULLUP` on D13 pulls the pin to about 1.45 V through the L LED, so it reads low. Use another pin for a pull-up input.
- After `Serial.begin(115200)` and `Serial.println("ready")`, `expect serial contains "ready"` passes. Each byte arrives when its stop bit ends. `Serial.read()` never gets a byte.
- A pin is rated 40 mA, and VCC and GND 200 mA, each as a 10 ms RMS. The output stage is about 25 ohm from its rail, so a pin's voltage droops past 20 mA.
- `SPI.transfer` returns what MISO (D12) reads. GND returns 0, 5V returns 255, and MOSI (D11) returns the byte sent.
- The temperature sensor reads `world` temperature. Set `ADMUX = 0xC8`, start a conversion and read `ADC`.
- An unmodelled setting stops the run with `error[chip.unsupported_setting]` and names the peripheral. Earlier rows stand. These stop it. `ACSR` while the comparator is on, other than `ACSR |= _BV(ACD)` to turn it off. Timer2 on a 32 kHz crystal (`ASSR`). `SPMCSR`. `IVSEL`. A synchronous or reserved USART mode. A reserved ADC reference, channel or sleep mode. A flash word that is no instruction.
- `Wire.begin(address)` is an I2C slave and is not run. `step` warns `chip.unmodeled_register` on `TWAR` once, and nothing answers. `Wire.begin()` with no address is a master and runs. A write to `OSCCAL`, or an I2C clock below about 18 kHz, warns once and the run goes on.
